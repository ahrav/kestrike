//! A seeded history of a planned transfer that crashes inside its drain with one harmed journal block. The outgoing
//! tenure fills and removes objects, takes one transfer request, and removes one object behind its stop of fills. The
//! store, the medium and the reservation table are copied at each [`Point`] of the drain, as a crash there leaves
//! them. A cell of [`CELLS`] harms one block of such a copy, or none, and restarts the host that the copied record
//! names. The expected objects come from the tenure's ledger of the mutations whose calls returned, which places each
//! at the journal block that the tenure's log gave its record. A removal is the owner's local call: it appends a
//! REMOVE, writes no coverage page and acknowledges no client, so a crash that loses one loses no acknowledged
//! invalidation.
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

use super::super::capture::Pass;
use super::super::capture_tests::{GetRun, policy_every};
use super::super::read_fault_tests::{
    Bad, Class, Mutations, Plan, ReadFault, Rest, Tap, class_of, damage, journal_unit, tapped,
};
use super::super::roll_tests::{deadline, reset, resumed_reason};
use super::super::step_tests::power_cut_tests::{copied_media, copied_store};
use super::super::step_tests::{
    Choices, Held, KEYS, NEVER, STEP_US, judged, plan_reserve_in_small, step_duties_on, tick_fills,
    warm_objects,
};
use super::{
    Answer, Answering, Plant, TestDuties, Volume, key, own_alone, record_of, restart_of,
    transfer_request, warm, with_cell, with_plant,
};
use crate::failover::planned::State;
use crate::failover::records::{NamedCheckpoint, ShardRecord, Suffix};
use crate::failover::serving::{Cause, State as Authority};
use crate::host::fallback::{Held as Hold, Verdict};
use crate::host::fencer_tests::shared_table;
use crate::host::link::Link;
use crate::host::recover_tests::Identity;
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{TestOwner, settled, staged_over_on, staged_unsettled_as};
use crate::host::serve::tests::inline;
use crate::host::{Exit, Rerun};
use crate::net::{DrainStage, Handoff, Outcome};
use crate::storage::device::Operation;
use crate::storage::device::sim::{Captured, SimControl};
use crate::storage::gate_fixture::Control;
use crate::storage::owner_fixture::residents;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{
    DELTA_REPLAY_PLANT, DeltaReplayPlant, IO_UNIT, InvalidateError, LoadRefusal, MetadataOutcome,
    Quiesced, RecoveryReport, Storage, WorkBudget,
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
    /// The authority is withdrawn, and the transfer write to the standby was lost ahead of its commit.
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
    /// Its load refuses `StaleWrite` and counts one damaged suffix.
    Damage,
    /// Its load refuses `Unreadable` and names the harmed block as the one unread block.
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

/// The checkpoint a drain hands over, and whether the exit dropped a pass of the tenure behind the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The exit runs a capture pass of its own behind the stop of fills and takes its Publish.
    Own { dropped: bool },
    /// The exit takes the Publish of the pass that ran when fills stopped.
    UnderWay,
    /// The exit runs no pass and takes the checkpoint that its tenure published before.
    Standing { dropped: bool },
}

/// The state behind one mutation whose call returned.
#[derive(PartialEq, Eq)]
struct Mutated {
    /// The journal block that holds the last byte of the mutation's record.
    lsn: u64,
    filled: bool,
    held: Held,
}

/// The state behind each mutation that the tenure made, in order. A refused mutation adds none.
#[derive(Default)]
struct Ledger(Vec<Mutated>);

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
    /// The LSN behind the last journal block of the tenure that the device executed, which no Publish raises.
    executed: u64,
    /// Whether the device accepted the write of the block at `executed` and has not executed it.
    waits: bool,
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
            Block::Middle => *lsn >= certified && *lsn + 1 < self.executed,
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

