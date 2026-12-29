//! A seeded history of a planned transfer that crashes inside its drain with one harmed journal block. The outgoing
//! tenure fills and invalidates, takes one transfer request, and removes one object behind its stop of fills. The
//! store, the medium and the reservation table are copied at each [`Point`] of the drain, as a crash there leaves
//! them. A cell of [`CELLS`] harms one block of such a copy, or none, and restarts the host that the copied record
//! names. The expected objects come from the tenure's ledger of acknowledged mutations, which places each mutation
//! at the journal block that the tenure's log gave its record.
//!
//! - HANDED-OVER: behind the certify's commit the restart serves exactly the objects of the stop of mutations, which
//!   are the objects at the withdrawal, or its load refuses and reports the harm.
//! - LAST-EXECUTED: ahead of that commit it serves exactly the ledger's state at the last journal block that the
//!   device executed ahead of the copy and that lies ahead of a corrupt last block, or its load refuses and reports
//!   the harm. The rows `suffix-damage`, `suffix-tail` and `block-unread` of the corruption table in
//!   `storage/recovery/mod.rs` say which.
//! - ONE-RESTART: the other host's restart over the same store, medium and table ends deposed with no reservation
//!   command and no medium command.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::super::capture::{Pass, Unit};
use super::super::capture_tests::{GetRun, policy_every};
use super::super::read_fault_tests::{
    Bad, Mutations, Plan, ReadFault, Rest, Tap, damage, journal_unit, tapped,
};
use super::super::roll::Asked;
use super::super::roll_tests::{deadline, reset, resumed_reason};
use super::super::step_tests::power_cut_tests::{copied_media, copied_store};
use super::super::step_tests::{
    Choices, Held, KEYS, NEVER, STEP_US, judged, plan_reserve_in_small, step_duties_on, tick_fills,
    warm_objects,
};
use super::{
    Answer, Answering, TestDuties, Volume, key, own_alone, record_of, restart_of, transfer_request,
    warm, with_cell,
};
use crate::failover::planned::State;
use crate::failover::records::{NamedCheckpoint, Record, ShardRecord, Suffix};
use crate::host::fencer_tests::shared_table;
use crate::host::link::Link;
use crate::host::recover_tests::Identity;
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{TestOwner, settled, staged_over_on, staged_unsettled_as};
use crate::host::serve::tests::inline;
use crate::host::{Exit, Rerun};
use crate::net::Outcome;
use crate::storage::device::sim::{Captured, Fault, SimControl};
use crate::storage::device::{CommandToken, DeviceStatus, Operation};
use crate::storage::gate_fixture::Control;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Item, Key};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{layout, object_key, storage};
use crate::storage::{
    DELTA_REPLAY_PLANT, DeltaReplayPlant, IO_UNIT, LoadRefusal, MetadataOutcome, Quiesced,
    RecoveryReport, Storage, WorkBudget, sealed_cut,
};

/// A step of the drain at which the history is copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Point {
    /// Fills are stopped, on the first turn.
    K1,
    /// The store committed the Publish that the exit takes, and the exit has yet to adopt it.
    K2,
    /// Mutations are stopped, on the first turn.
    K3,
    /// The device accepted the write of the last sealed block and has not executed it.
    K4a,
    /// The device executed that write, and the certify is not submitted.
    K4b,
    /// The store committed the certify, and the exit has yet to adopt it.
    K5,
    /// The authority is withdrawn, and the transfer write was lost ahead of its commit.
    K6a,
    /// The store committed the transfer, and the exit has yet to adopt it.
    K6b,
}

const POINTS: [Point; 8] = {
    use Point::{K1, K2, K3, K4a, K4b, K5, K6a, K6b};
    [K1, K2, K3, K4a, K4b, K5, K6a, K6b]
};

/// A block that the device executed, of the crashed tenure's own suffix, from the copied record's cut up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    /// A block below the certified end that the record holds for the suffix.
    Below,
    /// A block at or above that end with a later executed command, which starts above the block: the evidence by
    /// which a load reads the hole as damage and not as the tail.
    Middle,
    /// The last executed block, at or above that end.
    Last,
}

/// What stands beside the crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Harm {
    Nothing,
    /// The block's bytes changed at rest, so every read of it returns the same wrong bytes.
    Corrupt(Block),
    /// Every read of the block fails.
    Unread(Block),
    /// The accepted write of the block moved no byte, which is the copy at [`Point::K4a`].
    Dropped(Block),
}

/// How a cell's restart ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ending {
    /// It serves the cell's one membership.
    Serves,
    /// Its load refuses `StaleWrite` and counts a damaged suffix.
    Damage,
    /// Its load refuses `Unreadable` and counts an unread block.
    Unread,
}

type Row = (Point, Harm, Ending);

const CELLS: [Row; 23] = {
    use Block::{Below, Last, Middle};
    use Ending::{Damage, Serves};
    use Harm::{Corrupt, Dropped, Nothing, Unread};
    use Point::{K1, K2, K3, K4a, K4b, K5, K6a, K6b};
    [
        (K1, Nothing, Serves),
        (K1, Corrupt(Below), Damage),
        (K1, Corrupt(Middle), Damage),
        (K1, Corrupt(Last), Serves),
        (K1, Unread(Below), Ending::Unread),
        (K1, Unread(Middle), Ending::Unread),
        (K1, Unread(Last), Ending::Unread),
        (K2, Nothing, Serves),
        (K3, Nothing, Serves),
        (K4a, Nothing, Serves),
        (K4a, Dropped(Last), Serves),
        (K4b, Nothing, Serves),
        (K4b, Corrupt(Last), Serves),
        (K4b, Unread(Last), Ending::Unread),
        (K5, Nothing, Serves),
        (K5, Corrupt(Below), Damage),
        (K5, Unread(Below), Ending::Unread),
        (K6a, Nothing, Serves),
        (K6a, Corrupt(Below), Damage),
        (K6a, Unread(Below), Ending::Unread),
        (K6b, Nothing, Serves),
        (K6b, Corrupt(Below), Damage),
        (K6b, Unread(Below), Ending::Unread),
    ]
};

