use super::*;
use crate::failover::report::{Ended, Hold};

const S: u64 = 1_000_000;
const TICK: u64 = 10 * S;
const DARK: u64 = 5 * S;
const NAMED: u64 = 63 * S;
const LIFE: u64 = 1_800 * S;
const FOREIGN: [u8; 32] = [0x77; 32];
const WAIT: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Sound,
    NeverServes,
    Quiet,
    Ends { life: u64 },
    Withdraws,
    Damaged,
    Cold,
    Refused,
    Stays,
    NamesNone,
    TakesBeside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Owner {
    Up { opened_us: u64, named: bool },
    Down { until_us: u64, ended: Ended },
    Struck,
    Held,
    Withdrawn,
    Silent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agents {
    WithRestart,
    Ahead,
    JustAhead,
    Never,
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    name: &'static str,
    cap: u32,
    kind: Kind,
    first: usize,
    only: bool,
    takeover_us: Option<u64>,
    life: u64,
    third: bool,
    mend: Option<Road>,
    spoil: Option<(usize, Road)>,
    inventory: bool,
    late: Option<usize>,
    lag_us: Option<u64>,
    strikers: Option<fn(u64) -> bool>,
}

#[derive(Debug, Clone, Default)]
struct Acts {
    resumes: usize,
    rollbacks: usize,
    starts: usize,
    abandons: usize,
    holds: usize,
    refused: Vec<String>,
    renewals: usize,
    moves: usize,
}

struct Run {
    plan: Plan,
    world: World,
    gate: Gate,
    owners: BTreeMap<Shard, (Owner, Kind)>,
    out_since: BTreeMap<Shard, u64>,
    striking: BTreeSet<Host>,
    landed: BTreeMap<Host, u64>,
    built: BTreeMap<Host, [u8; 32]>,
    agents: Agents,
    backing: Option<Color>,
    files_back: bool,
    named: Vec<(Shard, Host, u64)>,
    also: Vec<([u8; 32], FormatSet)>,
    road: &'static str,
    waiting: Vec<Action>,
    restarts: usize,
    ticks: usize,
    until_us: u64,
    last: (State, Option<Reason>),
    alarm: bool,
    alarm_at: Option<usize>,
    acts: Acts,
    stop: usize,
    out_most: usize,
    out_ticks: usize,
    out_shard_ticks: usize,
    pair_most: usize,
    trace: Vec<String>,
    stop_restarts: usize,
    stop_pair: (State, Option<Reason>),
    stop_new: usize,
    stop_out: usize,
    said: Vec<String>,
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
        let mut record = shard_record(number as u32, number, Some(standby));
        let generation = record.generation.get() as u32;
        record.checkpoint = Some(NamedCheckpoint {
            session: session_of(generation, record.attempts * 2),
            ..NamedCheckpoint::default()
        });
        world.put(record);
    }
    world
}

fn brief(decision: &Decision) -> String {
    match decision {
        Decision::Accepted => "Accepted".to_owned(),
        Decision::Admitted(_) => "Admitted".to_owned(),
        Decision::Refused(reason) => format!("Refused({reason:?})"),
    }
}

impl Run {
    fn new(plan: Plan) -> Self {
        let bounds = Bounds::new(plan.cap, 1, TICK, 900 * S, 300 * S, 30 * S, 0, LIFE).unwrap();
        let mut gate = Gate::new(bounds);
        gate.rebuild([], [], None, 0).unwrap();
        let mut world = zone(24);
        world.inputs.inventory = plan.inventory;
        let up = |at: &Shard| {
            let (opened_us, named) = (0, true);
            (*at, (Owner::Up { opened_us, named }, Kind::Sound))
        };
        let owners = world.records.keys().map(up).collect();
        Self {
            plan,
            world,
            gate,
            owners,
            out_since: BTreeMap::new(),
            striking: BTreeSet::new(),
            landed: BTreeMap::new(),
            built: BTreeMap::new(),
            agents: Agents::WithRestart,
            backing: None,
            files_back: false,
            named: Vec::new(),
            also: Vec::new(),
            road: "wait",
            waiting: Vec::new(),
            restarts: 0,
            ticks: 0,
            until_us: 0,
            last: (State::Idle, None),
            alarm: false,
            alarm_at: None,
            acts: Acts::default(),
            stop: 0,
            out_most: 0,
            out_ticks: 0,
            out_shard_ticks: 0,
            pair_most: 0,
            trace: Vec::new(),
            stop_restarts: 0,
            stop_pair: (State::Idle, None),
            stop_new: 0,
            stop_out: 0,
            said: Vec::new(),
        }
    }

    fn turn(&mut self, at: Shard) -> bool {
        let now_us = self.world.now_us;
        let (owner, mut kind) = self.owners[&at];
        let record = self.world.records.get_mut(&at).unwrap();
        let next = match owner {
            Owner::Down { until_us, ended } if until_us <= now_us => {
                let home = record.owner;
                if self.files_back && self.built.get(&home) == Some(&NEW) {
                    kind = Kind::Sound;
                    self.built.insert(home, OLD);
                    self.striking.remove(&home);
                    self.landed.remove(&home);
                }
                if kind == Kind::Refused {
                    let mut entry = serving_entry(record);
                    entry.recovery.outcome = Some(RecoveryOutcome::Refused);
                    (entry.serving, entry.served) = (None, None);
                    entry.hold = Some(Hold::Held);
                    self.world.entries.insert(at, entry);
                    self.world.unreported.retain(|shard| *shard != at);
                    self.owners.insert(at, (Owner::Held, kind));
                    return true;
                }
                record.attempts += 1;
                if kind == Kind::NeverServes {
                    let until_us = until_us + DARK;
                    self.owners
                        .insert(at, (Owner::Down { until_us, ended }, kind));
                    return true;
                }
                let mut entry = VolumeEntry {
                    ended: Some(ended),
                    ..serving_entry(record)
                };
                match kind {
                    Kind::Quiet => entry.served = Some(0),
                    Kind::Damaged => entry.retention = damaged(),
                    Kind::Cold => entry.retention = None,
                    _ => {}
                }
                self.world.entries.insert(at, entry);
                self.world.unreported.retain(|shard| *shard != at);
                Owner::Up {
                    opened_us: until_us,
                    named: false,
                }
            }
            Owner::Down { .. } | Owner::Struck | Owner::Held | Owner::Withdrawn | Owner::Silent => {
                return false;
            }
            Owner::Up { opened_us, named } => {
                let late_us = (self.plan.late).map_or(0, |late| late as u64 * TICK);
                let end_us = match kind {
                    Kind::Ends { life } => opened_us.max(late_us) + life,
                    Kind::Withdraws => opened_us + 20 * S,
                    _ => u64::MAX,
                };
                let names = !named && kind != Kind::NamesNone;
                let named_us = if names { opened_us + NAMED } else { u64::MAX };
                if named_us.min(end_us) > now_us {
                    return false;
                }
                if named_us < end_us {
                    let generation = record.generation.get() as u32;
                    record.checkpoint = Some(NamedCheckpoint {
                        session: session_of(generation, record.attempts * 2),
                        ..NamedCheckpoint::default()
                    });
                    Owner::Up {
                        opened_us,
                        named: true,
                    }
                } else if kind == Kind::Withdraws {
                    let entry = self.world.entries.get_mut(&at).unwrap();
                    entry.withdrawal = Some(Withdrawal::Conflict);
                    entry.serving = Some(Serving::Withdrawn);
                    Owner::Withdrawn
                } else {
                    self.world.unreported.push(at);
                    let until_us = end_us + DARK;
                    Owner::Down {
                        until_us,
                        ended: Ended::Fault,
                    }
                }
            }
        };
        self.owners.insert(at, (next, kind));
        true
    }
}