/// The LSN behind the last journal block that `control`'s device executed since the tenure opened its log at the LSN
/// `next`, and whether the device accepted the write of the block at that LSN and has not executed it. The log has one
/// write out at a time, and each write carries the one block behind the write before it, so the commands alone place
/// the blocks.
fn journal(control: &SimControl, mut next: u64) -> Result<(u64, bool), String> {
    let (capture, held) = (control.capture(), control.held());
    if capture.overflow {
        return Err("premise: the capture holds every command".to_owned());
    }
    let mut waits = false;
    for event in &capture.events {
        let Captured::Submitted {
            operation: Operation::Write,
            device,
            ordinal,
            ..
        } = *event
        else {
            continue;
        };
        let (unit, len) = (device.start() / IO_UNIT as u64, device.byte_len());
        if class_of(unit) != Class::Journal {
            continue;
        }
        if waits || (unit, len as usize) != (journal_unit(next), IO_UNIT) {
            return Err(format!(
                "premise: a journal write of {len} bytes starts at unit {unit} where block {next} comes next"
            ));
        }
        waits = (held.iter()).any(|held| held.ordinal == ordinal && !held.moved);
        next += u64::from(!waits);
    }
    Ok((next, waits))
}

/// What the tenure has published, or publishes, when its request arrives, as the seed draws it.
#[derive(Clone, Copy)]
enum Ahead {
    Nothing,
    Pass,
    Checkpoint,
    CheckpointAndPass,
}

