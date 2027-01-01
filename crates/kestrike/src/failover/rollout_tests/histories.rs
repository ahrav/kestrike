//! Each generated history models one handoff of shard 1 from host 1 to host 3. The generator records the cause of
//! each owner change, and the judge reads each tick's outcome and the gate's halt against that record.

use std::collections::BTreeSet;

use super::gate::tick;
use super::rules::handoff;
use super::*;
use crate::failover::report::Restart;
use crate::failover::sim::on_threads;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    SourceWrites,
    SourceExits,
    TargetBumps,
    SourceRefuses,
    SourceStays,
    TargetTakes,
    TargetServes,
    SourceTakesBack,
    OwnerRestarts,
    OtherShardTaken,
    Hide,
    Show,
    Tick,
    Alarm,
    Resume,
    Abandon,
    AbandonAndResume,
    Rollback,
    ReopenKeeping,
    ReopenDropping,
    ReopenRefusedOnce,
}

use Step::*;

#[rustfmt::skip]
const STEPS: [Step; 21] = [
    SourceWrites, SourceExits, TargetBumps, SourceRefuses, SourceStays, TargetTakes, TargetServes,
    SourceTakesBack, OwnerRestarts, OtherShardTaken, Hide, Show, Tick, Alarm, Resume, Abandon,
    AbandonAndResume, Rollback, ReopenKeeping, ReopenDropping, ReopenRefusedOnce,
];

#[rustfmt::skip]
const ROOTS: [&[Step]; 8] = [
    &[Alarm, Hide, Tick, SourceWrites, Show, Tick, Hide, Resume, ReopenKeeping],
    &[Alarm, Hide, Tick, SourceWrites, Show, Tick],
    &[Alarm, Hide, Tick, ReopenDropping, TargetTakes, TargetServes],
    &[TargetTakes, Tick, OtherShardTaken, Tick, TargetServes, SourceRefuses],
    &[SourceRefuses, Tick, ReopenKeeping, TargetTakes],
    &[Alarm, SourceWrites, Tick, ReopenDropping],
    &[Alarm, Hide, Abandon, TargetTakes, Show, Tick, Hide],
    &[Alarm, Hide, Abandon, TargetTakes, Show, Tick, Hide, Resume, Resume],
];

const SOURCE: u64 = 1;
const TARGET: u64 = 3;

#[derive(Clone, Default)]
struct Judge {
    made_by_handoff_since_listed: Vec<bool>,
    last_listed_past_admission: bool,
    takeover_covered_by_handoff: bool,
    takeover_owed: bool,
    takeover_news: bool,
    report_against_handoff: bool,
    ended_handoff_credit: bool,
    target_listed_at_drop: bool,
    owner_before_unlatched_change: Option<Host>,
    done_read: bool,
    wave_held: bool,
    row_ended_by_rebuild: bool,
    ahead_of_first_rebuild: bool,
}

#[derive(Clone)]
struct Run {
    world: World,
    gate: Gate,
    row: Action,
    admitted_entry: VolumeEntry,
    trail: Vec<Step>,
    ran: u32,
    reopens: u8,
    restarted: BTreeSet<(u64, Host, Shard)>,
    last_listed_owner: [Host; 2],
    judge: Judge,
}

fn wave(id: u64, color: Color, rollback: bool) -> Command {
    let colors = vec![B, A];
    let release = Release {
        colors,
        ..release(id, NEW)
    };
    match start(color, release) {
        Command::Start {
            release,
            authorization,
            order,
        } if rollback => Command::Rollback {
            release,
            authorization: authorization.returning(),
            order,
        },
        command => command,
    }
}

impl Run {
    fn sent() -> Self {
        let mut world = World::new();
        world.records.remove(&shard(3));
        world.records.remove(&shard(4));
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let admitted = tick(&mut gate, &mut world, vec![command]).admitted;
        assert_eq!(
            admitted.len(),
            1,
            "tick 1 admits the handoff of shard 1, and the phase sends it"
        );
        Self {
            admitted_entry: world.entries[&shard(1)],
            world,
            gate,
            row: admitted[0],
            trail: Vec::new(),
            ran: 0,
            reopens: 0,
            restarted: BTreeSet::new(),
            last_listed_owner: [host(SOURCE), host(2)],
            judge: Judge::default(),
        }
    }

