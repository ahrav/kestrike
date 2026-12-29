use super::*;
use crate::failover::report::{Ended, RecoveryTimes, Retention};
use crate::failover::rollout::grade::nu;

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const DARK: u64 = 5 * S;
const NAMED: u64 = 63 * S;
const DAY_S: f64 = 86_400.0;
const TICKS: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Build {
    share: f64,
    kept: f64,
    tau_s: f64,
    scan_x: f64,
    scan_s: f64,
    ended: f64,
}

const SOUND: Build = Build {
    share: 0.9,
    kept: 1.0,
    tau_s: 0.0,
    scan_x: 0.0,
    scan_s: 0.0,
    ended: 0.0,
};

#[derive(Debug, Clone, Copy)]
struct Plan {
    name: &'static str,
    hosts: u64,
    build: Build,
    rate: f64,
    share0: f64,
    age0_s: f64,
    back: Option<Build>,
    canary_rate: Option<f64>,
    hourly: Option<u64>,
    resumes: usize,
    until_read: bool,
}

#[derive(Debug, Clone, Copy)]
struct Tenure {
    build: Build,
    opened_us: u64,
    named: bool,
    served: u64,
    missed: u64,
    gets: u64,
    draws: u64,
}

#[derive(Debug, Clone, Copy)]
enum Owner {
    Earlier,
    Down { until_us: u64, build: Build },
    Up(Tenure),
}

struct Run {
    plan: Plan,
    world: World,
    gate: Gate,
    owners: BTreeMap<Shard, Owner>,
    waiting: Vec<Action>,
    scan_from_us: Option<u64>,
    returning: bool,
}

#[derive(Debug, Default)]
struct Told {
    last: Option<(State, Option<Reason>)>,
    stop: usize,
    done: usize,
    first_done: Option<usize>,
    alarm: Option<usize>,
    cold_most: usize,
    first_share: Option<(u64, u64)>,
    halted_at: Option<(usize, usize, bool)>,
    resumed: usize,
}

fn rate_of(plan: &Plan, at: Shard) -> f64 {
    match at == shard(1) {
        true => plan.canary_rate.unwrap_or(plan.rate),
        false => plan.rate,
    }
}

fn overlap(from_s: f64, until_s: f64, start_s: f64, len_s: f64, period_s: f64) -> f64 {
    let mut total = 0.0;
    let mut lap = ((from_s - start_s - len_s) / period_s).floor();
    loop {
        let begins = start_s + lap * period_s;
        if begins >= until_s {
            return total;
        }
        total += (until_s.min(begins + len_s) - from_s.max(begins)).max(0.0);
        lap += 1.0;
    }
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

fn lasting(mut command: Command) -> Command {
    if let Command::Start { authorization, .. } | Command::Rollback { authorization, .. } =
        &mut command
    {
        authorization.until_us = u64::MAX;
    }
    command
}

fn rollback(color: Color) -> Command {
    lasting(Command::Rollback {
        order: mint(),
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: OLD,
            until_us: u64::MAX,
        },
        release: release(2, OLD),
    })
}

fn share_now(build: &Build, age_s: f64) -> f64 {
    let back = match build.tau_s > 0.0 {
        true => 1.0 - (-age_s / build.tau_s).exp(),
        false => 0.0,
    };
    build.share * (build.kept + (1.0 - build.kept) * back)
}

fn hits(build: &Build, rate: f64, age_s: f64) -> f64 {
    let back = match build.tau_s > 0.0 {
        true => age_s - build.tau_s * (1.0 - (-age_s / build.tau_s).exp()),
        false => 0.0,
    };
    rate * build.share * (build.kept * age_s + (1.0 - build.kept) * back)
}

fn draw(state: &mut u64) -> f64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    (*state >> 11) as f64 / (1u64 << 53) as f64
}

fn account(ended: f64) -> Option<Retention> {
    let expired = (1_000.0 * ended).round() as u64;
    kept().map(|kept| Retention {
        installed: Some(1_000 - expired),
        expired: Some(expired),
        ..kept
    })
}