/// The outgoing tenure of one history.
struct Outgoing<'w> {
    duties: TestDuties<'w>,
    storage: &'w Storage<TestPlatform>,
    control: SimControl,
    volume: Volume,
    registry: Control,
    /// The store's answer to the transfer write, until that write takes it.
    answer: Rc<Cell<Option<Answer>>>,
    session: u64,
    /// The LSN at which the tenure opened its log.
    start: Option<u64>,
    ahead: Ahead,
    /// The mutations ahead of the request at the least.
    least: usize,
    choices: Choices,
    held: Held,
    mutations: Mutations<'w>,
    ledger: Ledger,
    /// Whether the tenure has its request.
    asked: bool,
    /// Whether the exit dropped a pass that ran.
    dropped: bool,
    /// The pass that ran on the first turn with fills stopped.
    ran: Option<u32>,
    /// The object that the drain removed.
    removed: Option<u8>,
    /// Whether the store loses the transfer write, on which the tenure ends at [`Point::K6a`].
    loses: bool,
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
    /// The sequence number that the next appended record takes.
    seq: u64,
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
            seq: log.next_seq(),
        });
        log.map_err(|refusal| format!("premise: the log's reading refused {refusal:?}"))
    }

    /// Holds a mutation of object `n` whose call returned to one journal record behind the sequence number `before`,
    /// so the block that the log's reading gives it is the block of its own record.
    fn appended(&self, n: u8, before: u64) -> Result<(), String> {
        match self.log()?.seq == before + 1 {
            true => Ok(()),
            false => Err(format!(
                "the returned mutation of object {n} appended no single journal record"
            )),
        }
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

    /// Copies the history once for the points that hold now for the first time. The exit's machine says where the
    /// drain stands, and the owner has to stand there too; a point ahead of an adoption holds only while the exit
    /// waits for that reply.
    fn copy(&mut self, owner: &TestOwner<'w>) -> Result<(), String> {
        let Some(state) = self.duties.planned_state().filter(|_| self.asked) else {
            return Ok(());
        };
        let (stopped, sealed) = (state == State::FillsStopped, state == State::Sealed);
        let stage = owner.draining();
        if stopped && stage != Some(DrainStage::Fills)
            || sealed && stage != Some(DrainStage::Mutations)
        {
            return Err(format!(
                "the exit reads {state:?} where the owner's drain reads {stage:?}"
            ));
        }
        let (log, (record, own)) = (self.log()?, self.record()?);
        let start = self.start.ok_or("premise: the tenure opened its log")?;
        let (executed, waits) = journal(&self.control, start)?;
        let publishes = (self.duties.capture.as_ref()).is_some_and(|capture| {
            let named = record.checkpoint.map(|named| (named.session, named.capture));
            matches!(capture.pass, Pass::Publishing { counter } if named == Some((self.session, counter)))
        });
        let (certifies, certified) = (self.duties.roll_certifying(), own.certified == log.head);
        let (authority, target) = (owner.authority_report(), Identity::standby().host);
        let transfers = state == State::Withdrawn
            && (authority.state, authority.withdrawal)
                == (Authority::Withdrawn, Some(Cause::Planned))
            && owner.transfer() == Some(Handoff::Outstanding { target })
            && self.answer.get().is_none();
        let holds = |point: &Point| match point {
            Point::K1 => stopped,
            Point::K2 => stopped && publishes,
            Point::K3 => sealed,
            Point::K4a => sealed && log.clear && waits && executed + 1 == log.head,
            Point::K4b => sealed && log.idle && executed == log.head && !certified && !certifies,
            Point::K5 => sealed && log.idle && certified && certifies,
            Point::K6a => transfers && self.loses && record.owner != target,
            Point::K6b => transfers && !self.loses && record.owner == target,
        };
        let mut points = POINTS.to_vec();
        points.retain(|point| !self.crashes.contains_key(point) && holds(point));
        if points.is_empty() {
            return Ok(());
        }
        if points.contains(&Point::K1) {
            self.ran = self.running();
        }
        let crash = Crash {
            volume: (copied_store(&self.volume.0), copied_media(&self.volume.1)),
            registry: table(&self.registry),
            record,
            own,
            executed,
            waits,
            head: log.head,
        };
        (self.crashes).extend(points.into_iter().map(|point| (point, crash.clone())));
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
        self.copy(owner)?;
        // The exit asks for a drop on one turn, and the capture pass ends abandoned on a later one.
        let passes = |duties: &TestDuties<'w>| {
            let capture = duties.capture.as_ref().expect("a capture policy");
            (capture.dropped, capture.abandoned)
        };
        let (drops, before) = passes(&self.duties);
        let exit = self.duties.turn(owner, now);
        self.dropped |= drops && passes(&self.duties).1 > before;
        self.copy(owner)?;
        if exit.is_some() {
            return Ok(exit);
        }
        if self.crashes.contains_key(&Point::K6a) {
            return Ok(Some(Exit::Rerun(Rerun::Unwound)));
        }
        let state = self.duties.planned_state();
        if state == Some(State::FillsStopped) {
            self.remove(owner)?;
        }
        if matches!(state, Some(State::Sealed | State::Withdrawn)) {
            self.bars(owner)?;
        }
        // The storage's clock stands from the drain's removal on, so the block that holds the removal's record comes
        // of no age and stays open until the exit seals it.
        if self.removed.is_none() {
            tick_fills(self.storage, now);
        }
        if state.is_none() {
            match resumed_reason() {
                Some(reason) => return Err(format!("premise: the exit resumed {reason:?}")),
                None if self.duties.open() == super::super::Open::Opened => {
                    if self.start.is_none() {
                        self.start = Some(self.log()?.head);
                    }
                    self.mutate(owner)?;
                    self.ask(owner, now)?;
                }
                None => {}
            }
        }
        Ok(None)
    }

    /// One turn of a FILL or one removal of the seed's choice, in the ledger once the tenure made it. A log with no
    /// room for the record refuses a mutation, and with no fault nothing else does.
    fn mutate(&mut self, owner: &mut TestOwner<'w>) -> Result<(), String> {
        let mut plan = Plan::of(NEVER, 0);
        plan.fill_to = 4;
        let before = self.log()?.seq;
        let ledger = (&mut self.held, &mut self.choices);
        (self.mutations).step(owner, self.storage, ledger, self.turns, plan);
        let refused = self.mutations.refusals.keys();
        let room = |label: &&String| {
            !matches!(label.as_str(), "fill History(Room)" | "invalidate History")
        };
        if let Some(label) = refused.into_iter().find(room) {
            return Err(format!("premise: the tenure refused a mutation: {label}"));
        }
        if let Some(&(n, lsn)) = self.mutations.placed.get(self.ledger.0.len()) {
            if lsn == u64::MAX {
                return Err("premise: the log's reading placed no mutation".to_owned());
            }
            self.appended(n, before)?;
            self.record_state(lsn, self.held.contains_key(&n));
        }
        Ok(())
    }

    fn record_state(&mut self, lsn: u64, filled: bool) {
        let held = self.held.clone();
        self.ledger.0.push(Mutated { lsn, filled, held });
    }

    /// Makes the publications due that the seed drew, and delivers the transfer request. With no pass drawn beside it,
    /// the request waits until the record certifies a block of the tenure from its cut up and two durable blocks lie
    /// past the certified end, so that the stop of fills a few turns later meets a block of each class. With one, that
    /// spread makes the pass due, and the request waits for the pass alone, behind a checkpoint for a FILL from its
    /// cut up as well.
    fn ask(&mut self, owner: &TestOwner<'w>, now: u64) -> Result<(), String> {
        if self.asked || self.ledger.0.len() < self.least {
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
        let capture = self.duties.capture.as_mut().expect("a capture policy");
        if publishes && matches!(capture.pass, Pass::Idle) {
            (capture.publish_due, capture.start_at) = (true, 0);
        }
        if stands {
            self.asked = true;
            self.duties.deliver(&transfer_request(&record));
            self.duties.view_at = now;
        }
        Ok(())
    }

    /// Behind the stop of fills: gives up the pending FILL, and removes one object of the seed's choice at or above
    /// the cut of the checkpoint that the exit takes. That is the first turn with no record in the open block where a
    /// pass ran when fills stopped or runs since, or the first turn where the exit takes the checkpoint that stands. A
    /// log with no room for the record leaves the removal to a later turn. The object stands whole in the tenure's
    /// durable blocks, so a crash that loses its removal serves it.
    fn remove(&mut self, owner: &mut TestOwner<'w>) -> Result<(), String> {
        if let Some((fill, _)) = self.mutations.filling.take() {
            fill.abort();
        }
        let (log, (record, _)) = (self.log()?, self.record()?);
        let first = self.crashes.get(&Point::K1);
        let stands = (record.checkpoint).is_some_and(|named| named.session == self.session)
            && first.is_some_and(|crash| crash.record.checkpoint == record.checkpoint)
            && log.head <= record.cut + log.reach;
        let due = match self.running().or(self.ran) {
            Some(_) => log.clear,
            None => stands,
        };
        if self.removed.is_some() || !due {
            return Ok(());
        }
        let durable = self.ledger.at(log.durable);
        let whole = |(n, bytes): (&u8, &Vec<u8>)| (durable.get(n) == Some(bytes)).then_some(*n);
        let keys: Vec<u8> = self.held.iter().filter_map(whole).collect();
        let n = keys[self.choices.next(keys.len() as u64) as usize];
        match owner.invalidate(&object_key(n), 4, &mut WorkBudget::new(1 << 20)) {
            Ok(removal) if removal.removed.is_some() => {}
            Err(InvalidateError::History) => return Ok(()),
            removal => {
                return Err(format!(
                    "premise: the removal of object {n} read {removal:?}"
                ));
            }
        }
        self.held.remove(&n);
        self.appended(n, log.seq)?;
        self.record_state(self.log()?.last, false);
        self.removed = Some(n);
        Ok(())
    }

    /// Behind the stop of mutations: tries one removal of the lowest object that the tenure holds, on each turn with
    /// mutations stopped or the authority withdrawn. The owner refuses each, so the objects of the stop of mutations
    /// are the objects at the withdrawal and at the transfer.
    fn bars(&self, owner: &mut TestOwner<'w>) -> Result<(), String> {
        let Some(&n) = self.held.keys().next() else {
            return Ok(());
        };
        match owner.invalidate(&object_key(n), 4, &mut WorkBudget::new(1 << 20)) {
            Err(_) => Ok(()),
            Ok(_) => Err(format!(
                "the owner took a removal of object {n} behind the stop of mutations"
            )),
        }
    }

    /// What the tenure did, read behind its end.
    fn told(self) -> Result<History, String> {
        let (first, last) = (self.crashes.get(&Point::K1), self.crashes.values().last());
        let (first, last) = first.zip(last).ok_or("premise: fills never stopped")?;
        let removed = self.removed.ok_or("premise: the drain removed no object")?;
        let handed = last.record.checkpoint;
        let published = self.crashes.get(&Point::K2);
        if let Some(crash) = published.filter(|crash| crash.record.checkpoint != handed) {
            return Err(format!(
                "the exit handed over {handed:?} behind the Publish of {:?}",
                crash.record.checkpoint
            ));
        }
        let dropped = self.dropped;
        let kind = match self.ran {
            Some(ran) if handed.is_some_and(|named| named.capture == ran) => Kind::UnderWay,
            None if handed == first.record.checkpoint => match handed {
                Some(named) if named.session == self.session => Kind::Standing { dropped },
                _ => {
                    return Err(format!(
                        "the exit handed over {handed:?}, which no pass of the tenure published"
                    ));
                }
            },
            None => Kind::Own { dropped },
            Some(ran) => {
                return Err(format!(
                    "the exit handed over {handed:?} where pass {ran} ran when fills stopped"
                ));
            }
        };
        let standing = matches!(kind, Kind::Standing { .. });
        let steps = POINTS.into_iter().filter(|point| match point {
            Point::K2 => !standing,
            Point::K6a => self.loses,
            Point::K6b => !self.loses,
            _ => true,
        });
        if !steps.eq(self.crashes.keys().copied()) {
            let passed: Vec<&Point> = self.crashes.keys().collect();
            return Err(format!(
                "premise: the drain, {kind:?}, passed {passed:?} alone"
            ));
        }
        if self.loses {
            let before = &self.crashes[&Point::K5];
            let medium = *before.volume.1.borrow() == *last.volume.1.borrow();
            if !medium || before.record != last.record {
                return Err("premise: a lost transfer write leaves what K5 stored".to_owned());
            }
        }
        let mut left = last.clone();
        left.volume = self.volume.clone();
        left.registry = table(&self.registry);
        left.record = record_of(&self.volume.0);
        Ok(History {
            left,
            removed,
            crashes: self.crashes,
            ledger: self.ledger,
            kind,
        })
    }
}

