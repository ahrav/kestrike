use super::handed::rollback;
use super::*;
use crate::failover::report::Ended;

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const DARK: u64 = 5 * S;
const NAMED: u64 = 63 * S;
const HOSTS: u64 = 24;
const DAY_S: u64 = 86_400;

#[derive(Clone, Copy)]
struct Traffic {
    gets_a_second: u64,
    hit_share: f64,
    kept_by_the_restart: f64,
    rest_returns_in_s: f64,
    scanned_for_each_get: f64,
}

const SOUND: Traffic = Traffic {
    gets_a_second: 1_000,
    hit_share: 0.9,
    kept_by_the_restart: 1.0,
    rest_returns_in_s: 1.0,
    scanned_for_each_get: 0.0,
};

impl Traffic {
    fn counts(&self, age_s: f64) -> (u64, u64) {
        let (kept, tau_s) = (self.kept_by_the_restart, self.rest_returns_in_s);
        let returned_s = age_s - tau_s * (1.0 - (-age_s / tau_s).exp());
        let gets = self.gets_a_second as f64 * age_s;
        let hit_s = kept * age_s + (1.0 - kept) * returned_s;
        let served = (self.gets_a_second as f64 * self.hit_share * hit_s).round();
        let missed = gets - served + self.scanned_for_each_get * gets;
        (served as u64, missed as u64)
    }
}

#[derive(Clone, Copy)]
enum Owner {
    Earlier,
    Down { until_us: u64 },
    Up { opened_us: u64 },
}

struct Zone {
    world: World,
    gate: Gate,
    owners: BTreeMap<Shard, Owner>,
    waiting: Vec<Action>,
    canary: Traffic,
    others: Traffic,
    ticks: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Told {
    last: (State, Option<Reason>),
    tick: usize,
    hosts: usize,
}

impl Zone {
    fn new(canary: Traffic, others: Traffic, earlier: f64) -> Self {
        let mut world = World::new();
        let host_1 = world.hosts[&host(1)].clone();
        world.hosts.clear();
        for number in 1..=HOSTS {
            let color = if number <= HOSTS / 2 { A } else { B };
            let placement = placed(number as u32, color);
            let hosted = Hosted {
                placement,
                ..host_1.clone()
            };
            world.hosts.insert(host(number), hosted);
            let standby = (number + HOSTS / 2 - 1) % HOSTS + 1;
            world.put(shard_record(number as u32, number, Some(standby)));
            let traffic = if number == 1 { canary } else { others };
            let gets = traffic.gets_a_second * DAY_S;
            let entry = world.entry(number as u32);
            let served = (gets as f64 * earlier).round() as u64;
            (entry.served, entry.missed) = (Some(served), Some(gets - served));
        }
        let owners = (world.records.keys())
            .map(|at| (*at, Owner::Earlier))
            .collect();
        let bounds = Bounds::new(1, 1, TICK, 900 * S, 300 * S, 30 * S, 0, u64::MAX);
        let mut gate = Gate::new(bounds.unwrap());
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            world,
            gate,
            owners,
            waiting: Vec::new(),
            canary,
            others,
            ticks: 0,
        }
    }

    fn turn(&mut self) {
        let now_us = self.world.now_us;
        for (at, owner) in &mut self.owners {
            let record = self.world.records.get_mut(at).unwrap();
            if let Owner::Down { until_us } = *owner
                && until_us <= now_us
            {
                record.attempts += 1;
                let entry = VolumeEntry {
                    ended: Some(Ended::Rerun),
                    ..serving_entry(record)
                };
                self.world.entries.insert(*at, entry);
                self.world.unreported.retain(|shard| shard != at);
                *owner = Owner::Up {
                    opened_us: until_us,
                };
            }
            let Owner::Up { opened_us } = *owner else {
                continue;
            };
            if opened_us + NAMED <= now_us {
                let generation = record.generation.get() as u32;
                record.checkpoint = Some(NamedCheckpoint {
                    session: session_of(generation, record.attempts * 2),
                    ..NamedCheckpoint::default()
                });
            }
            let canary = *at == shard(1);
            let traffic = if canary { self.canary } else { self.others };
            let (served, missed) = traffic.counts((now_us - opened_us) as f64 / S as f64);
            let entry = self.world.entries.get_mut(at).unwrap();
            (entry.served, entry.missed) = (Some(served), Some(missed));
        }
    }