/// The checkpoint a drain hands over, and whether the request dropped a pass that ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    /// The exit runs a capture pass of its own behind the stop of fills and takes its Publish.
    Own { dropped: bool },
    /// The exit takes the Publish of the pass that ran when fills stopped.
    UnderWay,
    /// The exit runs no pass and takes the checkpoint that its tenure published before.
    Standing { dropped: bool },
    /// The exit takes another Publish than that of the pass that ran when fills stopped.
    Another,
}

/// The acknowledged state behind one mutation.
struct Acknowledged {
    /// The object that the mutation filled or removed.
    n: u8,
    filled: bool,
    /// The journal block that holds the last byte of the mutation's record.
    lsn: u64,
    held: Held,
}

/// The state behind each acknowledged mutation, in order. A refused mutation adds none.
#[derive(Default)]
struct Ledger(Vec<Acknowledged>);

impl Ledger {
    /// The objects once every record in a block below `end` applied over the warm volume's.
    fn at(&self, end: u64) -> Held {
        let applied = self.0.iter().take_while(|state| state.lsn < end).last();
        applied.map_or_else(warm_objects, |state| state.held.clone())
    }

    fn last(&self) -> Held {
        self.at(u64::MAX)
    }

    /// Whether a FILL's record lies in a block from `cut` up.
    fn filled_from(&self, cut: u64) -> bool {
        (self.0.iter()).any(|state| state.filled && state.lsn >= cut)
    }
}

/// The history at one step, as a crash there leaves it.
#[derive(Clone)]
struct Crash {
    volume: Volume,
    registry: Control,
    record: ShardRecord,
    /// The crashed tenure's suffix as the record holds it.
    own: Suffix,
    /// The LSN behind the last block of that suffix that the device executed.
    executed: u64,
    /// The first LSN of the last write command that the device executed over that suffix.
    command: u64,
    /// The LSN behind the journal write that the device accepted and has not executed.
    waits: Option<u64>,
    /// The log's open LSN.
    head: u64,
}

impl Crash {
    /// The executed blocks of the class `block`, ascending.
    fn blocks(&self, block: Block) -> Vec<u64> {
        let written = self.own.start.max(self.record.cut)..self.executed;
        let certified = self.own.certified;
        let of = |lsn: &u64| match block {
            Block::Below => *lsn < certified,
            Block::Middle => *lsn >= certified && *lsn < self.command,
            Block::Last => *lsn >= certified && *lsn + 1 == self.executed,
        };
        written.filter(of).collect()
    }
}

/// The reservation table of `registry` with an empty command log.
fn table(registry: &Control) -> Control {
    let registry = registry.borrow();
    let table = shared_table(registry.entries.clone());
    table.borrow_mut().rtype = registry.rtype;
    table
}

/// The write commands that `control`'s device accepted over the journal blocks `start..head`, in order, each with
/// its first LSN, the LSN behind it and whether the device executed it.
fn journal_writes(control: &SimControl, (start, head): (u64, u64)) -> Vec<(u64, u64, bool)> {
    let capture = control.capture();
    assert!(
        !capture.overflow,
        "premise: the capture holds every command"
    );
    let held = control.held();
    let write = |event: &Captured| match *event {
        Captured::Submitted {
            operation: Operation::Write,
            device,
            ordinal,
            ..
        } => {
            let first = device.start() / IO_UNIT as u64;
            let lsn = (start..head).find(|lsn| journal_unit(*lsn) == first)?;
            let end = lsn + u64::from(device.byte_len()) / IO_UNIT as u64;
            let waits = held
                .iter()
                .any(|held| held.ordinal == ordinal && !held.moved);
            Some((lsn, end, !waits))
        }
        _ => None,
    };
    capture.events.iter().filter_map(write).collect()
}

/// What the tenure has published, or publishes, when its request arrives, as the seed draws it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ahead {
    Nothing,
    Pass,
    Checkpoint,
    CheckpointAndPass,
}

/// What befalls the outgoing tenure of a history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    /// It transfers its shard.
    Transfers,
    /// The store loses its transfer write, on which it ends at [`Point::K6a`].
    Loses,
    /// A defect of the harness: the exit that asked for the pass under way asks for a pass of its own in its place.
    AsksForAnother,
    /// Each read-back of the first unit of the pass under way fails, the last behind the stop of fills, so the pass
    /// ends unpublished ahead of the step `Capture`.
    FailsThePass,
}

/// The tenure at its transfer request.
#[derive(Clone, Copy)]
struct Asking {
    checkpoint: Option<NamedCheckpoint>,
    /// The passes that the tenure abandoned by then.
    abandoned: u64,
    /// The versions of the shard record that the store held by then.
    versions: usize,
}

/// The outgoing tenure of one history.
struct Outgoing<'w> {
    duties: TestDuties<'w>,
    storage: &'w Storage<TestPlatform>,
    control: SimControl,
    volume: Volume,
    registry: Control,
    session: u64,
    ahead: Ahead,
    /// The mutations ahead of the request at the least.
    least: usize,
    choices: Choices,
    held: Held,
    mutations: Mutations<'w>,
    ledger: Ledger,
    /// The checkpoint that the record named at the request.
    asked: Option<Asking>,
    /// The counter of the last pass that started ahead of the exit, and the cut that it sealed.
    passed: Option<(u32, u64)>,
    /// The pass that ran on the first turn with fills stopped.
    ran: Option<u32>,
    /// The object that the drain removed.
    removed: Option<u8>,
    act: Act,
    /// What the exit asked its capture for at the step `Capture`, on the turn behind the stop of fills.
    took: Option<Asked>,
    /// The read-back of [`Act::FailsThePass`] that the device holds.
    last_read: Option<CommandToken>,
    crashes: BTreeMap<Point, Crash>,
    turns: u64,
}

/// One reading of the tenure's suffix log.
struct Log {
    idle: bool,
    /// Whether the open block holds no record.
    clear: bool,
    head: u64,
    durable: u64,
    last: u64,
    reach: u64,
}

/// The turns a tenure may take ahead of its end.
const TURNS: u64 = 4_000;