    fn ran(&self, step: Step) -> bool {
        self.ran & (1 << step as u32) != 0
    }

    fn record(&self) -> ShardRecord {
        self.world.records[&shard(1)]
    }

    fn holds(&self) -> bool {
        (self.gate.unreleased()).any(|action| action.id == self.row.id)
    }

    fn in_view(&mut self, engaged: bool) {
        self.judge.takeover_owed |= engaged;
        self.judge.takeover_news = true;
    }

    fn enabled(&self, step: Step) -> bool {
        let record = self.record();
        let (source, target) = (host(SOURCE), host(TARGET));
        let admitted = record.owner == source && record.attempts == self.row.shard.2;
        let made = self.ran(SourceWrites);
        let declined = self.ran(SourceRefuses) || self.ran(SourceStays);
        let hidden = !self.world.omitted.is_empty();
        match step {
            SourceWrites => admitted && !declined,
            SourceExits => made && !self.ran(step),
            TargetBumps => {
                made && record.owner == target && record.attempts == self.row.shard.2 + 1
            }
            SourceRefuses | SourceStays => !made && !declined,
            TargetTakes => record.owner == source && !made && !self.ran(step),
            TargetServes => self.ran(TargetTakes) && record.owner == target && !self.ran(step),
            SourceTakesBack => record.owner == target && !self.ran(step),
            OwnerRestarts | OtherShardTaken | Alarm | Rollback => !self.ran(step),
            Hide => !hidden,
            Show => hidden,
            Tick | Resume => true,
            Abandon | AbandonAndResume => self.holds(),
            ReopenDropping => self.holds() && self.reopens < 2,
            ReopenKeeping | ReopenRefusedOnce => self.reopens < 2,
        }
    }

    fn host_step(&mut self, step: Step) {
        let (source, target) = (host(SOURCE), host(TARGET));
        let id = self.row.id;
        let admitted = self.record().owner == source && self.record().attempts == self.row.shard.2;
        let record = self.world.records.get_mut(&shard(1)).unwrap();
        match step {
            SourceWrites | TargetTakes => {
                let written = step == SourceWrites;
                record.owner = target;
                record.attempts += 1;
                record.standby = written.then_some(source);
                self.world.entries.insert(shard(1), self.admitted_entry);
                self.judge.made_by_handoff_since_listed.push(written);
            }
            SourceExits => {
                let left = departed(self.admitted_entry, id);
                self.world.departed.push((source, left));
            }
            TargetBumps => {
                record.attempts += 1;
                let session = session_of(record.generation.get() as u32, record.attempts * 2);
                record.checkpoint = Some(NamedCheckpoint {
                    session,
                    ..NamedCheckpoint::default()
                });
                let mut entry = serving_entry(record);
                entry.recovery.kind = Some(RecoveryKind::Lineage);
                self.world.entries.insert(shard(1), entry);
                self.world.renew(target);
            }
            SourceRefuses | SourceStays => {
                let status = match step {
                    SourceRefuses => ExitStatus::Restarting(Restart::TransferRefused),
                    _ => resumed(),
                };
                let entry = VolumeEntry {
                    exit: exit(id, status),
                    ..self.admitted_entry
                };
                match admitted {
                    true => drop(self.world.entries.insert(shard(1), entry)),
                    false => self.world.departed.push((source, entry)),
                }
            }
            TargetServes => {
                let mut entry = serving_entry(record);
                entry.recovery.kind = Some(RecoveryKind::Takeover);
                self.world.entries.insert(shard(1), entry);
            }
            SourceTakesBack | OwnerRestarts => {
                if step == SourceTakesBack {
                    record.owner = source;
                    record.standby = None;
                    self.judge.made_by_handoff_since_listed.push(false);
                }
                record.attempts += 1;
                let entry = serving_entry(record);
                self.world.entries.insert(shard(1), entry);
            }
            OtherShardTaken => {
                let other = self.world.records.get_mut(&shard(2)).unwrap();
                other.owner = host(4);
                other.attempts += 1;
                other.standby = None;
                let entry = serving_entry(other);
                self.world.entries.insert(shard(2), entry);
            }
            Hide => self.world.omitted.push(shard(1)),
            Show => self.world.omitted.clear(),
            _ => unreachable!("{step:?} is a step of the gate"),
        }
    }

