use super::*;
use crate::failover::report::{Ended, RecoveryTimes};

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const DARK: u64 = 5 * S;
const NAMED: u64 = 63 * S;
const RATE: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Build {
    Sound,
    Unread,
    Miss,
    Rare { one_in: u64 },
    Refill { first_us: u64 },
    Silent,
    NoFill { names: bool },
    Slow { counts: bool },
}

#[derive(Debug, Clone, Copy)]
enum Owner {
    Down { until_us: u64 },
    Up { opened_us: u64, named: bool },
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    name: &'static str,
    hosts: u64,
    build: Build,
    first_only: bool,
}

struct Run {
    plan: Plan,
    world: World,
    gate: Gate,
    owners: BTreeMap<Shard, (Owner, Option<Build>)>,
    restarts: usize,
    waiting: Vec<Action>,
}

fn zone(hosts: u64) -> World {
    let mut world = World::new();
    let template = world.hosts[&host(1)].clone();
    world.hosts.clear();
    world.records.clear();
    world.entries.clear();
    world.states.clear();
    let half = hosts / 2;
    for number in 1..=hosts {
        let color = if number <= half { A } else { B };
        let hosted = Hosted {
            placement: placed(number as u32, color),
            ..template.clone()
        };
        world.hosts.insert(host(number), hosted);
    }
    for number in 1..=hosts {
        let (near, place) = ((number - 1) / half, (number - 1) % half);
        let standby = (1 - near) * half + place + 1;
        world.put(shard_record(number as u32, number, Some(standby)));
    }
    world
}

fn lasting(color: Color) -> Command {
    let mut command = start(color, release(1, NEW));
    if let Command::Start { authorization, .. } = &mut command {
        authorization.until_us = u64::MAX;
    }
    command
}

fn counts(build: Build, age_us: u64) -> (u64, u64, Option<u64>, Option<u64>) {
    let gets = RATE * age_us / S;
    let sound = gets * 9 / 10;
    let hit = |served: u64, at_us: u64| (served > 0).then_some(at_us);
    let fill = (age_us >= 50_000).then_some(50_000);
    match build {
        Build::Sound | Build::Silent => (sound, gets - sound, hit(sound, 2_000), fill),
        Build::Unread => (0, 0, None, None),
        Build::Miss => (0, gets, None, fill),
        Build::Rare { one_in } => {
            let served = gets / one_in;
            (served, gets - served, hit(served, one_in * S / RATE), fill)
        }
        Build::Refill { first_us } => {
            let served = RATE * age_us.saturating_sub(first_us) / S / 2;
            (served, gets - served, hit(served, first_us), fill)
        }
        Build::NoFill { .. } => (sound, gets - sound, hit(sound, 2_000), None),
        Build::Slow { counts: false } => (sound, gets - sound, hit(sound, 2_000), fill),
        Build::Slow { counts: true } => {
            let served = sound / 10;
            (served, gets / 10 - served, hit(served, 20_000), fill)
        }
    }
}