impl<'w> Outgoing<'w> {
    fn log(&self) -> Result<Log, String> {
        let log = self.storage.with_suffix(|log| Log {
            idle: log.idle(),
            clear: log.queued().1 == 0,
            head: log.head(),
            durable: log.durable(),
            last: log.last_block(),
            reach: log.exit_reach(),
        });
        log.map_err(|refusal| format!("premise: the log's reading refused {refusal:?}"))
    }

    /// The stored record with the suffix of this tenure in it.
    fn record(&self) -> Result<(ShardRecord, Suffix), String> {
        let record = record_of(&self.volume.0);
        let own = (record.ancestry.as_slice().iter()).find(|suffix| suffix.session == self.session);
        let own = *own.ok_or("premise: the record holds no suffix of the tenure")?;
        Ok((record, own))
    }

    /// The counter of the capture pass that runs.
    fn running(&self) -> Option<u32> {
        match self.duties.capture.as_ref()?.pass {
            Pass::Walking { counter, .. }
            | Pass::Walked { counter, .. }
            | Pass::Encoding { counter }
            | Pass::Writing { counter, .. }
            | Pass::Proving { counter, .. }
            | Pass::Publishing { counter } => Some(counter),
            Pass::Idle | Pass::Finishing { .. } => None,
        }
    }

    /// The history as it stands, over the log's open LSN `head`.
    fn crash(&self, head: u64) -> Result<Crash, String> {
        let (record, own) = self.record()?;
        let writes = journal_writes(&self.control, (own.start, head));
        let executed = writes.iter().rfind(|(.., executed)| *executed);
        let waits = writes.iter().rfind(|(.., executed)| !executed);
        Ok(Crash {
            volume: (copied_store(&self.volume.0), copied_media(&self.volume.1)),
            registry: table(&self.registry),
            record,
            own,
            executed: executed.map_or(own.start, |write| write.1),
            command: executed.map_or(own.start, |write| write.0),
            waits: waits.map(|write| write.1),
            head,
        })
    }

    /// Copies the history at each point that holds now for the first time.
    fn copy(&mut self) -> Result<(), String> {
        let (Some(state), Some(asked)) = (self.duties.planned_state(), self.asked) else {
            return Ok(());
        };
        let log = self.log()?;
        let crash = self.crash(log.head)?;
        let (stopped, sealed) = (state == State::FillsStopped, state == State::Sealed);
        let certified = crash.own.certified == log.head;
        for point in POINTS {
            let holds = match point {
                Point::K1 => stopped,
                Point::K2 => stopped && crash.record.checkpoint != asked.checkpoint,
                Point::K3 => sealed,
                Point::K4a => sealed && log.clear && crash.waits == Some(log.head),
                Point::K4b => sealed && log.idle && !certified,
                Point::K5 => sealed && log.idle && certified,
                Point::K6a => state == State::Withdrawn && self.act == Act::Loses,
                Point::K6b => state == State::Withdrawn && self.act != Act::Loses,
            };
            if holds && !self.crashes.contains_key(&point) {
                self.crashes.insert(point, crash.clone());
                if point == Point::K1 {
                    self.ran = self.running();
                }
            }
        }
        Ok(())
    }

    /// One turn of the tenure: the duties' turn between two looks for a point, then a mutation and the request, or
    /// the drain's removal.
    fn turn(&mut self, owner: &mut TestOwner<'w>, now: u64) -> Result<Option<Exit>, String> {
        self.turns += 1;
        if self.turns > TURNS {
            let made = self.ledger.0.len();
            return Err(format!(
                "the tenure stalled past {TURNS} turns behind {made} mutations"
            ));
        }
        self.copy()?;
        let exit = self.duties.turn(owner, now);
        self.copy()?;
        self.watch();
        if exit.is_some() {
            return Ok(exit);
        }
        if self.crashes.contains_key(&Point::K6a) {
            return Ok(Some(Exit::Rerun(Rerun::Unwound)));
        }
        // The storage's clock stands from the drain's removal on, so the block that holds the removal's record comes
        // of no age and stays open until the exit seals it.
        if self.removed.is_none() {
            tick_fills(self.storage, now);
        }
        match self.duties.planned_state() {
            None => match resumed_reason() {
                Some(reason) => return Err(format!("premise: the exit resumed {reason:?}")),
                None if self.duties.open() == super::super::Open::Opened => {
                    self.mutate(owner)?;
                    self.ask(owner, now)?;
                }
                None => {}
            },
            Some(State::FillsStopped) => self.remove(owner)?,
            Some(_) => {}
        }
        Ok(None)
    }

    /// One turn of a FILL or one INVALIDATE of the seed's choice, in the ledger once the tenure acknowledged it.
    fn mutate(&mut self, owner: &mut TestOwner<'w>) -> Result<(), String> {
        let mut plan = Plan::of(NEVER, 0);
        plan.fill_to = 4;
        let ledger = (&mut self.held, &mut self.choices);
        (self.mutations).step(owner, self.storage, ledger, self.turns, plan);
        if let Some(&(n, lsn)) = self.mutations.placed.get(self.ledger.0.len()) {
            if lsn == u64::MAX {
                return Err("premise: the log's reading placed no mutation".to_owned());
            }
            self.record_state((n, self.held.contains_key(&n)), lsn);
        }
        Ok(())
    }

    fn record_state(&mut self, (n, filled): (u8, bool), lsn: u64) {
        let held = self.held.clone();
        self.ledger.0.push(Acknowledged {
            n,
            filled,
            lsn,
            held,
        });
    }

    /// Reads the pass that runs ahead of the exit's step `Capture` and what that step asked for, and lets the act of
    /// this tenure befall it.
    fn watch(&mut self) {
        if self.took.is_some() {
            return;
        }
        if let Some(counter) = self.running()
            && self.passed.is_none_or(|(passed, _)| passed != counter)
        {
            self.passed = Some((counter, sealed_cut()));
        }
        if self.act == Act::FailsThePass {
            self.fail_the_read_back();
        }
        if let Some(roll) = self.duties.rolling.as_mut() {
            self.took = roll.capture;
            if self.act == Act::AsksForAnother && matches!(self.took, Some(Asked::Pass(_))) {
                roll.capture = Some(Asked::Start);
            }
        }
    }