impl Run {
    fn serves(&self, at: Shard) -> bool {
        matches!(self.owners[&at].0, Owner::Up { .. })
    }

    fn strikes(&mut self) {
        let now_us = self.world.now_us;
        if self.plan.kind == Kind::TakesBeside
            && self.plan.late.is_some_and(|late| self.ticks >= late)
        {
            let strikes = self.plan.strikers.unwrap_or(|_| true);
            let built = &self.built;
            let on = |(at, _): (&Host, &Hosted)| {
                (built.get(at) == Some(&NEW) && strikes(at.get())).then_some(*at)
            };
            self.striking = self.world.hosts.iter().filter_map(on).collect();
        }
        if let Some(lag_us) = self.plan.lag_us {
            let due =
                |(at, landed_us): (&Host, &u64)| (*landed_us + lag_us <= now_us).then_some(*at);
            self.striking = self.landed.iter().filter_map(due).collect();
        }
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            let record = self.world.records[&at];
            let struck = (record.standby).is_some_and(|standby| self.striking.contains(&standby));
            let (owner, kind) = self.owners[&at];
            match (owner, struck) {
                (Owner::Up { .. }, true) => {
                    self.world.unreported.push(at);
                    self.owners.insert(at, (Owner::Struck, kind));
                }
                (Owner::Struck, false) => {
                    let (until_us, ended) = (now_us + DARK, Ended::Fault);
                    self.owners
                        .insert(at, (Owner::Down { until_us, ended }, kind));
                }
                _ => {}
            }
            match self.serves(at) {
                true => self.out_since.remove(&at),
                false => Some(*self.out_since.entry(at).or_insert(now_us)),
            };
        }
        let Some(takeover_us) = self.plan.takeover_us else {
            return;
        };
        let due: Vec<Shard> = (self.out_since.iter())
            .filter(|(_, since_us)| **since_us + takeover_us <= now_us)
            .map(|(at, _)| *at)
            .collect();
        for at in due {
            let record = self.world.records.get_mut(&at).unwrap();
            let Some(standby) = record.standby.filter(|standby| *standby != record.owner) else {
                continue;
            };
            let former = record.owner;
            record.owner = standby;
            record.attempts += 1;
            record.standby = None;
            self.named.push((at, former, now_us + 120 * S));
            (self.world.states).insert(at, (ShardState::NoCandidate, None));
            let mut entry = VolumeEntry {
                ended: Some(Ended::Takeover),
                ..serving_entry(record)
            };
            entry.recovery.kind = Some(RecoveryKind::Takeover);
            self.world.entries.insert(at, entry);
            self.world.unreported.retain(|shard| *shard != at);
            let kind = match self.striking.contains(&standby) {
                true => self.plan.kind,
                false => Kind::Sound,
            };
            let (opened_us, named) = (now_us, false);
            self.owners
                .insert(at, (Owner::Up { opened_us, named }, kind));
            self.out_since.remove(&at);
            self.said.push(format!(
                "t{} takeover of {} by {}",
                self.ticks,
                at.get(),
                standby.get()
            ));
        }
    }

    fn deliver(&mut self) {
        let view = self.world.observation();
        let waiting = std::mem::take(&mut self.waiting);
        let read: Vec<(Action, Result<(), Reason>)> = (waiting.into_iter())
            .map(|action| (action, self.gate.deliverable(action.id, &view)))
            .collect();
        for (action, verdict) in read {
            match verdict {
                Ok(()) => {}
                Err(Reason::Unknown) => continue,
                Err(_) => {
                    self.waiting.push(action);
                    continue;
                }
            }
            self.gate.sent(action.id);
            let at = action.shard.0;
            let record = self.world.records[&at];
            if record.attempts != action.shard.2 || record.owner != action.host {
                continue;
            }
            if !self.serves(at) {
                self.waiting.push(action);
                continue;
            }
            let ActionKind::Restart { digest, .. } = action.kind else {
                continue;
            };
            self.restarts += 1;
            let shows = match self.plan.only {
                true => self.restarts == self.plan.first,
                false => self.restarts >= self.plan.first,
            };
            let kind = match digest == NEW && shows {
                true => self.plan.kind,
                false => Kind::Sound,
            };
            if kind == Kind::Stays {
                self.world.entries.get_mut(&at).unwrap().exit = exit(action.id, resumed());
                continue;
            }
            match kind {
                Kind::TakesBeside => self.striking.insert(action.host),
                _ => self.striking.remove(&action.host),
            };
            let (until_us, ended) = (self.world.now_us + DARK, Ended::Rerun);
            self.owners
                .insert(at, (Owner::Down { until_us, ended }, kind));
            self.world.unreported.push(at);
            if self.agents != Agents::Never {
                self.world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
            }
            self.built.insert(action.host, digest);
            match digest == NEW {
                true => self.landed.insert(action.host, self.world.now_us),
                false => self.landed.remove(&action.host),
            };
        }
    }

    fn step(&mut self, commands: Vec<Command>) -> TickOutcome {
        self.world.later(TICK);
        self.ticks += 1;
        self.designate();
        if let (Agents::JustAhead, Some(color)) = (self.agents, self.backing) {
            let built = &self.built;
            let next = (self.world.hosts.iter_mut()).find(|(at, hosted)| {
                hosted.placement.color == color && built.get(*at) == Some(&NEW)
            });
            if let Some((_, hosted)) = next {
                hosted.digest = Some(OLD);
            }
        }
        if let Some((_, spoil)) = self.plan.spoil.filter(|(at, _)| *at == self.ticks) {
            spoil(self);
        }
        let shards: Vec<Shard> = self.owners.keys().copied().collect();
        for at in shards {
            while self.turn(at) {}
        }
        self.strikes();
        let outcome = self.gate.tick(&self.world.observation(), commands);
        for action in &outcome.abandoned {
            let at = action.shard.0;
            let record = self.world.records[&at];
            let stands = record.owner == action.host && record.attempts == action.shard.2;
            if stands && self.serves(at) {
                let cancel = exit(cancel_identity(action.id), resumed());
                self.world.entries.get_mut(&at).unwrap().exit = cancel;
            }
        }
        let out = self.out_since.len();
        let lone = (self.world.records.values())
            .filter(|record| record.standby.is_none())
            .count();
        self.out_most = self.out_most.max(out);
        self.out_ticks += usize::from(out > 0);
        self.out_shard_ticks += out;
        self.pair_most = self.pair_most.max(lone);
        self.deliver();
        self.waiting.extend(&outcome.admitted);
        if (outcome.state, outcome.reason) != self.last {
            let line = format!("t{}:{:?}/{:?}", self.ticks, outcome.state, outcome.reason);
            self.trace.push(line);
        }
        self.last = (outcome.state, outcome.reason);
        self.alarm = outcome.hold_alarm;
        if outcome.hold_alarm && self.alarm_at.is_none() {
            self.alarm_at = Some(self.ticks);
        }
        outcome
    }
}