    fn deliver(&mut self) {
        let view = self.world.observation();
        let waiting = std::mem::take(&mut self.waiting);
        let (now, later): (Vec<Action>, Vec<Action>) = (waiting.into_iter())
            .partition(|action| self.gate.deliverable(action.id, &view).is_ok());
        self.waiting = later;
        for action in now {
            self.gate.sent(action.id);
            let until_us = self.world.now_us + DARK;
            self.owners.insert(action.shard.0, Owner::Down { until_us });
            self.world.unreported.push(action.shard.0);
            let target = self.gate.installed().map(|(held, _)| held.target);
            self.world.hosts.get_mut(&action.host).unwrap().digest = target;
        }
    }

    fn wave(&mut self, first: Command, later: fn() -> Command) -> Told {
        let mut commands = vec![first];
        let mut done = 0;
        for _ in 0..400 {
            self.ticks += 1;
            self.world.later(TICK);
            self.turn();
            let read = (self.gate).tick(&self.world.observation(), std::mem::take(&mut commands));
            self.deliver();
            self.waiting.extend(&read.admitted);
            done += usize::from(read.state == State::Done);
            if read.state == State::Halted || done == 2 {
                let target = self.gate.installed().map(|(held, _)| held.target);
                let on_target = |hosted: &&Hosted| hosted.digest == target;
                return Told {
                    last: (read.state, read.reason),
                    tick: self.ticks,
                    hosts: self.world.hosts.values().filter(on_target).count(),
                };
            }
            commands.extend((read.state == State::Done).then(later));
        }
        panic!("the wave stands");
    }
}

fn lasting(mut command: Command) -> Command {
    if let Command::Start { authorization, .. } | Command::Rollback { authorization, .. } =
        &mut command
    {
        *authorization = authorization.ending(u64::MAX);
    }
    command
}

fn forth(color: Color) -> Command {
    lasting(start(color, release(1, NEW)))
}

fn told(state: State, reason: Option<Reason>, tick: usize, hosts: usize) -> Told {
    let last = (state, reason);
    Told { last, tick, hosts }
}

fn returning(kept: f64, tau_s: f64, gets_a_second: u64) -> Traffic {
    Traffic {
        gets_a_second,
        kept_by_the_restart: kept,
        rest_returns_in_s: tau_s,
        ..SOUND
    }
}

fn asked(gets_a_second: u64, hit_share: f64) -> Traffic {
    Traffic {
        gets_a_second,
        hit_share,
        ..SOUND
    }
}

fn scanned(scanned_for_each_get: f64) -> Traffic {
    Traffic {
        scanned_for_each_get,
        ..SOUND
    }
}

#[test]
fn a_wave_halts_at_the_first_restarts_of_a_build_that_loses_the_kept_objects() {
    let lost = |tick, hosts| told(State::Halted, Some(Reason::HitsLost), tick, hosts);
    let quiet = |others| (asked(1, 0.9), others);
    let alike = |traffic| (traffic, traffic);
    let rows = [
        ("one GET in ten", alike(asked(1_000, 0.1)), lost(3, 1)),
        ("one in ten, 10 GETs", alike(asked(10, 0.1)), lost(13, 3)),
        (
            "back in 10 s",
            alike(returning(0.0, 10.0, 1_000)),
            lost(3, 1),
        ),
        ("in 100 s", alike(returning(0.0, 100.0, 1_000)), lost(3, 1)),
        (
            "in 100 s, 10 GETs",
            alike(returning(0.0, 100.0, 10)),
            lost(13, 3),
        ),
        (
            "four in ten kept",
            alike(returning(0.4, 100.0, 1_000)),
            lost(3, 1),
        ),
        (
            "a quiet canary",
            quiet(returning(0.0, 100.0, 1_000)),
            lost(11, 2),
        ),
    ];
    for (name, (canary, others), wanted) in rows {
        let mut zone = Zone::new(canary, others, 0.9);
        assert_eq!(zone.wave(forth(A), || forth(B)), wanted, "{name}");
    }
}