    /// Fails the read-back of the first unit of the pass that the request meets. The fourth failure ends the pass, so
    /// that read is held from its submit until fills stop or the exit drops the pass, and fails on the turn behind.
    fn fail_the_read_back(&mut self) {
        let capture = self.duties.capture.as_ref().expect("a capture policy");
        let Pass::Writing {
            staged,
            unit: Unit::Reading(0, _),
            retries,
            ..
        } = &capture.pass
        else {
            return;
        };
        if self.ahead == Ahead::CheckpointAndPass && capture.published == 0 {
            return;
        }
        let ends = self.crashes.contains_key(&Point::K1) || capture.dropped;
        let unit = layout().prefix_unit(staged.slot(), 0);
        let capture = self.control.capture();
        let read = capture.events.iter().rev().find_map(|event| match *event {
            Captured::Submitted {
                token,
                operation: Operation::Read,
                device,
                ..
            } if Some(device.start() / IO_UNIT as u64) == unit => Some(token),
            _ => None,
        });
        let mut held = self.control.held().into_iter();
        let Some(read) = held.find(|held| Some(held.token) == read && !held.moved) else {
            return;
        };
        match (*retries == 3, self.last_read) {
            (true, Some(token)) if ends => self.control.release(token),
            (true, Some(_)) => {}
            (last, _) => {
                let failure = Fault::Status(DeviceStatus::Kernel(-5));
                self.control.fault(read.token, failure);
                if last {
                    self.control.hold(read.token);
                    self.last_read = Some(read.token);
                }
            }
        }
    }

    /// Makes the publications due that the seed drew, and delivers the transfer request once they stand and the stop
    /// of fills a few turns later meets a block of each class: the record certifies a block of the tenure from its
    /// cut up, and two durable blocks lie past the certified end.
    fn ask(&mut self, owner: &TestOwner<'w>, now: u64) -> Result<(), String> {
        if self.asked.is_some() || self.ledger.0.len() < self.least {
            return Ok(());
        }
        let (record, own) = self.record()?;
        let spread =
            own.certified > own.start.max(record.cut) && self.log()?.durable >= own.certified + 2;
        let (cut, runs) = (self.duties.own_cut(owner), self.running().is_some());
        let filled = cut.is_some_and(|cut| self.ledger.filled_from(cut));
        let (stands, publishes) = match self.ahead {
            Ahead::Nothing => (spread, false),
            Ahead::Pass => (runs, spread),
            Ahead::Checkpoint => (spread && filled && !runs, cut.is_none()),
            Ahead::CheckpointAndPass => (filled && runs, cut.is_none() || spread && filled),
        };
        let stands = stands && (self.act != Act::FailsThePass || self.last_read.is_some());
        let capture = self.duties.capture.as_mut().expect("a capture policy");
        if publishes && matches!(capture.pass, Pass::Idle) {
            (capture.publish_due, capture.start_at) = (true, 0);
        }
        if stands {
            self.asked = Some(Asking {
                checkpoint: record.checkpoint,
                abandoned: capture.abandoned,
                versions: named_checkpoints(&self.volume.0).len(),
            });
            self.duties.deliver(&transfer_request(&record));
            self.duties.view_at = now;
        }
        Ok(())
    }

    /// Behind the stop of fills: gives up the pending FILL, and removes one object of the seed's choice at or above
    /// the cut of the checkpoint that the exit takes. That is the first turn that finds a pass under way and no
    /// record in the open block, or the first turn where the exit takes the checkpoint that stands.
    fn remove(&mut self, owner: &mut TestOwner<'w>) -> Result<(), String> {
        if let Some((fill, _)) = self.mutations.filling.take() {
            fill.abort();
        }
        let (log, (record, _)) = (self.log()?, self.record()?);
        let stands = (record.checkpoint).is_some_and(|named| named.session == self.session)
            && self
                .asked
                .is_some_and(|asked| asked.checkpoint == record.checkpoint)
            && log.head - record.cut <= log.reach;
        let due = match self.running() {
            Some(_) => log.clear,
            None => stands && self.ran.is_none(),
        };
        if self.removed.is_some() || !due {
            return Ok(());
        }
        let keys: Vec<u8> = self.held.keys().copied().collect();
        let n = keys[self.choices.next(keys.len() as u64) as usize];
        let removal = owner.invalidate(&object_key(n), 4, &mut WorkBudget::new(1 << 20));
        if !matches!(&removal, Ok(removal) if removal.removed.is_some()) {
            return Err(format!(
                "premise: the removal of object {n} read {removal:?}"
            ));
        }
        self.held.remove(&n);
        self.record_state((n, false), self.log()?.last);
        self.removed = Some(n);
        Ok(())
    }

    /// What the tenure did, read behind its end.
    fn told(self) -> Result<History, String> {
        let (first, last) = (self.crashes.get(&Point::K1), self.crashes.values().last());
        let (first, last) = first.zip(last).ok_or("premise: fills never stopped")?;
        let handed = last.record.checkpoint;
        let abandoned = self
            .duties
            .capture
            .as_ref()
            .map(|capture| capture.abandoned);
        let dropped = abandoned > self.asked.map(|asked| asked.abandoned);
        let kind = match self.ran {
            Some(ran) if handed.is_some_and(|named| named.capture == ran) => Kind::UnderWay,
            Some(_) => Kind::Another,
            None if handed == first.record.checkpoint => Kind::Standing { dropped },
            None => Kind::Own { dropped },
        };
        let mut left = last.clone();
        left.volume = self.volume.clone();
        left.registry = table(&self.registry);
        left.record = record_of(&self.volume.0);
        Ok(History {
            left,
            removed: self.removed.ok_or("premise: the drain removed no object")?,
            crashes: self.crashes,
            ledger: self.ledger,
            kind,
            asked: self.asked.ok_or("premise: the tenure took no request")?,
            passed: self
                .passed
                .filter(|(counter, _)| self.ran == Some(*counter)),
            took: self.took,
        })
    }
}