impl Run {
    fn new(plan: Plan) -> Self {
        let mut world = zone(plan.hosts);
        for (at, entry) in world.entries.iter_mut() {
            let gets0 = rate_of(&plan, *at) * plan.age0_s;
            let served0 = (plan.share0 * gets0).round() as u64;
            let missed0 = (gets0.round() as u64).saturating_sub(served0);
            entry.served = Some(served0);
            entry.missed = Some(missed0);
        }
        let owners = (world.records.keys())
            .map(|at| (*at, Owner::Earlier))
            .collect();
        let bounds = Bounds::new(1, 1, TICK, 900 * S, 300 * S, 30 * S, 0, u64::MAX);
        let mut gate = Gate::new(bounds.unwrap());
        gate.rebuild([], [], None, 0).unwrap();
        Self {
            plan,
            world,
            gate,
            owners,
            waiting: Vec::new(),
            scan_from_us: None,
            returning: false,
        }
    }

    fn turn(&mut self, at: Shard) -> bool {
        let now_us = self.world.now_us;
        let record = self.world.records.get_mut(&at).unwrap();
        let next = match self.owners[&at] {
            Owner::Earlier => return false,
            Owner::Down { until_us, build } if until_us <= now_us => {
                record.attempts += 1;
                let entry = VolumeEntry {
                    ended: Some(Ended::Rerun),
                    retention: account(build.ended),
                    ..serving_entry(record)
                };
                self.world.entries.insert(at, entry);
                self.world.unreported.retain(|shard| *shard != at);
                self.scan_from_us.get_or_insert(until_us);
                Owner::Up(Tenure {
                    build,
                    opened_us: until_us,
                    named: false,
                    served: 0,
                    missed: 0,
                    gets: 0,
                    draws: 0x9E37_79B9_7F4A_7C15 ^ (u64::from(at.get()) << 20) ^ until_us,
                })
            }
            Owner::Down { .. } => return false,
            Owner::Up(tenure) => {
                if tenure.named || tenure.opened_us + NAMED > now_us {
                    return false;
                }
                let generation = record.generation.get() as u32;
                record.checkpoint = Some(NamedCheckpoint {
                    session: session_of(generation, record.attempts * 2),
                    ..NamedCheckpoint::default()
                });
                Owner::Up(Tenure {
                    named: true,
                    ..tenure
                })
            }
        };
        self.owners.insert(at, next);
        true
    }

    fn scanned(&self, build: &Build, at: Shard, opened_us: u64) -> f64 {
        if build.scan_x == 0.0 {
            return 0.0;
        }
        let rate = rate_of(&self.plan, at);
        let (opened_s, now_s) = (
            opened_us as f64 / S as f64,
            self.world.now_us as f64 / S as f64,
        );
        if let Some(seed) = self.plan.hourly {
            let mut state = seed ^ (u64::from(at.get()) << 24) ^ 0x51ED_270B_9F3C_A8D1;
            draw(&mut state);
            let start_s = (draw(&mut state) * 360.0).floor() * 10.0;
            return build.scan_x * rate * overlap(opened_s, now_s, start_s, build.scan_s, 3_600.0);
        }
        let Some(from_us) = self.scan_from_us else {
            return 0.0;
        };
        let from = from_us.max(opened_us) as f64 / S as f64;
        let scan_end = from_us as f64 / S as f64 + build.scan_s;
        let until = now_s.min(scan_end);
        build.scan_x * rate * (until - from).max(0.0)
    }