/// One seed's outgoing tenure.
struct History {
    crashes: BTreeMap<Point, Crash>,
    /// The end of the tenure: its store, medium, table and record, with every command returned.
    left: Crash,
    ledger: Ledger,
    kind: Kind,
    removed: u8,
}

/// Runs the outgoing tenure of `seed` over the warm volume, whose standby holds no registration. The store commits
/// the transfer write, or loses it with `loses`.
fn history(seed: u64, loses: bool) -> Result<History, String> {
    let _reserve = plan_reserve_in_small();
    reset();
    let volume = warm();
    staged_over_on(
        volume.clone(),
        own_alone(),
        || storage(1),
        |mut stage| {
            let answer = match loses {
                true => Answer::Unknown { commit: false },
                false => Answer::Commit,
            };
            let answering = Answering {
                inner: stage.store.clone(),
                answer: Rc::new(Cell::new(Some(answer))),
            };
            let answer = Rc::clone(&answering.answer);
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
                answer,
                start: None,
                session: stage.owner.as_ref().expect("a live owner").tenure().get(),
                ahead,
                least: 4 + choices.next(8) as usize,
                choices,
                mutations: Mutations::new(&held),
                held,
                ledger: Ledger::default(),
                asked: false,
                dropped: false,
                ran: None,
                removed: None,
                loses,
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
            let wanted = match loses {
                true => Exit::Rerun(Rerun::Unwound),
                false => Exit::Stopped,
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

/// The answers to the GETs of [`KEYS`] in order, and how the tenure that gave them ended.
type Served = (Vec<Got>, Exit, Option<Quiesced>);

/// How a bring-up ended short of `Live`.
type Refused = (Exit, Option<Verdict>, Option<MetadataOutcome>);

/// What the restart of the host that a copied record names did.
struct Restarted {
    ended: Result<Served, Refused>,
    recovery: RecoveryReport,
    /// The residents of the pool at the refusal or ahead of the GETs, `None` where the restart ended with the driver
    /// alone in its custody.
    residents: Option<usize>,
    /// The reads of the harmed block that the load made, and those that failed.
    reads: Option<usize>,
    failed: u64,
    /// Whether the load made more commands than its capture holds.
    overflow: bool,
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
    let (ended, recovery, residents) = tapped(&tap, || {
        staged_unsettled_as(hosts.0, world, &link, |staged| match staged {
            Ok(mut stage) => {
                let owner = stage.owner.as_ref().expect("a live owner");
                let (recovery, held) = (owner.recovery_report(), residents(stage.storage));
                let mut gets = GetRun::new(&keys);
                let (served, _) = stage.serve_until(
                    |rounds, _, stop| stop.store(gets.turn(rounds), Ordering::Release),
                    |_, _| None,
                );
                let proof = served.teardown.as_ref().ok().map(|end| end.proof);
                (Ok((gets.done, served.exit, proof)), recovery, Some(held))
            }
            Err(shorted) => {
                let (recovery, held) = match &shorted.unbrought.custody {
                    Custody::Owner(owner) => {
                        (owner.recovery_report(), Some(residents(owner.storage())))
                    }
                    Custody::Volume { volume, .. } => {
                        (RecoveryReport::default(), Some(residents(volume.storage())))
                    }
                    Custody::Driver { .. } => (RecoveryReport::default(), None),
                };
                let verdict = shorted.unbrought.verdict();
                let (exit, outcome) = settled(shorted);
                (Err((exit, verdict, outcome)), recovery, held)
            }
        })
    });
    let tap = tap.borrow();
    Restarted {
        ended,
        recovery,
        residents,
        reads: unit.map(|unit| tap.reads.iter().filter(|&&read| read == unit).count()),
        failed: tap.applied,
        overflow: tap.overflow,
        volume,
        registry,
        hosts,
    }
}

impl Restarted {
    /// Judges the restart against `ending`. Where it serves, its answers equal the objects `expected`, its tenure then
    /// stops with every command returned, and its load installed those objects alone. Where it refuses, the bring-up
    /// ends held under the verdict of that refusal, its report counts the damaged suffix or names the unread block,
    /// and its load installed nothing. The report and the pool each count what stands installed.
    fn ends(
        &self,
        ending: Ending,
        (harm, block): (Harm, Option<u64>),
        expected: &Held,
    ) -> Result<(), String> {
        // An unread last block has nothing behind it that shows damage; any other hole of these cells is damage.
        let damaged = u32::from(harm != Harm::Unread(Block::Last));
        let (refusal, suffix, installed) = match ending {
            Ending::Serves => (None, (0, 0, None), expected.len()),
            Ending::Damage => {
                let refusal = (LoadRefusal::StaleWrite, Verdict::Drop);
                (Some(refusal), (1, 0, None), 0)
            }
            Ending::Unread => {
                let refusal = (LoadRefusal::Unreadable, Verdict::Hold(Hold::Cause));
                (Some(refusal), (damaged, 1, block), 0)
            }
        };
        match (&self.ended, refusal) {
            (Ok((got, exit, proof)), None) => {
                (got.iter().cloned()).try_for_each(|got| judged(expected, got))?;
                let stopped = (exit, *proof) == (&Exit::Stopped, Some(Quiesced::AllReturned));
                if got.len() != KEYS.count() || !stopped {
                    let answers = got.len();
                    return Err(format!(
                        "the restart answered {answers} GETs and ended {exit:?} on {proof:?}"
                    ));
                }
            }
            (Ok(_), Some((refusal, _))) => {
                return Err(format!(
                    "the restart reached Live where the cell states the refusal {refusal:?}"
                ));
            }
            (Err((Exit::Held { .. }, verdict, outcome)), Some((refusal, wanted)))
                if (*verdict, *outcome)
                    == (Some(wanted), Some(MetadataOutcome::Unloadable(refusal))) => {}
            (Err(ended), refusal) => {
                return Err(format!(
                    "the restart ended {ended:?} where the cell states the refusal {refusal:?}"
                ));
            }
        }
        let warm = &self.recovery.warm;
        let read = (
            (
                warm.suffix_damage,
                warm.suffix_unread,
                warm.first_unread_lsn,
            ),
            (warm.installed, self.residents),
        );
        let wanted = (suffix, (installed as u64, Some(installed)));
        (read == wanted).then_some(()).ok_or(format!(
            "the load's damaged and unread blocks and its installed objects read {read:?} where the cell states \
             {wanted:?}"
        ))
    }

    /// ONE-RESTART over what the restart left.
    fn leaves_the_other_deposed(&self) -> Result<(), String> {
        let before = self.registry.borrow().medium;
        let (exit, commands) = restart_of(&self.volume, &self.registry, self.hosts.1);
        let medium = self.registry.borrow().medium - before;
        match (&exit, commands, medium) {
            (Some((Exit::Deposed, true)), 0, 0) => Ok(()),
            _ => Err(format!(
                "the other host's restart, and whether its device stayed unconnected, read {exit:?} with {commands} \
                 reservation commands and {medium} medium commands"
            )),
        }
    }
}

/// Why a history holds no pair of a point and a harm.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unheld {
    /// The exit takes a checkpoint that stands, so its drain has no Publish.
    NoPublish,
    /// The copy holds no block of the class that the harm can meet.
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
            Harm::Dropped(_) if !crash.waits => return Err(Unheld::NoWrite),
            // The log has one write out at a time, so no executed command lies behind a dropped one.
            Harm::Dropped(Block::Middle) => return Err(Unheld::NoBlock),
            Harm::Dropped(Block::Last) => return Ok((crash, Some(crash.executed))),
            Harm::Nothing => return Ok((crash, None)),
            Harm::Corrupt(block) | Harm::Unread(block) => block,
        };
        let blocks = crash.blocks(block);
        // The complement gives a draw of its own, since the seed's first draws chose the tenure.
        match blocks.len() as u64 {
            0 => Err(Unheld::NoBlock),
            count => Ok((crash, Some(blocks[Choices::of(!seed).next(count) as usize]))),
        }
    }

    /// Runs one cell; with `armed` false its block stays whole. The serve or the refusal is judged first and the
    /// premises behind it. A drain on a checkpoint that stands holds no cell at K2, and every other cell of a history
    /// has its block.
    fn cell(
        &self,
        seed: u64,
        (point, harm, ending): Row,
        armed: bool,
    ) -> Result<Option<Unheld>, String> {
        let (crash, block) = match self.meets(seed, (point, harm)) {
            Err(Unheld::NoPublish) => return Ok(Some(Unheld::NoPublish)),
            Err(unheld) => return Err(format!("premise: the copy meets no such harm: {unheld:?}")),
            Ok(met) => met,
        };
        let expected = match (harm, block) {
            (Harm::Corrupt(Block::Last), Some(lsn)) => self.ledger.at(lsn),
            (Harm::Nothing, _) if point >= Point::K4b => self.ledger.last(),
            _ => self.ledger.at(crash.executed),
        };
        let met = (harm, block);
        let harm = if armed { harm } else { Harm::Nothing };
        let restarted = restarted(crash, harm, block);
        restarted.ends(ending, met, &expected)?;
        restarted.leaves_the_other_deposed()?;
        let last = self.ledger.0.last().expect("the drain's removal").lsn;
        let lost = matches!(point, Point::K3 | Point::K4a);
        let frontier = match point {
            Point::K1 | Point::K2 | Point::K3 => crash.executed <= last,
            Point::K4a => crash.executed == last,
            _ => crash.executed == last + 1,
        };
        let reads = match harm {
            Harm::Nothing => (None, 0),
            Harm::Unread(_) => (Some(1), 1),
            Harm::Corrupt(_) | Harm::Dropped(_) => (Some(2), 0),
        };
        let premises = [
            ("the capture holds every command", !restarted.overflow),
            (
                "the restart submitted one read of a block that failed its read and two of any other harmed block",
                (restarted.reads, restarted.failed) == reads,
            ),
            (
                "the device executed blocks below the drain's removal alone through K3, each of them at K4a, and its \
                 block as the last from K4b on",
                frontier,
            ),
            (
                "the drain's REMOVE ends in the open block at K3",
                point != Point::K3 || last == crash.head,
            ),
            (
                "the restart that loses the drain's removal serves its object",
                !lost || expected.contains_key(&self.removed),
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
        restarted.ends(Ending::Serves, (Harm::Nothing, None), &self.ledger.last())?;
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
    let [handed, lost] = [history(seed, false)?, history(seed, true)?];
    let alike = (handed.kind, handed.removed) == (lost.kind, lost.removed)
        && handed.ledger.0 == lost.ledger.0;
    match alike {
        true => Ok([handed, lost]),
        false => Err("premise: the two tenures of the seed differ".to_owned()),
    }
}

/// The cells, by their numbers, that a seed holds no history for.
type Missed = Vec<(usize, Unheld)>;

/// Runs the history of `seed` with no harm and then every cell, and returns its two tenures with each cell that they
/// hold no history for. The first failure returns with its cell.
fn judged_cells(seed: u64) -> Result<([History; 2], Missed), String> {
    let histories = histories(seed)?;
    (histories[0].unharmed()).map_err(|failure| format!("no crash: {failure}"))?;
    let mut unheld = Vec::new();
    for (at, row) in (1..).zip(CELLS) {
        let ran = of(&histories, row.0).cell(seed, row, true);
        let ran = ran.map_err(|failure| format!("cell {at} {:?} {:?}: {failure}", row.0, row.1))?;
        unheld.extend(ran.map(|why| (at, why)));
    }
    Ok((histories, unheld))
}

/// The tenure whose copy at `point` the cells meet.
fn of(histories: &[History; 2], point: Point) -> &History {
    &histories[usize::from(point == Point::K6a)]
}

/// Judges each seed. Returns one line a seed with its kind of drain, the cells it reached and those it holds no
/// history for, and the counts of the sweep for a run by hand: the mutations of each seed, for each cell the seeds
/// that reached it by the kind of drain and those that did not, and every other pair of a point and a harm, `Held` or
/// by the reason that a history holds none. The first failure returns with its seed.
fn drain_crashes(seeds: &[u64]) -> Result<(Vec<String>, String), String> {
    let mut lines = Vec::new();
    let mut mutations = Vec::new();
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
        let judged = judged_cells(seed).map_err(|failure| format!("seed {seed}: {failure}"))?;
        let (histories, unheld) = judged;
        let kind = histories[0].kind;
        let column = match kind {
            Kind::Own { .. } => 0,
            Kind::UnderWay => 1,
            Kind::Standing { .. } => 2,
        };
        for (at, counts) in (1..).zip(&mut cells) {
            let missed = unheld.iter().any(|(cell, _)| *cell == at);
            counts[if missed { 3 } else { column }] += 1;
        }
        for &(point, harm) in &untabled {
            let why = match of(&histories, point).meets(seed, (point, harm)) {
                Ok(_) => "Held".to_owned(),
                Err(why) => format!("{why:?}"),
            };
            *others
                .entry(format!("{why} {point:?} {harm:?}"))
                .or_default() += 1;
        }
        mutations.push((seed, histories[0].ledger.0.len()));
        let reached = CELLS.len() - unheld.len();
        lines.push(format!(
            "seed {seed}: {kind:?}; cells {reached}; unheld {unheld:?}"
        ));
    }
    let counts = format!(
        "mutations {mutations:?}\nown, under way, standing, unheld {cells:?}\npairs of no cell {others:#?}"
    );
    Ok((lines, counts))
}

#[test]
fn a_crash_at_each_step_of_a_transfer_s_drain_with_one_harmed_block_serves_one_membership_or_refuses()
 {
    let (lines, counts) =
        inline(|| drain_crashes(&PINNED_SEEDS)).unwrap_or_else(|failure| panic!("{failure}"));
    println!("{counts}");
    assert_eq!(lines, PINNED, "{lines:#?}");
}

/// Seeds of four drains: the Publish of the pass under way, an own pass, a checkpoint that stands behind a dropped
/// pass, and an own pass behind a dropped pass. No pinned seed takes a checkpoint that stands with no pass dropped.
/// By a trace by hand, which no line asserts, the last comes where the log's head leaves the exit's reach above the
/// standing cut between the turn of the drop and the turn behind it.
const PINNED_SEEDS: [u64; 4] = [4, 5, 10, 56];

const PINNED: [&str; 4] = [
    "seed 4: UnderWay; cells 23; unheld []",
    "seed 5: Own { dropped: false }; cells 23; unheld []",
    "seed 10: Standing { dropped: true }; cells 22; unheld [(8, NoPublish)]",
    "seed 56: Own { dropped: true }; cells 23; unheld []",
];

/// The tenure of seed 5 that transfers behind an own pass, whose cells the controls run.
fn handed() -> History {
    let handed = inline(|| history(5, false)).unwrap_or_else(|failure| panic!("{failure}"));
    assert_eq!(handed.kind, Kind::Own { dropped: false });
    handed
}

/// Control of the serving cells: with the delta replay's exclusion off, the standby's load behind the committed
/// transfer applies the checkpoint of the exit's own pass and drops no entry for the removal above its cut. The cell
/// fails by its comparison, with the bytes that the ledger held for the removed object.
#[test]
fn control_a_replay_that_excludes_nothing_serves_the_object_that_the_drain_removed() {
    let handed = handed();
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

/// Control of the stop of mutations: under the driver's plant that reopens admission at the withdrawal, the owner
/// takes the removal that the tenure tries behind that stop, and the history fails by it.
#[test]
fn control_a_withdrawal_that_reopens_admission_fails_by_the_removal_it_takes() {
    let handed = handed();
    let n = *(handed.ledger.last().keys().next()).expect("an object at the stop of mutations");
    let run = |plant: Option<Plant>| {
        let tenure = || history(5, false).map(|history| history.kind);
        inline(|| plant.map_or_else(tenure, |plant| with_plant(plant, tenure)))
    };
    assert_eq!(run(None), Ok(handed.kind));
    assert_eq!(
        run(Some(Plant::MutationsAfterSeal)),
        Err(format!(
            "the owner took a removal of object {n} behind the stop of mutations"
        ))
    );
}

/// Control of the refusing cells, one ahead of the certify's commit and one behind it: with the block left whole the
/// restart reaches `Live`, and the cell fails by the refusal that it states.
#[test]
fn control_a_refusing_cell_whose_block_stays_whole_fails_by_the_refusal_it_states() {
    let handed = handed();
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