    fn step(&mut self, step: Step) -> Result<(), String> {
        self.trail.push(step);
        let abandon = Command::Abandon { id: self.row.id };
        let result = match step {
            Tick => self.ticked(Vec::new()).map(drop),
            Alarm => {
                self.world.inputs.store_alarm = true;
                let alarmed = self.ticked(Vec::new()).map(drop);
                self.world.inputs.store_alarm = false;
                alarmed
            }
            Resume => self.ticked(vec![resumption()]).map(drop),
            Abandon => self.ticked(vec![abandon]).map(drop),
            AbandonAndResume => self.ticked(vec![abandon, resumption()]).map(drop),
            Rollback => self.ticked(vec![wave(9, B, true)]).map(drop),
            ReopenKeeping => self.reopen(true, false),
            ReopenDropping => self.reopen(false, false),
            ReopenRefusedOnce => self.reopen(true, true),
            _ => {
                self.host_step(step);
                Ok(())
            }
        };
        self.ran |= 1 << step as u32;
        result
    }

    fn ticked(&mut self, commands: Vec<Command>) -> Result<TickOutcome, String> {
        self.world.later(20);
        let before = self.gate.halt();
        let held = self.holds();
        let ended = std::mem::take(&mut self.judge.row_ended_by_rebuild);
        let flying = self.gate.unreleased().next().is_some();
        let stated = before == Some(Reason::Takeover);
        let engaged = !stated && (flying || self.judge.wave_held || ended);
        let resumed = commands
            .iter()
            .any(|command| matches!(command, Command::Resume { .. }));
        let abandons = |command: &Command| matches!(command, Command::Abandon { .. });
        let abandoned = commands.iter().any(abandons);
        let outcome = tick(&mut self.gate, &mut self.world, commands.clone());
        for action in &outcome.admitted {
            if let ActionKind::Restart { release, .. } = action.kind {
                let restart = (release, action.host, action.shard.0);
                self.restarted.insert(restart);
                self.world.complete(action);
            } else if action.retry > 0 {
                self.row = *action;
                self.judge.report_against_handoff = false;
            }
        }
        self.judge.ended_handoff_credit |= abandoned && held && !self.holds();
        let installs = |(command, decision): (&Command, &Decision)| {
            let wave = matches!(command, Command::Rollback { .. } | Command::Start { .. });
            wave && *decision == Decision::Accepted
        };
        let installed = commands.iter().zip(&outcome.decisions).any(installs);
        self.judge.wave_held |= installed;
        self.judged(before, [held, engaged, resumed, installed], &outcome)?;
        Ok(outcome)
    }