    fn count(&mut self) -> usize {
        let now_us = self.world.now_us;
        let half = 0.5 * self.plan.share0;
        let mut cold = 0;
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            let Owner::Up(mut tenure) = self.owners[&at] else {
                continue;
            };
            let rate = rate_of(&self.plan, at);
            let age_s = (now_us - tenure.opened_us) as f64 / S as f64;
            let asked = (rate * age_s).floor() as u64;
            if rate >= 100.0 {
                tenure.served = hits(&tenure.build, rate, age_s).round() as u64;
            } else {
                for get in tenure.gets..asked {
                    let at_s = (get + 1) as f64 / rate;
                    let hit = draw(&mut tenure.draws) < share_now(&tenure.build, at_s);
                    tenure.served += u64::from(hit);
                }
            }
            tenure.gets = asked;
            let scanned = self.scanned(&tenure.build, at, tenure.opened_us).round() as u64;
            tenure.missed = asked.saturating_sub(tenure.served) + scanned;
            cold += usize::from(share_now(&tenure.build, age_s) < half);
            let entry = self.world.entries.get_mut(&at).unwrap();
            entry.served = Some(tenure.served);
            entry.missed = Some(tenure.missed);
            entry.times = RecoveryTimes {
                loaded_us: Some(1_000),
                live_us: Some(1_500),
                first_hit_us: (tenure.served > 0).then_some(2_000),
                retained_us: Some(1_500),
                fill_us: Some(50_000),
            };
            self.owners.insert(at, Owner::Up(tenure));
        }
        cold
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
            if !stands || matches!(self.owners[&at], Owner::Down { .. }) {
                continue;
            }
            let build = match self.returning {
                true => self.plan.back.unwrap_or(SOUND),
                false => self.plan.build,
            };
            let until_us = self.world.now_us + DARK;
            self.owners.insert(at, Owner::Down { until_us, build });
            self.world.unreported.push(at);
            let digest = if self.returning { OLD } else { NEW };
            self.world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
        }
    }

    fn tick(&mut self, commands: Vec<Command>) -> (TickOutcome, usize) {
        self.world.later(TICK);
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            while self.turn(at) {}
        }
        let cold = self.count();
        let outcome = self.gate.tick(&self.world.observation(), commands);
        self.deliver();
        self.waiting.extend(&outcome.admitted);
        (outcome, cold)
    }

    fn canary_share(&self, floor: u64) -> Option<(u64, u64)> {
        let Owner::Up(tenure) = self.owners[&shard(1)] else {
            return None;
        };
        let gets = tenure.served + tenure.missed;
        (gets >= floor).then_some((tenure.served, gets))
    }

    fn wave(&mut self, first: Command, second: fn(Color) -> Command, floor: u64) -> Told {
        let mut commands = vec![first];
        let mut told = Told::default();
        for tick in 1..=TICKS {
            let (read, cold) = self.tick(std::mem::take(&mut commands));
            told.last = Some((read.state, read.reason));
            told.stop = tick;
            told.cold_most = told.cold_most.max(cold);
            if told.first_share.is_none() && !self.returning {
                told.first_share = self.canary_share(floor);
            }
            if read.hold_alarm && told.alarm.is_none() {
                told.alarm = Some(tick);
            }
            if read.state == State::Halted {
                let lost = nu::hits_lost(1);
                told.halted_at.get_or_insert((tick, self.on_build(), lost));
                if told.resumed >= self.plan.resumes {
                    break;
                }
                told.resumed += 1;
                commands.push(resumption());
                continue;
            }
            let read_once = nu::ONCE.with(|once| once.borrow().contains_key(&1));
            if self.plan.until_read && read_once {
                break;
            }
            if read.state == State::Done && told.done < 2 {
                told.done += 1;
                told.first_done = told.first_done.or(Some(tick));
                if told.done == 2 {
                    break;
                }
                commands.push(second(B));
            }
        }
        told
    }

    fn on_build(&self) -> usize {
        (self.world.hosts.values())
            .filter(|hosted| hosted.digest == Some(NEW))
            .count()
    }
}

fn rules() -> Vec<(&'static str, Option<nu::Rule>, u64)> {
    let share = |quarters, floor, latch| {
        Some(nu::Rule {
            share: Some((quarters, floor)),
            on_rollback: false,
            ended: false,
            latch,
            once: None,
        })
    };
    let ended = Some(nu::Rule {
        share: None,
        on_rollback: false,
        ended: true,
        latch: false,
        once: None,
    });
    vec![
        ("none", None, 100),
        ("R-half-100", share(2, 100, false), 100),
        ("R-half-1000", share(2, 1_000, false), 1_000),
        ("R-3q-100", share(3, 100, false), 100),
        ("R-3q-1000", share(3, 1_000, false), 1_000),
        ("L-half-100", share(2, 100, true), 100),
        ("L-3q-100", share(3, 100, true), 100),
        ("E", ended, 100),
    ]
}