impl Run {
    fn designate(&mut self) {
        let now_us = self.world.now_us;
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.named)
            .into_iter()
            .partition(|(_, _, at_us)| *at_us <= now_us);
        self.named = later;
        for (at, standby, _) in due {
            let record = self.world.records.get_mut(&at).unwrap();
            if record.standby.is_none() && record.owner != standby {
                record.standby = Some(standby);
                (self.world.states).insert(at, (ShardState::Protected, None));
            }
        }
    }

    fn idle(&mut self, ticks: usize) {
        for _ in 0..ticks {
            self.step(Vec::new());
        }
    }

    fn note(&mut self, word: &str, decision: &Decision) {
        if *decision != Decision::Accepted {
            let line = format!("t{} {word} {}", self.ticks, brief(decision));
            self.acts.refused.push(line);
        }
    }

    /// One `Start` or `Rollback` of release `id` toward `target` for the color `colors[at]`, alone in its tick or
    /// behind a `Resume` in one batch.
    fn order(
        &mut self,
        id: u64,
        target: [u8; 32],
        colors: [Color; 2],
        at: usize,
        back: bool,
        batch: bool,
    ) -> Decision {
        let life = if id == 1 { self.plan.life } else { LIFE };
        let until_us = self.world.now_us + TICK + life;
        let mut release = Release {
            colors: colors.to_vec(),
            ..release(id, target)
        };
        release.formats.extend(self.also.iter().copied());
        let authorization = Authorization {
            wave: Wave {
                zone: ZONE,
                color: colors[at],
            },
            target,
            until_us,
        };
        let first = batch.then(resumption);
        let order = mint();
        let command = match back {
            true => Command::Rollback {
                release,
                authorization,
                order,
            },
            false => Command::Start {
                release,
                authorization,
                order,
            },
        };
        match back {
            true => self.acts.rollbacks += 1,
            false => self.acts.starts += 1,
        }
        let commands = match first {
            Some(resume) => {
                self.acts.resumes += 1;
                vec![resume, command]
            }
            None => vec![command],
        };
        let outcome = self.step(commands);
        let decision = *outcome.decisions.last().unwrap();
        if batch {
            self.note("Resume of the batch", &outcome.decisions[0]);
        }
        let word = if back { "Rollback" } else { "Start" };
        self.note(&format!("{word} {id}"), &decision);
        if decision == Decision::Accepted {
            self.until_us = until_us;
            self.backing = back.then_some(colors[at]);
        }
        decision
    }

    /// Runs release `id` as a wave: the next color's command behind each `Done`. Ends at the second `Done`, at a
    /// halt, behind `ticks` ticks, and where `alarm_stops` at the tick the hold alarm reads true.
    #[expect(clippy::too_many_arguments)]
    fn wave(
        &mut self,
        id: u64,
        target: [u8; 32],
        colors: [Color; 2],
        back: bool,
        ticks: usize,
        alarm_stops: bool,
        installed: bool,
    ) -> bool {
        if !installed && self.order(id, target, colors, 0, back, false) != Decision::Accepted {
            return false;
        }
        let mut done = 0;
        for _ in 0..ticks {
            match (self.last.0, done) {
                (State::Halted, _) => return false,
                (State::Done, 0) => {
                    if self.order(id, target, colors, 1, back, false) != Decision::Accepted {
                        return false;
                    }
                    done = 1;
                    continue;
                }
                (State::Done, _) => return true,
                _ if alarm_stops && self.alarm => return false,
                _ if !alarm_stops && self.world.now_us + 3 * TICK >= self.until_us => {
                    let at = usize::from(done > 0);
                    if self.order(id, target, colors, at, back, false) == Decision::Accepted {
                        match back {
                            true => self.acts.rollbacks -= 1,
                            false => self.acts.starts -= 1,
                        }
                        self.acts.renewals += 1;
                    }
                    continue;
                }
                _ => {}
            }
            self.step(Vec::new());
        }
        false
    }

    fn resume(&mut self) -> Decision {
        self.acts.resumes += 1;
        let outcome = self.step(vec![resumption()]);
        let decision = outcome.decisions[0];
        self.note("Resume", &decision);
        decision
    }

    fn abandon(&mut self, ids: Vec<ExitOperation>) -> usize {
        if ids.is_empty() {
            return 0;
        }
        let commands: Vec<Command> = (ids.iter())
            .map(|id| Command::Abandon { id: *id })
            .collect();
        self.acts.abandons += ids.len();
        let outcome = self.step(commands);
        for decision in &outcome.decisions {
            self.note("Abandon", decision);
        }
        ids.len()
    }

    fn abandon_all(&mut self) -> usize {
        let ids = self.gate.unreleased().map(|action| action.id).collect();
        self.abandon(ids)
    }

    /// RB-wave step 7 for each unreleased restart that its proof 3, 4 or 5 serves on the model's own state.
    fn abandon_proved(&mut self) -> usize {
        let proved = |action: &&Action| {
            let (at, generation, attempts) = action.shard;
            let record = self.world.records[&at];
            let entry = self.world.entries[&at];
            let moved = record.owner != action.host || record.generation != generation;
            let again = (entry.exit).is_some_and(|exit| {
                exit.operation == action.id && matches!(exit.status, ExitStatus::Resumed(_))
            });
            let later = record.attempts > attempts
                && self.serves(at)
                && entry.serving == Some(Serving::Serving)
                && entry.hold.is_none();
            moved || (again && action.retry > 0) || later
        };
        let ids = (self.gate.unreleased())
            .filter(proved)
            .map(|action| action.id)
            .collect();
        self.abandon(ids)
    }

    fn hold(&mut self, on: bool) {
        self.acts.holds += 1;
        self.world.inputs.operator = on;
    }

    /// Waits for the end of the authorization that the gate holds, as RB-emergency-stop step 2 asks ahead of an
    /// `Abandon`.
    fn lapse(&mut self) {
        while self.world.now_us < self.until_us {
            self.step(Vec::new());
        }
        self.step(Vec::new());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    W,
    Q,
}