    fn judged(
        &mut self,
        before: Option<Reason>,
        [held, engaged, resumed, installed]: [bool; 4],
        outcome: &TickOutcome,
    ) -> Result<(), String> {
        let after = self.gate.halt();
        let (source, target, id) = (host(SOURCE), host(TARGET), self.row.id);
        let record = self.record();
        let read = !self.judge.ahead_of_first_rebuild;
        let listed = read && self.world.omitted.is_empty();
        let other = self.world.records[&shard(2)].owner;
        if read && other != self.last_listed_owner[1] {
            self.last_listed_owner[1] = other;
            self.in_view(engaged);
        }
        let declined = (self.world.report(source).entries.iter()).any(|entry| {
            entry.exit.is_some_and(|exit| {
                let against = matches!(
                    exit.status,
                    ExitStatus::Restarting(Restart::TransferRefused) | ExitStatus::Resumed(_)
                );
                exit.operation == id && against
            })
        });
        let taken = self.world.entries[&shard(1)].recovery.kind == Some(RecoveryKind::Takeover);
        let serving = listed && record.owner == target && taken;
        let first = held && declined && !self.judge.report_against_handoff;
        self.judge.takeover_news |= first && self.last_listed_owner[0] == target;
        self.judge.report_against_handoff |= held && (declined || serving);
        let before_change = self.last_listed_owner[0];
        if listed {
            let changes = std::mem::take(&mut self.judge.made_by_handoff_since_listed);
            let moved = record.owner != source || record.attempts != self.row.shard.2;
            let from_admission =
                !std::mem::replace(&mut self.judge.last_listed_past_admission, moved);
            if record.owner != before_change {
                self.last_listed_owner[0] = record.owner;
                let made = changes.iter().all(|&made| made);
                let covered = !made
                    && held
                    && from_admission
                    && record.owner == target
                    && changes == [false]
                    && !self.judge.report_against_handoff;
                let returned = self.judge.owner_before_unlatched_change == Some(record.owner);
                if before.is_some() && !(held && made) && !covered {
                    (self.judge.owner_before_unlatched_change).get_or_insert(before_change);
                }
                self.judge.takeover_covered_by_handoff = covered;
                if !covered && !made && !returned {
                    self.in_view(engaged);
                }
            }
        }
        if self.judge.takeover_covered_by_handoff && self.judge.report_against_handoff {
            self.judge.takeover_covered_by_handoff = false;
            self.in_view(engaged);
        }
        if installed {
            self.judge.takeover_owed = false;
        }
        let standing = Some(Reason::Takeover);
        self.judge.takeover_news |= held && serving;
        if after == standing && (before != standing || resumed || installed) {
            let compared = listed && self.judge.owner_before_unlatched_change.is_some();
            let news = std::mem::take(&mut self.judge.takeover_news) || compared;
            let owned = self.ran(SourceWrites) || self.judge.target_listed_at_drop;
            if !news && !(owned && std::mem::take(&mut self.judge.ended_handoff_credit)) {
                return Err(
                    "a Takeover halt latches with no takeover in view since the last".into(),
                );
            }
        }
        if listed && (before.is_none() || resumed || installed) {
            self.judge.owner_before_unlatched_change = None;
        }
        if after == standing {
            self.judge.takeover_owed = false;
        }
        if self.judge.takeover_owed && self.gate.rebuilt() && after.is_none() {
            return Err("a takeover in view halts nothing".into());
        }
        if let Some(reason) = after.filter(|reason| resumed && *reason != Reason::Takeover) {
            return Err(format!("{reason:?} stands behind a Resume"));
        }
        if outcome.state == State::Done && !std::mem::replace(&mut self.judge.done_read, true) {
            for (at, owner) in [1, 2].into_iter().zip(self.last_listed_owner) {
                let of_color = owner == target || owner == host(4);
                let restarted = |&(_, by, of): &(u64, Host, Shard)| (by, of) == (owner, shard(at));
                if of_color && !self.restarted.iter().any(restarted) {
                    return Err(format!(
                        "color B reads Done with shard {at} never restarted"
                    ));
                }
            }
        }
        Ok(())
    }

    fn reopen(&mut self, keep: bool, refused_once: bool) -> Result<(), String> {
        self.reopens += 1;
        let id = self.row.id;
        let log: Vec<Action> = (self.gate.logged().into_iter())
            .filter(|action| keep || action.id != id)
            .collect();
        let handed = self.gate.handover();
        let halted = self.gate.halt().is_some();
        if self.holds() && !keep && halted {
            let covered = std::mem::take(&mut self.judge.takeover_covered_by_handoff);
            self.judge.takeover_news |= covered;
            self.judge.ended_handoff_credit = true;
            self.judge.target_listed_at_drop = self.last_listed_owner[0] == host(TARGET);
            self.judge.row_ended_by_rebuild = true;
        }
        self.gate = Gate::succeeding(bounds(), &self.gate);
        let now_us = self.world.now_us;
        if refused_once {
            let unread = Action {
                seen: None,
                ..self.row
            };
            let refused = (self.gate).rebuild([unread], [], handed.clone(), now_us);
            if refused.is_ok() {
                return Err("a rebuild takes a row with no admission report".into());
            }
            self.judge.ahead_of_first_rebuild = !halted;
            self.ticked(Vec::new())?;
            self.judge.ahead_of_first_rebuild = false;
        }
        let rebuilt = self.gate.rebuild(log, [], handed, now_us);
        rebuilt.map_err(|error| format!("the rebuild refuses the controller's record: {error:?}"))
    }