impl Run {
    fn new(plan: Plan) -> Self {
        let world = zone(plan.hosts);
        let up = |at: &Shard| {
            let (opened_us, named) = (0, true);
            (*at, (Owner::Up { opened_us, named }, None))
        };
        let owners = world.records.keys().map(up).collect();
        let bounds = Bounds::new(1, 1, TICK, 900 * S, 300 * S, 30 * S, 0, u64::MAX);
        let mut gate = Gate::new(bounds.unwrap());
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            plan,
            world,
            gate,
            owners,
            restarts: 0,
            waiting: Vec::new(),
        }
    }

    fn turn(&mut self, at: Shard) -> bool {
        let now_us = self.world.now_us;
        let (owner, build) = self.owners[&at];
        let record = self.world.records.get_mut(&at).unwrap();
        let next = match owner {
            Owner::Down { until_us } if until_us <= now_us => {
                record.attempts += 1;
                let entry = VolumeEntry {
                    ended: Some(Ended::Rerun),
                    ..serving_entry(record)
                };
                self.world.entries.insert(at, entry);
                self.world.unreported.retain(|shard| *shard != at);
                Owner::Up {
                    opened_us: until_us,
                    named: false,
                }
            }
            Owner::Down { .. } => return false,
            Owner::Up { opened_us, named } => {
                let names = !named && build != Some(Build::NoFill { names: false });
                if !names || opened_us + NAMED > now_us {
                    return false;
                }
                let generation = record.generation.get() as u32;
                record.checkpoint = Some(NamedCheckpoint {
                    session: session_of(generation, record.attempts * 2),
                    ..NamedCheckpoint::default()
                });
                Owner::Up {
                    opened_us,
                    named: true,
                }
            }
        };
        self.owners.insert(at, (next, build));
        true
    }

    fn count(&mut self) {
        let now_us = self.world.now_us;
        for (at, (owner, build)) in &self.owners {
            let (Owner::Up { opened_us, .. }, Some(build)) = (owner, build) else {
                continue;
            };
            let (served, missed, first_hit_us, fill_us) = counts(*build, now_us - opened_us);
            let entry = self.world.entries.get_mut(at).unwrap();
            entry.served = Some(served);
            entry.missed = Some(missed);
            entry.times = RecoveryTimes {
                loaded_us: Some(1_000),
                live_us: Some(1_500),
                first_hit_us,
                retained_us: Some(1_500),
                fill_us,
            };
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
            let at = action.shard.0;
            let stands = self.world.records[&at].attempts == action.shard.2;
            if !stands || !matches!(self.owners[&at].0, Owner::Up { .. }) {
                continue;
            }
            self.restarts += 1;
            let build = match self.plan.first_only && self.restarts > 1 {
                true => Build::Sound,
                false => self.plan.build,
            };
            let until_us = self.world.now_us + DARK;
            self.owners
                .insert(at, (Owner::Down { until_us }, Some(build)));
            self.world.unreported.push(at);
            self.world.hosts.get_mut(&action.host).unwrap().digest = Some(NEW);
        }
    }

    fn tick(&mut self, commands: Vec<Command>) -> TickOutcome {
        self.world.later(TICK);
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            while self.turn(at) {}
        }
        self.count();
        let outcome = self.gate.tick(&self.world.observation(), commands);
        self.deliver();
        self.waiting.extend(&outcome.admitted);
        outcome
    }

    fn wave(&mut self, ticks: usize) {
        let mut commands = vec![lasting(A)];
        let (mut done, mut alarm, mut stop) = (0, None, 0);
        let mut last = (State::Idle, None);
        let mut first_done = None;
        for tick in 1..=ticks {
            let read = self.tick(std::mem::take(&mut commands));
            last = (read.state, read.reason);
            stop = tick;
            if read.hold_alarm && alarm.is_none() {
                alarm = Some(tick);
            }
            if read.state == State::Halted {
                break;
            }
            if read.state == State::Done && done < 2 {
                done += 1;
                first_done = first_done.or(Some(tick));
                commands.extend((done == 1).then(|| lasting(B)));
                if done == 2 {
                    break;
                }
            }
        }
        let on_build = (self.world.hosts.values())
            .filter(|hosted| hosted.digest == Some(NEW))
            .count();
        let faulted = (self.owners.values())
            .filter(|(_, build)| build.is_some_and(|build| build != Build::Sound))
            .count();
        let Plan { name, hosts, .. } = self.plan;
        println!(
            "ROW {name} hosts={hosts} state={:?} reason={:?} halt={:?} on_build={on_build} faulted={faulted} \
             colors_done={done} first_done_tick={first_done:?} stop_tick={stop} hold_alarm_tick={alarm:?}",
            last.0,
            last.1,
            self.gate.halt(),
        );
    }
}