/// One seed's outgoing tenure.
struct History {
    crashes: BTreeMap<Point, Crash>,
    /// The history behind the tenure's end, with every command returned.
    left: Crash,
    ledger: Ledger,
    kind: Kind,
    removed: u8,
    asked: Asking,
    /// The counter and the cut of the pass that ran when fills stopped.
    passed: Option<(u32, u64)>,
    took: Option<Asked>,
}

/// The checkpoint that each version of the shard record in `store` names, oldest first.
fn named_checkpoints(store: &Shared) -> Vec<Option<NamedCheckpoint>> {
    let store = store.0.borrow();
    let versions = store.versions(&Key::Shard(shard())).iter();
    let record = |item: &Item| ShardRecord::decode(&item.value).expect("a shard record");
    versions.map(|item| record(item).checkpoint).collect()
}

/// Runs the outgoing tenure of `seed` over the warm volume, whose standby holds no registration, under `act`.
fn history(seed: u64, act: Act) -> Result<History, String> {
    let _reserve = plan_reserve_in_small();
    reset();
    let volume = warm();
    staged_over_on(
        volume.clone(),
        own_alone(),
        || storage(1),
        |mut stage| {
            let answer = match act {
                Act::Loses => Answer::Unknown { commit: false },
                _ => Answer::Commit,
            };
            let answering = Answering {
                inner: stage.store.clone(),
                answer: Rc::new(Cell::new(Some(answer))),
            };
            let policy = Some(policy_every(NEVER));
            let mut duties = step_duties_on(&stage, answering, policy, 2 * STEP_US)
                .requesting(key(), deadline());
            // A step by need certifies each block soon after its write, which leaves few blocks past the certified end.
            duties.period_only = true;
            let mut choices = Choices::of(seed);
            let ahead = [
                Ahead::Nothing,
                Ahead::Pass,
                Ahead::Checkpoint,
                Ahead::CheckpointAndPass,
            ][choices.next(4) as usize];
            let held = warm_objects();
            let mut tenure = Outgoing {
                duties,
                storage: stage.storage,
                control: stage.rounds.control.clone(),
                volume,
                registry: stage.registry.clone(),
                session: stage.owner.as_ref().expect("a live owner").tenure().get(),
                ahead,
                least: 4 + choices.next(8) as usize,
                choices,
                mutations: Mutations::new(&held),
                held,
                ledger: Ledger::default(),
                asked: None,
                passed: None,
                ran: None,
                removed: None,
                act,
                took: None,
                last_read: None,
                crashes: BTreeMap::new(),
                turns: 0,
            };
            let mut failure = None;
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| match tenure.turn(owner, now) {
                    Ok(exit) => exit,
                    Err(failed) => {
                        failure = Some(failed);
                        Some(Exit::Rerun(Rerun::Unwound))
                    }
                },
            );
            if let Some(failure) = failure {
                return Err(failure);
            }
            let proof = served.teardown.as_ref().ok().map(|end| end.proof);
            let wanted = match act {
                Act::Loses => Exit::Rerun(Rerun::Unwound),
                _ => Exit::Stopped,
            };
            match served.exit == wanted && proof == Some(Quiesced::AllReturned) {
                true => tenure.told(),
                false => Err(format!(
                    "premise: the tenure ended {:?} on {proof:?}",
                    served.exit
                )),
            }
        },
    )
}

type Got = (u8, Outcome, Vec<u8>);

/// What the restart of the host that a copied record names did.
struct Restarted {
    /// The answers to the GETs of [`KEYS`] in order, or how the bring-up ended short of `Live`.
    ended: Result<Vec<Got>, (Exit, Option<MetadataOutcome>)>,
    recovery: RecoveryReport,
    /// The reads of the harmed block that the load made, and those that failed.
    reads: Option<usize>,
    failed: u64,
    volume: Volume,
    registry: Control,
    /// The host that restarted, and the other one.
    hosts: (Identity, Identity),
}

/// Restarts the host that the record of `crash` names over a copy of the volume and the table, with `harm` on the
/// block at `harmed`, and sends it one GET of each key.
fn restarted(crash: &Crash, harm: Harm, harmed: Option<u64>) -> Restarted {
    let volume = (copied_store(&crash.volume.0), copied_media(&crash.volume.1));
    let registry = table(&crash.registry);
    let hosts = match (Identity::owner(), Identity::standby()) {
        (owner, standby) if crash.record.owner == owner.host => (owner, standby),
        (owner, standby) => (standby, owner),
    };
    let tap = Rc::new(RefCell::new(Tap::default()));
    let unit = harmed.map(journal_unit);
    match (harm, unit) {
        (Harm::Corrupt(_), Some(unit)) => damage(&volume.1, unit, Rest::Xor),
        (Harm::Unread(_), Some(unit)) => {
            tap.borrow_mut().fault = Some(ReadFault {
                unit,
                bad: Bad::Unreadable,
                second: None,
                times: u64::MAX,
                skip: 0,
            });
        }
        _ => {}
    }
    let keys: Vec<u8> = KEYS.collect();
    let link = Link::default();
    let world = (volume.clone(), registry.clone());
    let (ended, recovery) = tapped(&tap, || {
        staged_unsettled_as(hosts.0, world, &link, |staged| match staged {
            Ok(mut stage) => {
                let owner = stage.owner.as_ref().expect("a live owner");
                let recovery = owner.recovery_report();
                let mut gets = GetRun::new(&keys);
                stage.serve_until(
                    |rounds, _, stop| stop.store(gets.turn(rounds), Ordering::Release),
                    |_, _| None,
                );
                (Ok(gets.done), recovery)
            }
            Err(shorted) => {
                let recovery = match &shorted.unbrought.custody {
                    Custody::Owner(owner) => owner.recovery_report(),
                    Custody::Driver { .. } | Custody::Volume { .. } => RecoveryReport::default(),
                };
                (Err(settled(shorted)), recovery)
            }
        })
    });
    let tap = tap.borrow();
    assert!(!tap.overflow, "premise: the capture holds every command");
    Restarted {
        ended,
        recovery,
        reads: unit.map(|unit| tap.reads.iter().filter(|&&read| read == unit).count()),
        failed: tap.applied,
        volume,
        registry,
        hosts,
    }
}