    fn close(mut self) -> Result<(), String> {
        for step in [Show, SourceExits, TargetBumps, TargetServes] {
            if self.enabled(step) {
                self.host_step(step);
                self.ran |= 1 << step as u32;
            }
        }
        let record = self.record();
        let lineage = self.world.entries[&shard(1)].recovery.kind == Some(RecoveryKind::Lineage);
        let bumped = lineage && record.attempts == self.row.shard.2 + 2;
        let complete = self.holds() && bumped && record.standby == Some(host(SOURCE));
        self.ticked(Vec::new())?;
        if complete && self.holds() {
            return Err("a handoff whose three reports show stays unreleased".into());
        }
        let unreleased: Vec<Command> = (self.gate.unreleased())
            .map(|action| Command::Abandon { id: action.id })
            .collect();
        if !unreleased.is_empty() {
            self.ticked(unreleased)?;
        }
        let abandoned: Vec<Action> = self.gate.abandoned().copied().collect();
        for action in &abandoned {
            let cancel = crate::failover::rollout::cancel_identity(action.id);
            resumed_in_place(&mut self.world, action, cancel);
        }
        if !abandoned.is_empty() {
            self.ticked(Vec::new())?;
        }
        for _ in 0..2 {
            if self.gate.halt().is_some() {
                self.ticked(vec![resumption()])?;
            }
        }
        if let Some(reason) = self.gate.halt() {
            return Err(format!("{reason:?} stands behind two resumes"));
        }
        self.world.departed.clear();
        for (at, pair) in [(1, [SOURCE, TARGET]), (2, [2, 4])] {
            let record = self.world.records.get_mut(&shard(at)).unwrap();
            record.standby = pair.map(host).into_iter().find(|by| *by != record.owner);
            let entry = serving_entry(record);
            self.world.entries.insert(shard(at), entry);
        }
        for color in [B, A] {
            let mut commands = vec![wave(10, color, false)];
            let mut last = (State::Idle, None);
            for _ in 0..40 {
                let outcome = self.ticked(std::mem::take(&mut commands))?;
                last = (outcome.state, outcome.reason);
                if outcome.state == State::Done {
                    break;
                }
            }
            if last.0 != State::Done {
                return Err(format!("the wave of {color:?} ends at {last:?}"));
            }
        }
        for record in self.world.records.values() {
            if !self.restarted.contains(&(10, record.owner, record.shard)) {
                return Err(format!("the wave restarts no owner of {:?}", record.shard));
            }
        }
        Ok(())
    }
}

fn walk(run: &Run, depth: usize, found: &mut Vec<String>) -> usize {
    let mut count = 0;
    for step in STEPS {
        if !run.enabled(step) {
            continue;
        }
        let mut next = run.clone();
        count += 1;
        let judged = next.step(step).and_then(|()| next.clone().close());
        match judged {
            Err(error) => found.push(format!("{error}, behind {:?}", next.trail)),
            Ok(()) if depth > 1 => count += walk(&next, depth - 1, found),
            Ok(()) => {}
        }
    }
    count
}

fn drawn(seed: u64, length: usize) -> Result<(), String> {
    let mut run = Run::sent();
    let mut state = seed;
    for _ in 0..length {
        let open: Vec<Step> = (STEPS.into_iter())
            .filter(|step| run.enabled(*step))
            .collect();
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        let step = open[(state >> 33) as usize % open.len()];
        (run.step(step)).map_err(|error| format!("{error}, behind {:?}", run.trail))?;
    }
    let trail = run.trail.clone();
    run.close()
        .map_err(|error| format!("{error}, behind {trail:?}"))
}

#[test]
fn every_generated_history_of_one_handoff_meets_the_judge_s_four_questions() {
    let walks = on_threads(1 + ROOTS.len(), |at| {
        let (mut run, mut found) = (Run::sent(), Vec::new());
        let (root, depth) = match at {
            0 => (&[][..], 4),
            _ => (ROOTS[at - 1], 3),
        };
        for &step in root {
            assert!(run.enabled(step), "{step:?} of {root:?}");
            (run.step(step)).unwrap_or_else(|error| panic!("{error}, behind {:?}", run.trail));
        }
        (walk(&run, depth, &mut found), found)
    });
    let (counts, found): (Vec<usize>, Vec<_>) = walks.into_iter().unzip();
    let (count, mut found) = (counts.iter().sum::<usize>(), found.concat());
    let ends = on_threads(20_000, |seed| drawn(seed as u64, 12).err());
    found.extend(ends.into_iter().flatten());
    found.sort_by_key(|line| line.len());
    assert!(
        found.is_empty(),
        "{count} short histories, {:#?}",
        &found[..found.len().min(20)]
    );
    assert!(count > 50_000, "{count} short histories");
}