fn told_line(name: &str, hosts: u64, rule: &str, run: &Run, told: &Told) -> String {
    let (state, reason) = told.last.unwrap();
    let (by_share, by_ended) = nu::HELD.with(std::cell::Cell::get);
    let share = told
        .first_share
        .map(|(served, gets)| format!("{served}/{gets}"));
    format!(
        "SROW {name} hosts={hosts} rule={rule} state={state:?} reason={reason:?} on_build={} colors_done={} \
         first_done_tick={:?} stop_tick={} hold_alarm_tick={:?} held_by_share={by_share} \
         held_by_ended={by_ended} cold_most={} canary_first_share={share:?}",
        run.on_build(),
        told.done,
        told.first_done,
        told.stop,
        told.alarm,
        told.cold_most,
    )
}

fn forward(plan: Plan) {
    for (rule_name, rule, floor) in rules() {
        nu::reset(rule);
        let mut run = Run::new(plan);
        let first = lasting(start(A, release(1, NEW)));
        let told = run.wave(first, |color| lasting(start(color, release(1, NEW))), floor);
        println!(
            "{}",
            told_line(plan.name, plan.hosts, rule_name, &run, &told)
        );
    }
    nu::reset(None);
}

fn plan(name: &'static str, hosts: u64, build: Build) -> Plan {
    Plan {
        name,
        hosts,
        build,
        rate: 1_000.0,
        share0: 0.9,
        age0_s: DAY_S,
        back: None,
        canary_rate: None,
        hourly: None,
        resumes: 0,
        until_read: false,
    }
}

fn back(plan: Plan) {
    let share = |quarters, on_rollback| {
        Some(nu::Rule {
            share: Some((quarters, 100)),
            on_rollback,
            ended: false,
            latch: false,
            once: None,
        })
    };
    let rules = [
        ("none", None),
        ("R-half-100-off", share(2, false)),
        ("R-half-100-on", share(2, true)),
        ("R-3q-100-off", share(3, false)),
        ("R-3q-100-on", share(3, true)),
    ];
    for (rule_name, rule) in rules {
        nu::reset(None);
        let mut run = Run::new(plan);
        let first = lasting(start(A, release(1, NEW)));
        let told = run.wave(first, |color| lasting(start(color, release(1, NEW))), 100);
        let ahead = (told.last.unwrap(), run.on_build(), told.stop);
        nu::reset(rule);
        run.returning = true;
        let told = run.wave(rollback(A), rollback, 100);
        println!(
            "{} forward={ahead:?}",
            told_line(plan.name, plan.hosts, rule_name, &run, &told).replacen("SROW", "BROW", 1)
        );
    }
    nu::reset(None);
}

#[test]
fn no_use_share_rows() {
    for hosts in [24, 96] {
        let p = |name, build| plan(name, hosts, build);
        let lost = |kept: f64, tau_s: f64, ended: f64| Build {
            kept,
            tau_s,
            ended,
            ..SOUND
        };
        let flat = |share: f64| Build { share, ..SOUND };
        let scan = |scan_x: f64, scan_s: f64| Build {
            scan_x,
            scan_s,
            ..SOUND
        };
        let at = |rate: f64, share0: f64, row: Plan| Plan {
            rate,
            share0,
            ..row
        };
        let rows = vec![
            p("s-0.9", SOUND),
            at(1_000.0, 0.5, p("s-0.5", flat(0.5))),
            at(1_000.0, 0.1, p("s-0.1", flat(0.1))),
            p("a0", flat(0.0)),
            p("a1-10", flat(0.1)),
            p("a1-1e3", flat(0.001)),
            p("a2-t10", lost(0.0, 10.0, 0.0)),
            p("a2-t100", lost(0.0, 100.0, 0.0)),
            p("a2-t1000", lost(0.0, 1_000.0, 0.0)),
            p("a3", SOUND),
            p("a4-t10", lost(0.4, 10.0, 0.6)),
            p("a4-t100", lost(0.4, 100.0, 0.6)),
            p("a4-t1000", lost(0.4, 1_000.0, 0.6)),
            p("scan-1x-60s", scan(1.0, 60.0)),
            p("scan-3x-60s", scan(3.0, 60.0)),
            p("scan-1x-wave", scan(1.0, f64::INFINITY)),
            p("scan-3x-wave", scan(3.0, f64::INFINITY)),
            p("lives-60s", lost(5.0 / 6.0, 60.0, 1.0 / 6.0)),
            at(0.1, 0.9, p("few-0.1", SOUND)),
            at(1.0, 0.9, p("few-1", SOUND)),
            at(10.0, 0.9, p("few-10", SOUND)),
            at(10.0, 0.5, p("few-10-s0.5", flat(0.5))),
            at(10.0, 0.1, p("few-10-s0.1", flat(0.1))),
            at(30.0, 0.1, p("few-30-s0.1", flat(0.1))),
            Plan {
                age0_s: 60.0,
                ..p("young", SOUND)
            },
            p("e-new-5min", lost(5.0 / 6.0, 60.0, 0.86)),
            p("e-new-1min", lost(5.0 / 6.0, 60.0, 0.58)),
            p("e-unswept-0.3", lost(1.0, 0.0, 0.3)),
            p("e-unswept-0.6", lost(1.0, 0.0, 0.6)),
            at(30.0, 0.9, p("a2-t100-rate30", lost(0.0, 100.0, 0.0))),
            at(10.0, 0.9, p("a2-t100-rate10", lost(0.0, 100.0, 0.0))),
            at(1.0, 0.9, p("a2-t100-rate1", lost(0.0, 100.0, 0.0))),
            at(30.0, 0.9, p("a1-10-rate30", flat(0.1))),
            at(10.0, 0.9, p("a1-10-rate10", flat(0.1))),
            at(1.0, 0.9, p("a1-10-rate1", flat(0.1))),
        ];
        for row in rows {
            forward(row);
        }
        for tau_s in [100.0, 1_000.0] {
            back(Plan {
                back: Some(lost(0.0, tau_s, 0.0)),
                ..p(
                    if tau_s < 500.0 {
                        "back-t100"
                    } else {
                        "back-t1000"
                    },
                    lost(0.0, tau_s, 0.0),
                )
            });
        }
    }
}