impl Restarted {
    /// Judges the restart against `ending`, by equality with the objects `expected` where it serves.
    fn ends(&self, ending: Ending, expected: &Held) -> Result<(), String> {
        let warm = &self.recovery.warm;
        let counts = (warm.suffix_damage, warm.suffix_unread, warm.installed);
        let (refusal, counted) = match (ending, &self.ended) {
            (Ending::Serves, Ok(got)) => {
                (got.iter().cloned()).try_for_each(|got| judged(expected, got))?;
                let whole = got.len() == KEYS.count() && (counts.0, counts.1) == (0, 0);
                return whole.then_some(()).ok_or(format!(
                    "the restart answered {} GETs over a load that counts {counts:?}",
                    got.len()
                ));
            }
            (Ending::Serves, Err(ended)) => {
                return Err(format!(
                    "the restart ended {ended:?} over counts {counts:?} where the cell serves"
                ));
            }
            (Ending::Damage, _) => (LoadRefusal::StaleWrite, counts.0 > 0),
            (Ending::Unread, _) => (LoadRefusal::Unreadable, counts.1 > 0),
        };
        match &self.ended {
            Ok(_) => Err(format!(
                "the restart reached Live where the cell states the refusal {refusal:?}"
            )),
            Err((_, outcome))
                if *outcome == Some(MetadataOutcome::Unloadable(refusal))
                    && counted
                    && counts.2 == 0 =>
            {
                Ok(())
            }
            Err(ended) => Err(format!(
                "the restart ended {ended:?} over counts {counts:?} where the cell states {refusal:?}"
            )),
        }
    }

    /// ONE-RESTART over what the restart left.
    fn leaves_the_other_deposed(&self) -> Result<(), String> {
        let before = self.registry.borrow().medium;
        let (exit, commands) = restart_of(&self.volume, &self.registry, self.hosts.1);
        let medium = self.registry.borrow().medium - before;
        match (&exit, commands, medium) {
            (Some(Exit::Deposed), 0, 0) => Ok(()),
            _ => Err(format!(
                "the other host's restart ended {exit:?} with {commands} reservation commands and {medium} medium \
                 commands"
            )),
        }
    }
}

/// Why a history holds no pair of a point and a harm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unheld {
    /// The exit takes a checkpoint that stands, so its drain has no Publish.
    NoPublish,
    /// The copied suffix holds no executed block of the class.
    NoBlock,
    /// The device holds no journal write to drop.
    NoWrite,
    /// A write dropped below a certified end is a device that reported a write it lost.
    Lies,
}

impl History {
    /// The copy at `point` with the block that `harm` meets, of the seed's choice, or why there is none.
    fn meets(
        &self,
        seed: u64,
        (point, harm): (Point, Harm),
    ) -> Result<(&Crash, Option<u64>), Unheld> {
        let crash = self.crashes.get(&point).ok_or(Unheld::NoPublish)?;
        let block = match harm {
            Harm::Dropped(Block::Below) => return Err(Unheld::Lies),
            Harm::Dropped(_) if crash.waits.is_none() => return Err(Unheld::NoWrite),
            Harm::Nothing | Harm::Dropped(_) => return Ok((crash, None)),
            Harm::Corrupt(block) | Harm::Unread(block) => block,
        };
        let blocks = crash.blocks(block);
        match blocks.len() as u64 {
            0 => Err(Unheld::NoBlock),
            count => Ok((crash, Some(blocks[Choices::of(seed).next(count) as usize]))),
        }
    }

    /// Runs one cell; with `armed` false its block stays whole. The serve or the refusal is judged first and the
    /// premises behind it.
    fn cell(
        &self,
        seed: u64,
        (point, harm, ending): Row,
        armed: bool,
    ) -> Result<Option<Unheld>, String> {
        let standing = matches!(self.kind, Kind::Standing { .. });
        let (crash, block) = match self.meets(seed, (point, harm)) {
            Err(Unheld::NoPublish) if point != Point::K2 || !standing => {
                return Err(format!(
                    "premise: the drain, {:?}, passed no such step",
                    self.kind
                ));
            }
            Err(unheld) => return Ok(Some(unheld)),
            Ok(met) => met,
        };
        let served = match (harm, block) {
            (Harm::Corrupt(Block::Last), Some(lsn)) => lsn,
            _ => crash.executed,
        };
        let expected = self.ledger.at(served);
        let harm = if armed { harm } else { Harm::Nothing };
        let restarted = restarted(crash, harm, block);
        restarted.ends(ending, &expected)?;
        restarted.leaves_the_other_deposed()?;
        let removed = (self.ledger.0.last()).is_some_and(|state| state.lsn < crash.executed);
        let premises = [
            ("the load read the harmed block", restarted.reads != Some(0)),
            (
                "every read of the unread block failed",
                !matches!(harm, Harm::Unread(_))
                    || restarted.reads == Some(restarted.failed as usize),
            ),
            (
                "the device executed the block of the drain's removal behind the seal's write alone",
                removed == (point >= Point::K4b),
            ),
            (
                "the certify covers the log",
                point < Point::K5
                    || (crash.own.certified, crash.executed) == (crash.head, crash.head),
            ),
            (
                "the standby restarts behind the transfer alone",
                (restarted.hosts.0.host == Identity::standby().host) == (point == Point::K6b),
            ),
        ];
        match premises.into_iter().find(|(_, holds)| !holds) {
            Some((premise, _)) => Err(format!("premise unmet: {premise}")),
            None => Ok(None),
        }
    }

    /// The history with no crash and no harm: behind the tenure's own end the standby serves exactly the objects of
    /// the stop of mutations. A drain on a checkpoint that stands holds a FILL between its cut and the stop of fills.
    fn unharmed(&self) -> Result<(), String> {
        let restarted = restarted(&self.left, Harm::Nothing, None);
        restarted.ends(Ending::Serves, &self.ledger.last())?;
        restarted.leaves_the_other_deposed()?;
        let standing = matches!(self.kind, Kind::Standing { .. });
        match () {
            () if restarted.hosts.0.host != Identity::standby().host => {
                Err("premise unmet: the record names the standby owner".to_owned())
            }
            () if standing && !self.ledger.filled_from(self.left.record.cut) => {
                Err("premise unmet: a FILL lies above the standing cut".to_owned())
            }
            () => Ok(()),
        }
    }
}