#[test]
fn an_owner_that_misses_every_get_and_a_shard_that_nobody_asks_halt_under_two_reasons() {
    let rows = [
        (asked(1_000, 0.0), Reason::HitsLost, 3),
        (asked(0, 0.9), Reason::ProgressUnverified, 93),
    ];
    for (canary, reason, tick) in rows {
        let mut zone = Zone::new(canary, SOUND, 0.9);
        let wanted = told(State::Halted, Some(reason), tick, 1);
        assert_eq!(zone.wave(forth(A), || forth(B)), wanted);
    }
}

#[test]
fn a_sound_wave_reads_done_at_its_own_tick_and_a_quiet_one_says_that_nothing_was_read() {
    let read = None;
    let unread = Some(Reason::HitsUnread);
    let rows = [
        ("nine hits in ten", SOUND, 0.9, read),
        ("five in ten", asked(1_000, 0.5), 0.5, read),
        ("one in ten", asked(1_000, 0.1), 0.1, read),
        ("a scan as large as the traffic", scanned(1.0), 0.9, read),
        (
            "lives of 60 s",
            returning(5.0 / 6.0, 60.0, 1_000),
            0.9,
            read,
        ),
        ("10 GETs a second", asked(10, 0.9), 0.9, read),
        ("10 GETs, one in ten", asked(10, 0.1), 0.1, read),
        ("one GET a second", asked(1, 0.9), 0.9, unread),
        ("back in 10 s, 10 GETs", returning(0.0, 10.0, 10), 0.9, read),
        (
            "four in ten kept, back in 10 s",
            returning(0.4, 10.0, 1_000),
            0.9,
            read,
        ),
    ];
    for (name, traffic, earlier, reason) in rows {
        let mut zone = Zone::new(traffic, traffic, earlier);
        let wanted = told(State::Done, reason, 68, 24);
        assert_eq!(zone.wave(forth(A), || forth(B)), wanted, "{name}");
    }
}

#[test]
fn one_resume_takes_a_sound_wave_past_the_halt_of_a_scan_and_a_lossy_build_to_every_host() {
    for traffic in [scanned(3.0), returning(0.0, 100.0, 1_000)] {
        let mut zone = Zone::new(traffic, traffic, 0.9);
        let halted = told(State::Halted, Some(Reason::HitsLost), 3, 1);
        assert_eq!(zone.wave(forth(A), || forth(B)), halted);
        let done = told(State::Done, None, 68, 24);
        assert_eq!(zone.wave(resumption(), || forth(B)), done);
    }
}

#[test]
fn a_rollback_from_a_lossy_build_takes_every_host_back_at_a_sound_wave_s_tick() {
    let lossy = returning(0.0, 100.0, 1_000);
    let mut zone = Zone::new(lossy, lossy, 0.9);
    let mut next = forth(A);
    for _ in 0..2 {
        zone.wave(next, || forth(B));
        next = resumption();
    }
    let ahead = zone.ticks;
    let back = |color| lasting(rollback(color, release(2, OLD)));
    let told_back = zone.wave(back(A), || lasting(rollback(B, release(2, OLD))));
    assert_eq!(told_back, told(State::Done, None, ahead + 68, 24));
}

#[test]
fn a_build_is_read_where_each_host_s_agent_names_the_target_ahead_of_its_owner() {
    let lost = (State::Halted, Some(Reason::HitsLost));
    for (traffic, last, tick, restarts) in [
        (returning(0.0, 100.0, 1_000), lost, 3, 1),
        (SOUND, (State::Done, None), 68, 24),
    ] {
        let mut zone = Zone::new(traffic, traffic, 0.9);
        for hosted in zone.world.hosts.values_mut() {
            hosted.digest = Some(NEW);
        }
        let read = zone.wave(forth(A), || forth(B));
        assert_eq!((read.last, read.tick), (last, tick));
        let restarted = |owner: &&Owner| !matches!(owner, Owner::Earlier);
        assert_eq!(zone.owners.values().filter(restarted).count(), restarts);
    }
}