impl Run {
    fn built_new(&self) -> usize {
        (self.built.values())
            .filter(|digest| **digest == NEW)
            .count()
    }

    fn agents_ahead(&mut self) -> usize {
        let mut moved = 0;
        for hosted in self.world.hosts.values_mut() {
            moved += usize::from(hosted.digest != Some(OLD));
            hosted.digest = Some(OLD);
        }
        moved
    }

    fn agents_follow(&mut self) -> usize {
        let mut moved = 0;
        for (at, hosted) in self.world.hosts.iter_mut() {
            if self.built.get(at) == Some(&OLD) && hosted.digest != Some(OLD) {
                hosted.digest = Some(OLD);
                moved += 1;
            }
        }
        moved
    }

    fn agents_return(&mut self) -> usize {
        let mut moved = 0;
        for (at, hosted) in self.world.hosts.iter_mut() {
            if self.built.get(at) == Some(&NEW) && hosted.digest != Some(NEW) {
                hosted.digest = Some(NEW);
                moved += 1;
            }
        }
        moved
    }

    fn builds(&self) -> (usize, usize, usize) {
        let count = |digest: Option<[u8; 32]>| {
            (self.world.hosts.values())
                .filter(|hosted| hosted.digest == digest)
                .count()
        };
        let (new, old) = (count(Some(NEW)), count(Some(OLD)));
        (new, old, self.world.hosts.len() - new - old)
    }

    fn stopped(&mut self) {
        self.stop = self.ticks;
        self.stop_pair = self.last;
        self.stop_new = self.builds().0;
        self.stop_out = self.out_since.len();
        (
            self.out_most,
            self.out_ticks,
            self.out_shard_ticks,
            self.pair_most,
        ) = (0, 0, 0, 0);
        self.acts = Acts::default();
        self.trace.clear();
        self.stop_restarts = self.restarts;
    }

    fn row(&self, way: Way) {
        let Plan { name, cap, .. } = self.plan;
        let (new, old, other) = self.builds();
        let served = self.owners.len() - self.out_since.len();
        let paired = (self.world.records.values())
            .filter(|record| record.standby.is_some())
            .count();
        let Acts {
            resumes,
            rollbacks,
            starts,
            abandons,
            holds,
            refused,
            renewals,
            moves,
        } = &self.acts;
        let target = (self.gate.installed()).map(|(release, _)| (release.id, release.target[0]));
        println!(
            "ROW {name} way={way:?} road={} cap={cap} stop={:?}/{:?}@{} first_alarm={:?} stop_new={} stop_out={} | \
             end={:?}/{:?}+{} halt={:?} alarm={} installed={target:?} new={new} old={old} other={other} \
             built_new={} \
             served={served}/24 paired={paired}/24 unreleased={} road_restarts={} | resumes={resumes} \
             rollbacks={rollbacks} starts={starts} abandons={abandons} holds={holds} moves={moves} \
             renewals={renewals} | out_most={} out_ticks={} \
             out_shard_ticks={} lone_most={} | refused={refused:?} said={:?} trace={:?}",
            self.road,
            self.stop_pair.0,
            self.stop_pair.1,
            self.stop,
            self.alarm_at,
            self.stop_new,
            self.stop_out,
            self.last.0,
            self.last.1,
            self.ticks - self.stop,
            self.gate.halt(),
            self.alarm,
            self.built_new(),
            self.gate.unreleased().count(),
            self.restarts - self.stop_restarts,
            self.out_most,
            self.out_ticks,
            self.out_shard_ticks,
            self.pair_most,
            self.said,
            &self.trace[self.trace.len().saturating_sub(16)..],
        );
    }

    fn move_strays(&mut self) {
        let owners: BTreeSet<Host> = (self.world.records.values())
            .map(|record| record.owner)
            .collect();
        let strays: Vec<Host> = (self.world.hosts.iter())
            .filter(|(at, hosted)| hosted.digest != Some(OLD) && !owners.contains(at))
            .map(|(at, _)| *at)
            .collect();
        for stray in strays {
            let id = MoveId::new([7; 16]);
            self.acts.moves += 1;
            let outcome = self.step(vec![Command::HostMove { host: stray, id }]);
            let decision = outcome.decisions[0];
            self.note("HostMove", &decision);
            if decision != Decision::Accepted {
                continue;
            }
            let hosted = self.world.hosts.get_mut(&stray).unwrap();
            hosted.digest = Some(OLD);
            hosted.boot += 1;
            self.striking.remove(&stray);
            self.landed.remove(&stray);
            let outcome = self.step(vec![Command::HostMoved { host: stray, id }]);
            self.note("HostMoved", &outcome.decisions[0]);
        }
    }

    fn silence(&mut self, number: u32) {
        let at = shard(number);
        let kind = self.owners[&at].1;
        self.owners.insert(at, (Owner::Silent, kind));
        self.world.unreported.push(at);
        let owner = self.world.records[&at].owner;
        self.world.unhealthy.push(owner);
    }

    fn sound_again(&mut self, number: u32) {
        let at = shard(number);
        let kind = self.owners[&at].1;
        let (until_us, ended) = (self.world.now_us + DARK, Ended::Fault);
        self.owners
            .insert(at, (Owner::Down { until_us, ended }, kind));
        let owner = self.world.records[&at].owner;
        self.world.unhealthy.retain(|host| *host != owner);
    }
}

fn plan(name: &'static str, cap: u32, kind: Kind) -> Plan {
    Plan {
        name,
        cap,
        kind,
        first: 1,
        only: false,
        takeover_us: None,
        life: LIFE,
        third: false,
        mend: None,
        spoil: None,
        inventory: true,
        late: None,
        lag_us: None,
        strikers: None,
    }
}

/// The forward wave to its stop, then `WAIT` ticks with no act (W) or the road (Q). `alarm_stops` ends the forward
/// wave at the tick the hold alarm reads true, for a standing hold.
fn play(plan: Plan, way: Way, alarm_stops: bool, (name, road): (&'static str, Road)) {
    let mut run = Run::new(plan);
    if plan.third {
        run.also.push((THIRD, ahead()));
    }
    let done = run.wave(1, NEW, [A, B], false, 600, alarm_stops, false);
    run.stopped();
    if done {
        run.said.push("the forward wave read Done twice".to_owned());
    }
    match way {
        Way::W => run.idle(WAIT),
        Way::Q => {
            run.road = name;
            road(&mut run);
        }
    }
    run.row(way);
}

const THIRD: [u8; 32] = [0x33; 32];
const FOURTH: [u8; 32] = [0x44; 32];

fn frames(writes: (u32, u32)) -> FormatSet {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame);
    let mut rows = Family::ALL.map(|each| current.versions(each));
    rows[Family::Frame.position()] = Versions {
        reads: (frame.reads.0, frame.writes.1 + 1),
        writes,
    };
    FormatSet::new(rows).unwrap()
}