/// The two tenures of `seed`, the one that transfers and the one whose transfer write is lost, which act alike up to
/// that write.
fn histories(seed: u64) -> Result<[History; 2], String> {
    let [handed, lost] = [history(seed, Act::Transfers)?, history(seed, Act::Loses)?];
    let acts = |history: &History| {
        let blocks: Vec<u64> = history.ledger.0.iter().map(|state| state.lsn).collect();
        (history.kind, blocks, history.ledger.last())
    };
    match acts(&handed) == acts(&lost) {
        true => Ok([handed, lost]),
        false => Err("premise: the two tenures of the seed differ".to_owned()),
    }
}

/// Runs each seed's history with no harm and then every cell. Returns one line a seed, then for each cell the seeds
/// that reached it by the kind of drain and those that hold no history for it, and the count of every other pair of a
/// point and a harm, `Held` or by the reason that a history holds none. The first failure returns with its seed and
/// its cell.
fn drain_crashes(seeds: &[u64]) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    let mut cells = [[0_u64; 4]; CELLS.len()];
    let mut others = BTreeMap::<String, u64>::new();
    let pairs = POINTS.into_iter().flat_map(|point| {
        let harms = [Harm::Corrupt, Harm::Unread, Harm::Dropped];
        let blocks = [Block::Below, Block::Middle, Block::Last];
        harms
            .map(|harm| blocks.map(|block| (point, harm(block))))
            .into_iter()
            .flatten()
    });
    let untabled = |pair: &(Point, Harm)| !CELLS.iter().any(|row| (row.0, row.1) == *pair);
    let untabled: Vec<(Point, Harm)> = pairs.filter(untabled).collect();
    for &seed in seeds {
        let failed = |failure: String| format!("seed {seed}: {failure}");
        let histories = histories(seed).map_err(failed)?;
        let of = |point: Point| &histories[usize::from(point == Point::K6a)];
        let kind = histories[0].kind;
        if kind == Kind::Another {
            let passed = histories[0].passed;
            return Err(failed(format!(
                "the exit took another Publish than that of pass {passed:?}"
            )));
        }
        histories[0]
            .unharmed()
            .map_err(|failure| failed(format!("no crash: {failure}")))?;
        let mut unheld = Vec::new();
        for (at, row) in CELLS.into_iter().enumerate() {
            let ran = of(row.0).cell(seed, row, true).map_err(|failure| {
                failed(format!(
                    "cell {} {:?} {:?}: {failure}",
                    at + 1,
                    row.0,
                    row.1
                ))
            })?;
            let column = match (ran, kind) {
                (Some(_), _) => 3,
                (None, Kind::Own { .. } | Kind::Another) => 0,
                (None, Kind::UnderWay) => 1,
                (None, Kind::Standing { .. }) => 2,
            };
            cells[at][column] += 1;
            unheld.extend(ran.map(|why| (at + 1, why)));
        }
        for &pair in &untabled {
            let why = match of(pair.0).meets(seed, pair) {
                Ok(_) => "Held".to_owned(),
                Err(why) => format!("{why:?}"),
            };
            *others.entry(why).or_default() += 1;
        }
        let (made, reached) = (histories[0].ledger.0.len(), CELLS.len() - unheld.len());
        lines.push(format!(
            "seed {seed}: {kind:?}; mutations {made}; cells {reached}; unheld {unheld:?}"
        ));
    }
    lines.push(format!("own, under way, standing, unheld: {cells:?}"));
    lines.push(format!("pairs of no cell: {others:?}"));
    Ok(lines)
}

#[test]
fn a_crash_at_each_step_of_a_transfer_s_drain_with_one_harmed_block_serves_one_membership_or_refuses()
 {
    let lines =
        inline(|| drain_crashes(&PINNED_SEEDS)).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(lines, PINNED, "{lines:#?}");
}

/// A seed of each kind of drain: the Publish of the pass under way, an own pass, a checkpoint that stands behind a
/// dropped pass, and an own pass behind a dropped pass. In the last the exit drops the pass with the log's head at the
/// exit's reach above the standing cut, a block more lies there on the turn behind the drop, and the exit runs a pass
/// of its own.
const PINNED_SEEDS: [u64; 4] = [4, 5, 10, 46];

const PINNED: [&str; 6] = [
    "seed 4: UnderWay; mutations 18; cells 23; unheld []",
    "seed 5: Own { dropped: false }; mutations 17; cells 23; unheld []",
    "seed 10: Standing { dropped: true }; mutations 24; cells 22; unheld [(8, NoPublish)]",
    "seed 46: Own { dropped: true }; mutations 34; cells 23; unheld []",
    "own, under way, standing, unheld: [[2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], \
     [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 0, 1], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], \
     [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], [2, 1, 1, 0], \
     [2, 1, 1, 0], [2, 1, 1, 0]]",
    "pairs of no cell: {\"Held\": 32, \"Lies\": 31, \"NoBlock\": 106, \"NoPublish\": 9, \"NoWrite\": 50}",
];

/// Control of the serving cells: with the delta replay's exclusion off, the standby's load behind the committed
/// transfer applies the checkpoint of the exit's own pass and drops no entry for the removal above its cut. The cell
/// fails by its comparison, with the bytes that the ledger held for the removed object.
#[test]
fn control_a_replay_that_excludes_nothing_serves_the_object_that_the_drain_removed() {
    let [handed, _] = histories(5).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(handed.kind, Kind::Own { dropped: false });
    let row = CELLS[20];
    assert_eq!((row.0, row.1), (Point::K6b, Harm::Nothing));
    let run =
        |plant| inline(|| with_cell(&DELTA_REPLAY_PLANT, plant, || handed.cell(5, row, true)));
    assert_eq!(run(None), Ok(None));
    let (n, behind) = (handed.removed, handed.ledger.0.len() - 1);
    let bytes = &handed.ledger.0[behind - 1].held[&n];
    assert_eq!(
        run(Some(DeltaReplayPlant::NoExclusion)),
        Err(format!("object {n}: served Some({bytes:?}), held None"))
    );
}