const ONCE: nu::Rule = nu::Rule {
    share: None,
    on_rollback: false,
    ended: false,
    latch: false,
    once: Some(1_000),
};

fn once(plan: Plan) -> (Run, Told) {
    nu::reset(Some(ONCE));
    let mut run = Run::new(plan);
    let first = lasting(start(A, release(1, NEW)));
    let told = run.wave(first, |color| lasting(start(color, release(1, NEW))), 1_000);
    (run, told)
}

fn once_line(tag: &str, plan: &Plan, run: &Run, told: &Told) -> String {
    let (state, reason) = told.last.unwrap();
    let read = (nu::READ.with(std::cell::Cell::get))
        .map(|(at, served, gets)| format!("shard{at}:{served}/{gets}"));
    let halt = told.halted_at.map(|(tick, on_build, lost)| {
        let name = if lost { "HitsLost" } else { "other" };
        format!("{name}@tick{tick}:on_build{on_build}")
    });
    format!(
        "{tag} {} hosts={} rate={} canary_rate={:?} state={state:?} reason={reason:?} first_halt={halt:?} \
         on_build={} colors_done={} stop_tick={} hold_alarm_tick={:?} cold_most={} read={read:?} resumed={}",
        plan.name,
        plan.hosts,
        plan.rate,
        plan.canary_rate,
        run.on_build(),
        told.done,
        told.stop,
        told.alarm,
        told.cold_most,
        told.resumed,
    )
}

fn attacks(hosts: u64) -> Vec<Plan> {
    let p = |name, build| plan(name, hosts, build);
    let lost = |kept: f64, tau_s: f64, ended: f64| Build {
        kept,
        tau_s,
        ended,
        ..SOUND
    };
    let flat = |share: f64| Build { share, ..SOUND };
    vec![
        p("a0", flat(0.0)),
        p("a1-10", flat(0.1)),
        p("a1-1e3", flat(0.001)),
        p("a2-t10", lost(0.0, 10.0, 0.0)),
        p("a2-t100", lost(0.0, 100.0, 0.0)),
        p("a2-t1000", lost(0.0, 1_000.0, 0.0)),
        p("a3", SOUND),
        p("a4-t10", lost(0.4, 10.0, 0.6)),
        p("a4-t100", lost(0.4, 100.0, 0.6)),
        p("a4-t1000", lost(0.4, 1_000.0, 0.6)),
    ]
}