fn ahead() -> FormatSet {
    let next = FormatSet::current().versions(Family::Frame).writes.1 + 1;
    frames((next, next))
}

fn reader() -> FormatSet {
    frames(FormatSet::current().versions(Family::Frame).writes)
}

/// RB-rollback steps 2 and 3: under a wave that still admits, the zone hold first (`held`); the `Rollback` of
/// another release id; on `busy` the abandon of each unreleased action, by RB-wave step 7 where a proof holds and
/// else by RB-emergency-stop step 2 behind the end of the authorization; then the `Rollback`, run as a wave.
fn back(run: &mut Run, held: bool, colors: [Color; 2]) {
    if held {
        run.hold(true);
        run.idle(1);
    }
    let first = run.order(2, OLD, colors, 0, true, false);
    let installed = first == Decision::Accepted;
    if first == Decision::Refused(Reason::Busy) {
        let proved = run.abandon_proved();
        let mut left = run.gate.unreleased().count();
        let line = format!("t{} step 7 abandoned {proved}, {left} left", run.ticks);
        run.said.push(line);
        if left > 0 {
            run.lapse();
            let rest = run.abandon_all();
            left = run.gate.unreleased().count();
            let line = format!(
                "t{} behind the end abandoned {rest}, {left} left",
                run.ticks
            );
            run.said.push(line);
        }
    }
    if held {
        run.idle(usize::from(installed));
        run.hold(false);
    }
    let done = run.wave(2, OLD, colors, true, 900, false, installed);
    let line = format!(
        "t{} the way back read Done twice: {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    if done {
        run.move_strays();
    }
    run.idle(60);
}

fn back_free(run: &mut Run) {
    back(run, false, [A, B]);
}

fn back_held(run: &mut Run) {
    back(run, true, [A, B]);
}

fn back_other(run: &mut Run) {
    back(run, false, [B, A]);
}

fn late_back(run: &mut Run) {
    run.idle(120);
    back(run, false, [A, B]);
}

fn late_back_other(run: &mut Run) {
    run.idle(120);
    back(run, false, [B, A]);
}

fn late_wait(run: &mut Run) {
    run.idle(120 + WAIT);
}

fn back_listed(run: &mut Run) {
    run.also.push((FOREIGN, FormatSet::current()));
    back(run, false, [A, B]);
}

fn resume_twice(run: &mut Run) {
    for _ in 0..2 {
        let decision = run.resume();
        let line = format!(
            "t{} Resume {} then {:?}",
            run.ticks,
            brief(&decision),
            run.last
        );
        run.said.push(line);
        let done = run.wave(1, NEW, [A, B], false, 200, false, true);
        let line = format!(
            "t{} then Done twice: {done}, {:?}, new {}",
            run.ticks,
            run.last,
            run.builds().0
        );
        run.said.push(line);
    }
    run.idle(60);
}