/// Control of the refusing cells, one ahead of the certify's commit and one behind it: with the block left whole the
/// restart reaches `Live`, and the cell fails by the refusal that it states.
#[test]
fn control_a_refusing_cell_whose_block_stays_whole_fails_by_the_refusal_it_states() {
    let [handed, _] = histories(5).unwrap_or_else(|failure| panic!("{failure}"));
    for (at, point) in [(1, Point::K1), (21, Point::K6b)] {
        let row = CELLS[at];
        assert_eq!(row, (point, Harm::Corrupt(Block::Below), Ending::Damage));
        assert_eq!(inline(|| handed.cell(5, row, true)), Ok(None), "{point:?}");
        assert_eq!(
            inline(|| handed.cell(5, row, false)),
            Err("the restart reached Live where the cell states the refusal StaleWrite".to_owned()),
            "{point:?}"
        );
    }
}

impl History {
    /// The Publishes that the store committed from the transfer request to the stop of mutations.
    fn publishes(&self) -> Result<usize, String> {
        let sealed = self
            .crashes
            .get(&Point::K3)
            .ok_or("premise: mutations never stopped")?;
        let named = named_checkpoints(&sealed.volume.0);
        let since = &named[self.asked.versions - 1..];
        Ok(since.windows(2).filter(|pair| pair[0] != pair[1]).count())
    }

    /// The comparisons that a transfer fails where a pass ran when its exit stopped fills and still ran at the exit's
    /// step `Capture`: the record it leaves names that pass's checkpoint at that pass's cut, and one Publish committed
    /// from the request to the stop of mutations. `Err` names a premise that the history missed: the pass, its cut
    /// below the log's head at the stop, or a FILL between that cut and the stop whose object stands at the
    /// withdrawal.
    fn misses_the_pass(&self) -> Result<Vec<String>, String> {
        let (counter, cut) = self
            .passed
            .ok_or("premise: no pass ran when fills stopped")?;
        if self.took != Some(Asked::Pass(counter)) {
            return Err(format!(
                "premise: the step Capture asked for {:?}",
                self.took
            ));
        }
        let last = self.ledger.last();
        let stands = |state: &Acknowledged| {
            state.filled && state.lsn >= cut && last.get(&state.n) == state.held.get(&state.n)
        };
        if !self.ledger.0.iter().any(stands) {
            return Err(format!(
                "premise: no FILL above the cut {cut} stands at the withdrawal"
            ));
        }
        let head = self.crashes[&Point::K1].head;
        if cut >= head {
            return Err(format!(
                "premise: the cut {cut} lies at or above the head {head} of the stop"
            ));
        }
        let record = &self.left.record;
        let named = record.checkpoint.map(|named| (named.capture, record.cut));
        let publishes = self.publishes()?;
        let comparisons = [
            (
                named == Some((counter, cut)),
                format!(
                    "the record names pass and cut {named:?} where {:?} ran",
                    (counter, cut)
                ),
            ),
            (
                publishes == 1,
                format!(
                    "{publishes} Publishes committed from the request to the stop of mutations"
                ),
            ),
        ];
        let missed = comparisons.into_iter().filter(|(holds, _)| !holds);
        Ok(missed.map(|(_, text)| text).collect())
    }
}

/// The seed whose transfer finds a pass under way with a FILL above the pass's cut that stands at the withdrawal, and
/// with a block sealed above that cut ahead of the stop of fills.
const PASSED: u64 = 13;

/// A transfer over a pass under way that the exit does not drop takes that pass's Publish. The pass sealed its cut
/// ahead of the stop of fills, so a FILL lies above it, and the standby serves the ledger's objects at the withdrawal
/// by equality, that FILL's among them.
#[test]
fn a_transfer_over_a_pass_under_way_hands_over_that_pass_s_checkpoint_and_every_fill_above_its_cut()
{
    let handed = history(PASSED, Act::Transfers).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(handed.misses_the_pass(), Ok(Vec::new()));
    assert_eq!(inline(|| handed.unharmed()), Ok(()));
}

/// Control: the exit of the same history asks for a pass of its own in the place of the one under way, whose Publish
/// commits unasked. The history fails by the pass that the record names and by the count of Publishes, and its
/// standby serves the ledger's objects still.
#[test]
fn control_an_exit_that_asks_for_another_pass_fails_by_its_counter_and_its_count_of_publishes() {
    let handed = history(PASSED, Act::AsksForAnother).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(handed.kind, Kind::Another);
    assert_eq!(inline(|| handed.unharmed()), Ok(()));
    let missed = [
        "the record names pass and cut Some((2, 36)) where (1, 34) ran",
        "2 Publishes committed from the request to the stop of mutations",
    ];
    assert_eq!(
        handed.misses_the_pass(),
        Ok(missed.map(str::to_owned).to_vec())
    );
}

/// A pass that runs when fills stop and ends unpublished on the turn behind, ahead of the exit's step `Capture`,
/// leaves the exit a pass of its own: one Publish commits, at a cut that no record of a FILL lies above, and the
/// standby serves the ledger's objects at the withdrawal by equality.
#[test]
fn a_transfer_whose_pass_under_way_fails_ahead_of_its_capture_step_publishes_a_pass_of_its_own() {
    let handed = history(PASSED, Act::FailsThePass).unwrap_or_else(|failure| panic!("{failure}"));
    let (counter, _) = handed
        .passed
        .expect("premise: a pass ran when fills stopped");
    let record = &handed.left.record;
    let named = record.checkpoint.expect("a checkpoint");
    assert_eq!(
        handed.took,
        Some(Asked::Start),
        "the exit asks for a pass of its own"
    );
    assert_eq!((handed.kind, named.capture), (Kind::Another, counter + 1));
    assert!(record.cut >= handed.crashes[&Point::K1].head);
    assert!(!handed.ledger.filled_from(record.cut));
    assert_eq!(handed.publishes(), Ok(1));
    assert_eq!(inline(|| handed.unharmed()), Ok(()));
}