fn sounds(hosts: u64) -> Vec<Plan> {
    let p = |name, build| plan(name, hosts, build);
    let lost = |kept: f64, tau_s: f64, ended: f64| Build {
        kept,
        tau_s,
        ended,
        ..SOUND
    };
    let flat = |share: f64| Build { share, ..SOUND };
    let scan = |scan_x: f64, scan_s: f64| Build {
        scan_x,
        scan_s,
        ..SOUND
    };
    let at = |rate: f64, share0: f64, row: Plan| Plan {
        rate,
        share0,
        ..row
    };
    vec![
        p("s-0.9", SOUND),
        at(1_000.0, 0.5, p("s-0.5", flat(0.5))),
        at(1_000.0, 0.1, p("s-0.1", flat(0.1))),
        p("scan-1x-60s", scan(1.0, 60.0)),
        p("scan-3x-60s", scan(3.0, 60.0)),
        p("scan-1x-wave", scan(1.0, f64::INFINITY)),
        p("scan-3x-wave", scan(3.0, f64::INFINITY)),
        p("lives-60s", lost(5.0 / 6.0, 60.0, 1.0 / 6.0)),
        at(0.1, 0.9, p("few-0.1", SOUND)),
        at(1.0, 0.9, p("few-1", SOUND)),
        at(10.0, 0.9, p("few-10", SOUND)),
        at(10.0, 0.5, p("few-10-s0.5", flat(0.5))),
        at(10.0, 0.1, p("few-10-s0.1", flat(0.1))),
        at(30.0, 0.1, p("few-30-s0.1", flat(0.1))),
        Plan {
            age0_s: 60.0,
            ..p("young", SOUND)
        },
        p("e-new-5min", lost(5.0 / 6.0, 60.0, 0.86)),
        p("e-unswept-0.6", lost(1.0, 0.0, 0.6)),
        Plan {
            canary_rate: Some(0.0),
            ..p("i0", SOUND)
        },
        at(0.0, 0.9, p("i1", SOUND)),
    ]
}

#[test]
fn no_use_once_rows() {
    for hosts in [24, 96] {
        let traffics = [
            (1_000.0, None),
            (100.0, None),
            (30.0, None),
            (10.0, None),
            (1_000.0, Some(1.0)),
        ];
        for (rate, canary_rate) in traffics {
            for row in attacks(hosts) {
                let row = Plan {
                    rate,
                    canary_rate,
                    ..row
                };
                let (run, told) = once(row);
                println!("{}", once_line("CROW", &row, &run, &told));
            }
        }
        for row in sounds(hosts) {
            let (run, told) = once(row);
            println!("{}", once_line("CSOUND", &row, &run, &told));
        }
        let resumed = [
            plan(
                "scan-3x-60s",
                hosts,
                Build {
                    scan_x: 3.0,
                    scan_s: 60.0,
                    ..SOUND
                },
            ),
            attacks(hosts)[4],
        ];
        for row in resumed {
            let row = Plan { resumes: 1, ..row };
            let (run, told) = once(row);
            println!("{}", once_line("CRESUME", &row, &run, &told));
        }
        let back = Plan {
            back: Some(attacks(hosts)[4].build),
            ..attacks(hosts)[4]
        };
        nu::reset(None);
        let mut run = Run::new(back);
        let first = lasting(start(A, release(1, NEW)));
        run.wave(first, |color| lasting(start(color, release(1, NEW))), 1_000);
        nu::reset(Some(ONCE));
        run.returning = true;
        let told = run.wave(rollback(A), rollback, 1_000);
        println!("{}", once_line("CBACK", &back, &run, &told));
    }
    nu::reset(None);
}

#[test]
fn no_use_once_odds() {
    const WAVES: u64 = 2_000;
    for hosts in [24, 96] {
        for scan_x in [1.0, 3.0] {
            let mut halted = 0;
            let mut read = 0;
            for wave in 0..WAVES {
                let build = Build {
                    scan_x,
                    scan_s: 60.0,
                    ..SOUND
                };
                let row = Plan {
                    hourly: Some((wave + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
                    until_read: true,
                    ..plan("odds", hosts, build)
                };
                let (_, told) = once(row);
                halted += u64::from(told.halted_at.is_some_and(|(_, _, lost)| lost));
                read += u64::from(nu::READ.with(std::cell::Cell::get).is_some());
            }
            println!(
                "OROW hosts={hosts} scan_x={scan_x} waves={WAVES} read={read} halted={halted}"
            );
        }
    }
    nu::reset(None);
}