/// The cause's own page takes 30 ticks and mends it; one `Resume` follows where a halt stands.
fn mended(run: &mut Run) {
    run.idle(30);
    if let Some(mend) = run.plan.mend {
        mend(run);
    }
    run.idle(1);
    if run.gate.halt().is_some() {
        let decision = run.resume();
        let line = format!(
            "t{} Resume {} then {:?}",
            run.ticks,
            brief(&decision),
            run.last
        );
        run.said.push(line);
    }
    let done = run.wave(1, NEW, [A, B], false, 600, false, true);
    let line = format!(
        "t{} the wave read Done twice: {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    run.idle(30);
}

fn released(run: &mut Run) {
    let mut waited = 0;
    while run.gate.unreleased().count() > 0 && waited < 12 {
        run.idle(1);
        waited += 1;
    }
    let line = format!(
        "t{} waited {waited} ticks for the actions' release",
        run.ticks
    );
    run.said.push(line);
}

/// RB-wave step 6's replacement batch behind a `digest` halt: a release of another id that lists the build.
fn replaced(run: &mut Run) {
    released(run);
    run.also.push((FOREIGN, FormatSet::current()));
    let batch = run.order(3, NEW, [A, B], 0, false, true);
    let done = run.wave(
        3,
        NEW,
        [A, B],
        false,
        900,
        false,
        batch == Decision::Accepted,
    );
    let line = format!(
        "t{} the batch {}, Done twice: {done}, then {:?}",
        run.ticks,
        brief(&batch),
        run.last
    );
    run.said.push(line);
    run.idle(30);
}

/// Behind an `incompatible` halt: the return to the earlier build, then the batch toward another artifact whose
/// set reads the build.
fn replaced_apart_in(run: &mut Run, colors: [Color; 2]) {
    released(run);
    let back = run.order(2, OLD, colors, 0, true, false);
    run.also.push((FOURTH, reader()));
    let batch = run.order(3, FOURTH, colors, 0, false, true);
    let done = run.wave(
        3,
        FOURTH,
        colors,
        false,
        900,
        false,
        batch == Decision::Accepted,
    );
    let line = format!(
        "t{} the Rollback {}, the batch {}, Done twice: {done}, then {:?}",
        run.ticks,
        brief(&back),
        brief(&batch),
        run.last
    );
    run.said.push(line);
    run.idle(30);
}

fn reopened(run: &mut Run) {
    for _ in 0..3 {
        let decision = run.resume();
        let line = format!(
            "t{} Resume {} then {:?}",
            run.ticks,
            brief(&decision),
            run.last
        );
        run.said.push(line);
        if decision == Decision::Accepted {
            break;
        }
    }
    let done = run.wave(1, NEW, [A, B], false, 900, false, false);
    let line = format!(
        "t{} the wave read Done twice: {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    run.idle(30);
}

fn cleared(run: &mut Run) {
    run.idle(30);
    run.hold(false);
    let done = run.wave(1, NEW, [A, B], false, 600, false, true);
    let line = format!(
        "t{} the wave read Done twice: {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    run.idle(30);
}

fn foreign(run: &mut Run) {
    run.world.hosts.get_mut(&host(20)).unwrap().digest = Some(FOREIGN);
}

fn third(run: &mut Run) {
    run.world.hosts.get_mut(&host(20)).unwrap().digest = Some(THIRD);
}

fn store_alarm(run: &mut Run) {
    run.world.inputs.store_alarm = true;
}

fn store_alarm_clear(run: &mut Run) {
    run.world.inputs.store_alarm = false;
}

fn replacement(run: &mut Run) {
    let state = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
    run.world.states.insert(shard(20), state);
}

fn replacement_clear(run: &mut Run) {
    (run.world.states).insert(shard(20), (ShardState::Protected, None));
}

/// A reconciler that starts anew under the wave: a new gate with a presumed halt over the controller's action log
/// and no record of the gate before it.
fn lost_gate(run: &mut Run) {
    let log = run.gate.logged();
    let bounds = Bounds::new(run.plan.cap, 1, TICK, 900 * S, 300 * S, 30 * S, 0, LIFE).unwrap();
    let mut gate = Gate::new(bounds);
    gate.presume(Order::of(RUN_S, 0));
    let rebuilt = gate.rebuild(log, [], None, run.world.now_us);
    let line = format!("t{} the new gate's rebuild: {rebuilt:?}", run.ticks);
    run.said.push(line);
    run.gate = gate;
}

fn silent(run: &mut Run) {
    run.silence(9);
}

fn silent_clear(run: &mut Run) {
    run.sound_again(9);
}

fn lone(run: &mut Run) {
    run.world.records.get_mut(&shard(9)).unwrap().standby = None;
    (run.world.states).insert(shard(9), (ShardState::NoCandidate, None));
}

fn lone_clear(run: &mut Run) {
    run.world.records.get_mut(&shard(9)).unwrap().standby = Some(host(21));
    (run.world.states).insert(shard(9), (ShardState::Protected, None));
}

fn stale(run: &mut Run) {
    run.world.hosts.get_mut(&host(9)).unwrap().fresh = false;
}

fn stale_clear(run: &mut Run) {
    run.world.hosts.get_mut(&host(9)).unwrap().fresh = true;
}

fn operator(run: &mut Run) {
    run.world.inputs.operator = true;
}

fn store_down(run: &mut Run) {
    run.world.inputs.store = false;
}

fn store_up(run: &mut Run) {
    run.world.inputs.store = true;
}

fn control_down(run: &mut Run) {
    run.world.inputs.control_plane = false;
}

fn control_up(run: &mut Run) {
    run.world.inputs.control_plane = true;
}

fn hosts_held(run: &mut Run) {
    run.world.inputs.hosts = true;
}

fn hosts_free(run: &mut Run) {
    run.world.inputs.hosts = false;
}

type Road = fn(&mut Run);

fn rows(plan: Plan, alarm_stops: bool, roads: &[(&'static str, Road)]) {
    play(plan, Way::W, alarm_stops, ("wait", back_free));
    for road in roads {
        play(plan, Way::Q, alarm_stops, *road);
    }
}

fn named(name: &'static str, plan: Plan) -> Plan {
    Plan { name, ..plan }
}

const BACK: (&str, Road) = ("back", back_free);
const BACK_HELD: (&str, Road) = ("back-held", back_held);
const RESUME: (&str, Road) = ("resume-twice", resume_twice);
const MENDED: (&str, Road) = ("mended", mended);

#[test]
fn person_halts() {
    for cap in [1, 3] {
        let never = plan("h1a-never-serves", cap, Kind::NeverServes);
        rows(never, false, &[BACK]);
        let taken = Plan {
            takeover_us: Some(700 * S),
            ..named("h5a-never-serves-taken-over", never)
        };
        rows(taken, false, &[BACK]);
        let unlisted = Plan {
            inventory: false,
            ..named("h5c-never-serves-taken-over-no-inventory", taken)
        };
        rows(unlisted, false, &[BACK]);
        let beside = plan("h1d-takes-beside", cap, Kind::TakesBeside);
        rows(beside, false, &[BACK]);
        let taken = Plan {
            takeover_us: Some(700 * S),
            ..named("h5b-takes-beside-taken-over", beside)
        };
        rows(taken, false, &[BACK]);
        let ends = plan("h2a-ends-100s", cap, Kind::Ends { life: 100 * S });
        rows(ends, false, &[BACK, RESUME]);
        let ends = plan("h2b-ends-30s", cap, Kind::Ends { life: 30 * S });
        rows(ends, false, &[BACK]);
    }
    let quiet = Plan {
        only: true,
        ..plan("h1b-quiet", 1, Kind::Quiet)
    };
    rows(quiet, false, &[RESUME, BACK]);
    let withdraws = plan("h3-withdraws", 1, Kind::Withdraws);
    rows(withdraws, false, &[BACK, RESUME]);
    let taken = Plan {
        takeover_us: Some(700 * S),
        ..named("h3b-withdraws-taken-over", withdraws)
    };
    rows(taken, false, &[BACK]);
    rows(
        plan("h4a-damaged", 1, Kind::Damaged),
        false,
        &[BACK, RESUME],
    );
    rows(plan("h4b-cold", 1, Kind::Cold), false, &[BACK]);
    rows(plan("h6-refused", 1, Kind::Refused), false, &[BACK, RESUME]);
    rows(plan("h7-stays", 1, Kind::Stays), false, &[BACK, RESUME]);
    let sound = plan("sound", 1, Kind::Sound);
    rows(sound, false, &[]);
    let digest = Plan {
        spoil: Some((20, foreign)),
        ..named("h8-digest", sound)
    };
    let listed: (&str, Road) = ("back-listed", back_listed);
    rows(digest, false, &[("batch", replaced), listed, BACK, RESUME]);
    let apart = Plan {
        spoil: Some((20, third)),
        third: true,
        ..named("h9-incompatible", sound)
    };
    rows(apart, false, &[("back-then-batch", replaced_apart), RESUME]);
    let alarm = Plan {
        spoil: Some((20, store_alarm)),
        mend: Some(store_alarm_clear),
        ..named("h10-store-regression", sound)
    };
    rows(alarm, false, &[MENDED, RESUME, BACK]);
    let held = Plan {
        spoil: Some((20, replacement)),
        mend: Some(replacement_clear),
        ..named("h11-replacement-held", sound)
    };
    rows(held, false, &[MENDED, RESUME, BACK]);
    let lost = Plan {
        spoil: Some((20, lost_gate)),
        ..named("h12-halted", sound)
    };
    rows(lost, false, &[("resume-start", reopened), BACK]);
}

#[test]
fn person_holds() {
    let sound = plan("sound", 1, Kind::Sound);
    let cases: [(&str, usize, Road, Option<Road>); 7] = [
        ("s2-host-unhealthy", 3, silent, Some(silent_clear)),
        ("s5-no-standby", 3, lone, Some(lone_clear)),
        ("s6-stale", 3, stale, Some(stale_clear)),
        ("s3-operator-hold", 20, operator, None),
        ("s8a-store", 20, store_down, Some(store_up)),
        ("s8b-control-plane", 20, control_down, Some(control_up)),
        ("s8c-hosts", 20, hosts_held, Some(hosts_free)),
    ];
    for (name, at, spoil, mend) in cases {
        let plan = Plan {
            spoil: Some((at, spoil)),
            mend,
            ..named(name, sound)
        };
        match mend {
            Some(_) => rows(plan, true, &[MENDED, BACK_HELD]),
            None => rows(plan, true, &[("cleared", cleared), BACK_HELD]),
        }
    }
    let short = Plan {
        life: 150 * S,
        ..named("s7-authorization", sound)
    };
    rows(short, true, &[BACK_HELD]);
    rows(
        plan("s11-names-none", 1, Kind::NamesNone),
        true,
        &[BACK_HELD],
    );
    for cap in [1, 3] {
        let beside = plan("s1-takes-beside", cap, Kind::TakesBeside);
        rows(beside, true, &[BACK_HELD]);
    }
}

#[test]
fn person_late() {
    let other: (&str, Road) = ("back-other-color-first", back_other);
    for cap in [1, 3] {
        let beside = Plan {
            first: 13,
            ..plan("l1-takes-beside-from-the-13th", cap, Kind::TakesBeside)
        };
        rows(beside, false, &[BACK, other]);
    }
    let late: (&str, Road) = ("late-back", late_back);
    let late_other: (&str, Road) = ("late-back-other-color-first", late_back_other);
    let all = Plan {
        first: usize::MAX,
        late: Some(100),
        ..plan("l2-takes-beside-behind-done", 1, Kind::TakesBeside)
    };
    rows(all, false, &[("late-wait", late_wait), late, late_other]);
    let taken = Plan {
        takeover_us: Some(700 * S),
        ..named("l2b-takes-beside-behind-done-taken-over", all)
    };
    rows(taken, false, &[("late-wait", late_wait), late]);
    let ends = Plan {
        late: Some(100),
        ..plan("l3-ends-behind-done", 1, Kind::Ends { life: 100 * S })
    };
    rows(ends, false, &[("late-wait", late_wait), late]);
}

fn replaced_apart(run: &mut Run) {
    replaced_apart_in(run, [A, B]);
}

fn replaced_apart_other(run: &mut Run) {
    replaced_apart_in(run, [B, A]);
}

fn back_then_other(run: &mut Run) {
    back(run, false, [A, B]);
    let done = run.wave(3, OLD, [B, A], true, 900, false, false);
    let line = format!(
        "t{} a second way back, the other color first, read Done twice: {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    run.idle(60);
}

#[test]
fn person_orders() {
    let then: (&str, Road) = ("back-then-other-color-first", back_then_other);
    for cap in [1, 3] {
        let beside = Plan {
            first: 13,
            ..plan("l1-takes-beside-from-the-13th", cap, Kind::TakesBeside)
        };
        rows(beside, false, &[then]);
    }
    let apart = Plan {
        spoil: Some((20, third)),
        third: true,
        ..plan("h9-incompatible", 1, Kind::Sound)
    };
    let other: (&str, Road) = ("back-then-batch-other-color-first", replaced_apart_other);
    rows(apart, false, &[other]);
}

#[test]
fn person_more() {
    for life in [10, 12, 20] {
        let name = match life {
            10 => "h2c-ends-10s",
            12 => "h2d-ends-12s",
            _ => "h2e-ends-20s",
        };
        rows(plan(name, 1, Kind::Ends { life: life * S }), false, &[BACK]);
    }
    let other: (&str, Road) = ("back-other-color-first", back_other);
    for cap in [1, 3] {
        let lagging = Plan {
            first: usize::MAX,
            lag_us: Some(400 * S),
            ..plan(
                "l4-takes-beside-400s-behind-its-restart",
                cap,
                Kind::TakesBeside,
            )
        };
        rows(lagging, false, &[BACK, other]);
        let taken = Plan {
            takeover_us: Some(700 * S),
            ..named("l4b-takes-beside-400s-behind-taken-over", lagging)
        };
        rows(taken, false, &[BACK]);
    }
}

/// The zone of `person_late`'s first row at a host cap of 1, halted `progress-unverified` with thirteen hosts on
/// the build and the first color's first shard out, and then the way back with the colors in `colors` order: the
/// hosts left on the build, the shards out and the gate's pair at the end.
fn order_case(colors: [Color; 2]) -> (usize, usize, (State, Option<Reason>)) {
    let beside = Plan {
        first: 13,
        ..plan("order", 1, Kind::TakesBeside)
    };
    let mut run = Run::new(beside);
    let done = run.wave(1, NEW, [A, B], false, 600, false, false);
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    assert!(!done);
    assert_eq!(run.last, halted);
    assert_eq!((run.builds().0, run.out_since.len()), (13, 1));
    assert!(!run.serves(shard(1)));
    run.stopped();
    back(&mut run, false, colors);
    (run.builds().0, run.out_since.len(), run.last)
}

#[test]
fn a_rollback_that_names_the_second_color_first_returns_a_zone_whose_second_color_took_out_an_owner_of_the_first()
 {
    assert_eq!(order_case([B, A]), (0, 0, (State::Done, None)));
}

#[test]
fn a_rollback_in_the_forward_color_order_returns_a_zone_whose_second_color_took_out_an_owner_of_the_first()
 {
    assert_eq!(order_case([A, B]), (0, 0, (State::Done, None)));
}

fn back_other_then(run: &mut Run) {
    back(run, false, [B, A]);
    let done = run.wave(3, OLD, [A, B], true, 900, false, false);
    let line = format!(
        "t{} a second way back, the first color first, read Done twice: {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    run.idle(60);
}

fn mixed(number: u64) -> bool {
    (5..=14).contains(&number)
}

#[test]
fn person_mixed() {
    let other: (&str, Road) = ("back-other-color-first", back_other);
    let then: (&str, Road) = ("back-then-other-color-first", back_then_other);
    let other_then: (&str, Road) = ("back-other-color-first-then-first", back_other_then);
    for cap in [1, 3] {
        let some = Plan {
            first: usize::MAX,
            late: Some(45),
            strikers: Some(mixed),
            ..plan(
                "m1-hosts-5-to-14-take-beside-from-tick-45",
                cap,
                Kind::TakesBeside,
            )
        };
        rows(some, false, &[BACK, other, then, other_then]);
        let taken = Plan {
            first: 13,
            takeover_us: Some(700 * S),
            ..plan(
                "l1b-takes-beside-from-the-13th-taken-over",
                cap,
                Kind::TakesBeside,
            )
        };
        rows(taken, false, &[BACK, other]);
    }
}

/// The return with each host's agent on the earlier build ahead of the wave (`Agents::Ahead`) or ahead of its own
/// host's turn (`Agents::JustAhead`), while the host's owner still runs the build. Then either the halts' `Resume`s
/// alone, or first RB-rollback's way out: each such agent back on the build that its owner runs.
fn back_agents(run: &mut Run, colors: [Color; 2], mode: Agents, way_out: bool) {
    run.agents = mode;
    run.files_back = true;
    if mode == Agents::Ahead {
        let moved = run.agents_ahead();
        run.said
            .push(format!("t{} {moved} agents moved ahead", run.ticks));
    }
    back(run, false, colors);
    let line = format!(
        "t{} behind the return: {:?}, {} owners on the build, {} shards out",
        run.ticks,
        run.last,
        run.built_new(),
        run.out_since.len()
    );
    run.said.push(line);
    if way_out {
        let moved = match mode {
            Agents::Never => run.agents_follow(),
            _ => run.agents_return(),
        };
        run.agents = Agents::WithRestart;
        let line = format!("t{} the way out moved {moved} agents", run.ticks);
        run.said.push(line);
    }
    let mut resumes = 0;
    loop {
        if run.gate.halt().is_some() {
            if resumes == 60 {
                break;
            }
            resumes += 1;
            run.resume();
        }
        let done = run.wave(2, OLD, colors, true, 300, false, true);
        if done || run.gate.halt().is_none() {
            let line = format!(
                "t{} Done twice: {done}, {resumes} Resumes, then {:?}",
                run.ticks, run.last
            );
            run.said.push(line);
            break;
        }
    }
    run.idle(60);
}

fn agents_ahead(run: &mut Run) {
    back_agents(run, [A, B], Agents::Ahead, false);
}

fn agents_ahead_out(run: &mut Run) {
    back_agents(run, [A, B], Agents::Ahead, true);
}

fn agents_just(run: &mut Run) {
    back_agents(run, [A, B], Agents::JustAhead, false);
}

fn agents_just_out(run: &mut Run) {
    back_agents(run, [A, B], Agents::JustAhead, true);
}

fn agents_never(run: &mut Run) {
    back_agents(run, [A, B], Agents::Never, false);
}

fn agents_never_out(run: &mut Run) {
    back_agents(run, [A, B], Agents::Never, true);
}

fn agents_ahead_other(run: &mut Run) {
    back_agents(run, [B, A], Agents::Ahead, false);
}

fn agents_ahead_other_out(run: &mut Run) {
    back_agents(run, [B, A], Agents::Ahead, true);
}

fn agents_just_other(run: &mut Run) {
    back_agents(run, [B, A], Agents::JustAhead, false);
}

fn agents_just_other_out(run: &mut Run) {
    back_agents(run, [B, A], Agents::JustAhead, true);
}

#[test]
fn person_agents() {
    let forward: [(&str, Road); 6] = [
        ("agents-never", agents_never),
        ("agents-never-then-behind-their-owners", agents_never_out),
        ("agents-ahead", agents_ahead),
        ("agents-ahead-then-back-on-the-build", agents_ahead_out),
        ("agents-just-ahead", agents_just),
        ("agents-just-ahead-then-back-on-the-build", agents_just_out),
    ];
    let other: [(&str, Road); 4] = [
        ("other-color-first-agents-ahead", agents_ahead_other),
        (
            "other-color-first-agents-ahead-then-back-on-the-build",
            agents_ahead_other_out,
        ),
        ("other-color-first-agents-just-ahead", agents_just_other),
        (
            "other-color-first-agents-just-ahead-then-back-on-the-build",
            agents_just_other_out,
        ),
    ];
    rows(
        plan("h1d-takes-beside", 1, Kind::TakesBeside),
        false,
        &forward,
    );
    let late = Plan {
        first: 13,
        ..plan("l1-takes-beside-from-the-13th", 1, Kind::TakesBeside)
    };
    rows(late, false, &forward);
    rows(late, false, &other);
    rows(
        plan("h2a-ends-100s", 1, Kind::Ends { life: 100 * S }),
        false,
        &forward,
    );
    rows(plan("sound", 1, Kind::Sound), false, &forward);
}

fn rules_rows() {
    let other: (&str, Road) = ("back-other-color-first", back_other);
    let then: (&str, Road) = ("back-then-other-color-first", back_then_other);
    let other_then: (&str, Road) = ("back-other-color-first-then-first", back_other_then);
    for cap in [1, 3] {
        rows(
            plan("h1d-takes-beside", cap, Kind::TakesBeside),
            false,
            &[BACK, other],
        );
        let late = Plan {
            first: 13,
            ..plan("l1-takes-beside-from-the-13th", cap, Kind::TakesBeside)
        };
        rows(late, false, &[BACK, other, then]);
        let some = Plan {
            first: usize::MAX,
            late: Some(45),
            strikers: Some(mixed),
            ..plan(
                "m1-hosts-5-to-14-take-beside-from-tick-45",
                cap,
                Kind::TakesBeside,
            )
        };
        rows(some, false, &[BACK, other, then, other_then]);
        rows(plan("sound", cap, Kind::Sound), false, &[BACK]);
    }
}

#[test]
fn person_rules() {
    rules_rows();
}

fn rides_on(run: &mut Run, id: u64, colors: [Color; 2]) {
    let (mut resumes, mut done) = (0, false);
    while !done && run.gate.halt().is_some() && resumes < 20 {
        resumes += 1;
        run.resume();
        done = run.wave(id, OLD, colors, true, 900, false, true);
    }
    let line = format!(
        "t{} behind {resumes} Resumes of release {id}: Done twice {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
}

fn back_resumed(run: &mut Run) {
    back(run, false, [A, B]);
    rides_on(run, 2, [A, B]);
    run.idle(60);
}

fn back_other_resumed(run: &mut Run) {
    back(run, false, [B, A]);
    rides_on(run, 2, [B, A]);
    run.idle(60);
}

fn back_then_other_resumed(run: &mut Run) {
    back(run, false, [A, B]);
    rides_on(run, 2, [A, B]);
    let done = run.wave(3, OLD, [B, A], true, 900, false, false);
    let line = format!(
        "t{} a second way back, the other color first: Done twice {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    rides_on(run, 3, [B, A]);
    run.idle(60);
}

fn back_other_then_resumed(run: &mut Run) {
    back(run, false, [B, A]);
    rides_on(run, 2, [B, A]);
    let done = run.wave(3, OLD, [A, B], true, 900, false, false);
    let line = format!(
        "t{} a second way back, the first color first: Done twice {done}, then {:?}",
        run.ticks, run.last
    );
    run.said.push(line);
    rides_on(run, 3, [A, B]);
    run.idle(60);
}

#[test]
fn person_m1_resumed() {
    let roads: [(&str, Road); 4] = [
        ("back-resumed", back_resumed),
        ("back-other-color-first-resumed", back_other_resumed),
        (
            "back-then-other-color-first-resumed",
            back_then_other_resumed,
        ),
        (
            "back-other-color-first-then-first-resumed",
            back_other_then_resumed,
        ),
    ];
    for cap in [1, 3] {
        let some = Plan {
            first: usize::MAX,
            late: Some(45),
            strikers: Some(mixed),
            ..plan(
                "m1-hosts-5-to-14-take-beside-from-tick-45",
                cap,
                Kind::TakesBeside,
            )
        };
        rows(some, false, &roads);
    }
}