fn plans() -> Vec<Plan> {
    let mut plans = Vec::new();
    for hosts in [24, 96] {
        let mut row = |name, build, first_only| {
            plans.push(Plan {
                name,
                hosts,
                build,
                first_only,
            })
        };
        row("s0", Build::Sound, false);
        row("i0", Build::Unread, true);
        row("i1", Build::Unread, false);
        row("a0", Build::Miss, false);
        row("a1-10", Build::Rare { one_in: 10 }, false);
        row("a1-1e3", Build::Rare { one_in: 1_000 }, false);
        row("a1-1e5", Build::Rare { one_in: 100_000 }, false);
        row("a1-1e6", Build::Rare { one_in: 1_000_000 }, false);
        row("a2-1s", Build::Refill { first_us: S }, false);
        row("a2-60s", Build::Refill { first_us: 60 * S }, false);
        row("a3", Build::Silent, false);
        row("b0", Build::NoFill { names: true }, false);
        row("b1", Build::NoFill { names: false }, false);
        row("c0", Build::Slow { counts: false }, false);
        row("c1", Build::Slow { counts: true }, false);
    }
    plans
}

#[test]
fn no_use_rows() {
    for plan in plans() {
        Run::new(plan).wave(2_000);
    }
}

#[test]
fn no_use_alarm_rows() {
    use crate::failover::report::Phase;
    use crate::failover::report::alarm_tests::{controls, entry_rows, fired_on_entries};
    let (counted, timed) = entry_rows();
    let builds = [
        ("s0", Build::Sound),
        ("i0", Build::Unread),
        ("a0", Build::Miss),
        ("a1-10", Build::Rare { one_in: 10 }),
        ("a1-1e3", Build::Rare { one_in: 1_000 }),
        ("a1-1e5", Build::Rare { one_in: 100_000 }),
        ("a1-1e6", Build::Rare { one_in: 1_000_000 }),
        ("a2-1s", Build::Refill { first_us: S }),
        ("a2-60s", Build::Refill { first_us: 60 * S }),
        ("a3", Build::Silent),
        ("b0", Build::NoFill { names: true }),
        ("b1", Build::NoFill { names: false }),
        ("c0", Build::Slow { counts: false }),
        ("c1", Build::Slow { counts: true }),
    ];
    const REPORTS: u64 = 100;
    for (name, build) in builds {
        let names = build != Build::NoFill { names: false };
        let entries: Vec<VolumeEntry> = (1..=REPORTS)
            .map(|report| {
                let age_us = report * TICK - DARK;
                let (served, missed, first_hit_us, fill_us) = counts(build, age_us);
                let named = names && age_us >= NAMED;
                VolumeEntry {
                    phase: Some(Phase::Serving),
                    served: Some(served),
                    missed: Some(missed),
                    read_defects: Some(0),
                    publication_due: Some(false),
                    checkpoint: Some(NamedCheckpoint {
                        slot: 1,
                        session: (1 << 32) | if named { 2 } else { 1 },
                        capture: 1,
                        units: 1,
                    }),
                    checkpoint_age_us: Some(if named {
                        (age_us - NAMED) % (60 * S)
                    } else {
                        age_us
                    }),
                    times: RecoveryTimes {
                        loaded_us: Some(1_000),
                        live_us: Some(1_500),
                        first_hit_us,
                        retained_us: Some(1_500),
                        fill_us,
                    },
                    ..controls::owner()
                }
            })
            .collect();
        let mut any = false;
        for id in &counted {
            let fired = fired_on_entries(id, &entries);
            if fired == 0 {
                continue;
            }
            any = true;
            let first = (1..=entries.len())
                .find(|upto| fired_on_entries(id, &entries[..*upto]) > 0)
                .expect("a prefix that fires");
            println!(
                "AROW {name} row={id} fired={fired} first_at_report={first} first_at_s={} of_reports={REPORTS}",
                first as u64 * 10 - 5
            );
        }
        if !any {
            println!("AROW {name} row=none fired=0 of_reports={REPORTS}");
        }
    }
    println!(
        "AROWS counted_rows={} timed_rows={}",
        counted.len(),
        timed.len()
    );
}
