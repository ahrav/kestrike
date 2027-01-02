//! The fault cells of the planned handoff ([`Scenario::HandoffFault`](super::Scenario)): one fault a run, met by
//! the duty store of the outgoing tenure or scripted by the fleet.
//!
//! [`Fleet::arm_fault`] arms the cell's [`Hook`] once the sink handed the transfer request, with the handed cell, its
//! shard, the outgoing host and the target. Every duty store ([`DutyCounted`](super::DutyCounted)) shares the hook
//! and passes each write through [`meet`], which classes a write of the handed shard's record by the outgoing host:
//!
//! - [`Step::Transfer`]: the write names the target owner over a record that names the outgoing host.
//! - [`Step::Publish`]: the write changes the named checkpoint.
//! - [`Step::Certify`]: the first write after the committed Publish that keeps the owner and the checkpoint. The
//!   planned-request driver issues one shard-record job at a time and transfers only over the read its acknowledged
//!   certify committed, so on a run where one write lies between the Publish and the transfer that write is the
//!   certify; the certify cell asserts that order against the unfaulted handoff of its root.
//!
//! A fault meets its step once ([`HandoffFault::step`]) and the store gives that write the cell's answer
//! ([`HandoffFault::answer`]):
//!
//! | Cell | Step | Answer |
//! |---|---|---|
//! | `unpublished` | Publish | unknown, nothing written |
//! | `store-down` | Publish | unknown, nothing written; the store stays down for [`OUTAGE_ROUNDS`] |
//! | `transfer-refused` | Transfer | refused, nothing written |
//! | `transfer-lost` | Transfer | unknown, nothing written |
//! | `transfer-unknown` | Transfer | unknown, the write committed |
//! | crash after fills stop | Publish | unknown, nothing written, then the crash |
//! | crash after publish | Publish | committed, then the crash |
//! | crash after certify | Certify | committed, then the crash |
//! | crash after the withdrawal | Transfer | unknown, nothing written, then the crash |
//! | crash after the transfer request | Transfer | committed, then the crash |
//! | `unread-takeover` | Transfer | refused, nothing written |
//!
//! `refused`, `deadline`, `standby-changed` and `target-dies` meet no store step: the sink, the deploy phase, a
//! scripted record write and the fleet's host loop inject them.
//!
//! `unread-takeover` is the refused transfer with two episodes of the fault script behind it
//! ([`Scenario::episodes`](super::Scenario)). The store requests of the zone's reconciler fail for
//! [`UNREAD_ROUNDS`] rounds from the round after its loop read a report that shows the outgoing owner's exit
//! withdrawn ([`withdrawal_read`]), so the loop reads no shard record while the outgoing owner restarts in place.
//! The outgoing host crashes for the rest of the run once its restart serves ([`restarted_serves`]). Once the outage
//! heals, the loop reads the outgoing owner at the restart's attempt and fences it. Behind the mark the target takes
//! over; the loop then reads the target two attempts above the admitted tenure. The target's report states a takeover
//! as its recovery kind at that tenure, and the deploy gate, which reads a takeover above the tenure the transfer
//! wrote from that kind alone, keeps the transfer unreleased.
//!
//! The hook's marks: `crashed` is set by the write that crashes the outgoing process and cleared when
//! [`Fleet::crash_handed`] drops that tenure, which sets `dropped`; `down` is set by the store-down cell's write and
//! cleared when `crash_handed` opens the duty actor's outage in the same turn. While either mark is set, [`dead`]
//! fails every request of the armed cell's duty store and of no other.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::records::{Host, Record, ShardRecord};
use crate::net::ownership::Shard;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Key, Outcome, Refusal, Write};

use super::{Fleet, Live};

/// The step boundary of the outgoing owner's drain at which a crash cell crashes its process: at the Publish write
/// the store drops (`FillsStopped`), after the committed Publish, after the committed certify, at the transfer write
/// the store drops (`Withdrawn`), and after the committed transfer, before its reply (`TransferSent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Boundary {
    FillsStopped,
    Published,
    Certified,
    Withdrawn,
    TransferSent,
}

/// One fault cell; the module documentation states what each injects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HandoffFault {
    Refused,
    Deadline,
    Unpublished,
    StandbyChanged,
    StoreDown,
    TransferRefused,
    TransferLost,
    TransferUnknown,
    TargetDies,
    Crash(Boundary),
    UnreadTakeover,
}

/// The rounds the store-down cell's duty store stays down from its Publish write.
pub(crate) const OUTAGE_ROUNDS: u64 = 30;
pub(crate) const UNREAD_ROUNDS: u64 = 200;

impl HandoffFault {
    pub(crate) fn all() -> Vec<Self> {
        use Boundary::*;
        let mut all = vec![
            Self::Refused,
            Self::Deadline,
            Self::Unpublished,
            Self::StandbyChanged,
            Self::StoreDown,
            Self::TransferRefused,
            Self::TransferLost,
            Self::TransferUnknown,
            Self::TargetDies,
        ];
        all.extend([FillsStopped, Published, Certified, Withdrawn, TransferSent].map(Self::Crash));
        all.push(Self::UnreadTakeover);
        all
    }

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Refused => 1,
            Self::Deadline => 2,
            Self::Unpublished => 3,
            Self::StandbyChanged => 4,
            Self::StoreDown => 5,
            Self::TransferRefused => 6,
            Self::TransferLost => 7,
            Self::TransferUnknown => 8,
            Self::TargetDies => 9,
            Self::Crash(Boundary::FillsStopped) => 10,
            Self::Crash(Boundary::Published) => 11,
            Self::Crash(Boundary::Certified) => 12,
            Self::Crash(Boundary::Withdrawn) => 13,
            Self::Crash(Boundary::TransferSent) => 14,
            Self::UnreadTakeover => 15,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Refused => "refused",
            Self::Deadline => "deadline",
            Self::Unpublished => "unpublished",
            Self::StandbyChanged => "standby-changed",
            Self::StoreDown => "store-down",
            Self::TransferRefused => "transfer-refused",
            Self::TransferLost => "transfer-lost",
            Self::TransferUnknown => "transfer-unknown",
            Self::TargetDies => "target-dies",
            Self::Crash(Boundary::FillsStopped) => "crash-after-fills-stop",
            Self::Crash(Boundary::Published) => "crash-after-publish",
            Self::Crash(Boundary::Certified) => "crash-after-certify",
            Self::Crash(Boundary::Withdrawn) => "crash-after-withdrawal",
            Self::Crash(Boundary::TransferSent) => "crash-after-transfer-request",
            Self::UnreadTakeover => "unread-takeover",
        }
    }

    /// Whether the cell stops the handoff before the withdrawal.
    pub(crate) fn before(self) -> bool {
        matches!(
            self,
            Self::Refused
                | Self::Deadline
                | Self::Unpublished
                | Self::StandbyChanged
                | Self::StoreDown
        )
    }

    /// The step of the outgoing owner's drain whose write the cell's fault meets; `None` for a cell that meets no
    /// store step.
    pub(crate) fn step(self) -> Option<Step> {
        match self {
            Self::Unpublished
            | Self::StoreDown
            | Self::Crash(Boundary::FillsStopped | Boundary::Published) => Some(Step::Publish),
            Self::Crash(Boundary::Certified) => Some(Step::Certify),
            Self::TransferRefused
            | Self::TransferLost
            | Self::TransferUnknown
            | Self::UnreadTakeover
            | Self::Crash(Boundary::Withdrawn | Boundary::TransferSent) => Some(Step::Transfer),
            Self::Refused | Self::Deadline | Self::StandbyChanged | Self::TargetDies => None,
        }
    }

    /// The answer the duty store gives the write that meets the cell's step: its reply, and whether the write
    /// reaches the store.
    pub(crate) fn answer(self) -> Option<Answered> {
        let (reply, wrote) = match self {
            Self::Unpublished
            | Self::StoreDown
            | Self::TransferLost
            | Self::Crash(Boundary::FillsStopped | Boundary::Withdrawn) => (Reply::Unknown, false),
            Self::TransferRefused | Self::UnreadTakeover => (Reply::Refused, false),
            Self::TransferUnknown => (Reply::Unknown, true),
            Self::Crash(Boundary::Published | Boundary::Certified | Boundary::TransferSent) => {
                (Reply::Committed, true)
            }
            Self::Refused | Self::Deadline | Self::StandbyChanged | Self::TargetDies => {
                return None;
            }
        };
        let step = self.step()?;
        Some(Answered { step, reply, wrote })
    }

    /// The rounds the cell's duty store is down.
    pub(crate) fn down_rounds(self) -> u64 {
        match self {
            Self::StoreDown => OUTAGE_ROUNDS,
            _ => 0,
        }
    }
}

/// A shard-record write of the outgoing owner's drain, as [`meet`] classes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Publish,
    Certify,
    Transfer,
}

/// How the duty store answered a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reply {
    Committed,
    Refused,
    Unknown,
}

/// The duty store's answer to the write that met a fault's step, and whether that write added a version to the
/// store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Answered {
    pub(crate) step: Step,
    pub(crate) reply: Reply,
    pub(crate) wrote: bool,
}

/// One run's fault state, shared by the fleet and every duty store.
#[derive(Debug, Default)]
pub(crate) struct Hook {
    /// The cell's fault, the handed cell, its shard, the outgoing host and the target, once the request is handed.
    pub(crate) armed: Option<(HandoffFault, usize, Shard, Host, Host)>,
    /// Whether the Publish committed, after which a write that keeps owner and checkpoint is the certify.
    published: bool,
    /// The steps the fault met, each once.
    pub(crate) met: Vec<Step>,
    /// The answer to each write that met a step, in order.
    pub(crate) answered: Vec<Answered>,
    /// The rounds in which the armed cell's duty store was down: the round of the store-down fault and each round
    /// of the outage the fleet opens for it.
    pub(crate) down_rounds: u64,
    pub(crate) crashed: bool,
    pub(crate) dropped: bool,
    down: bool,
}

pub(crate) type FaultHook = Rc<RefCell<Hook>>;

/// What the duty store does with a write: forwards it, forwards it and answers unknown, or answers without
/// forwarding.
pub(crate) enum Act {
    Pass,
    CommitUnknown,
    Answer(Outcome),
}

/// Whether the duty store of cell `cell` answers nothing: the armed cell's store, from the write that crashed its
/// process or took its store down until the fleet drops that tenure or opens the outage.
pub(crate) fn dead(hook: &FaultHook, cell: Option<usize>) -> bool {
    let hook = hook.borrow();
    let armed = hook.armed.map(|(_, at, ..)| at);
    (hook.crashed || hook.down) && cell.is_some() && cell == armed
}

/// Classes the write of `key` by the store of `host`'s tenure and, when it is the armed fault's step met for the
/// first time, records the step, sets the crash or the store-down mark the cell states and returns the cell's act;
/// every other write passes.
pub(crate) fn meet(
    hook: &FaultHook,
    host: Option<Host>,
    store: &Shared,
    key: &Key,
    write: &Write,
) -> Act {
    let mut hook = hook.borrow_mut();
    let Some((fault, _, shard, from, target)) = hook.armed else {
        return Act::Pass;
    };
    if host != Some(from) || *key != Key::Shard(shard) || hook.crashed || hook.down {
        return Act::Pass;
    }
    let (Write::Create(value) | Write::Exact { value, .. }) = write;
    let Ok(next) = ShardRecord::decode(value) else {
        return Act::Pass;
    };
    let current = store.0.borrow().current(key).cloned();
    let Some(current) = current.and_then(|item| ShardRecord::decode(&item.value).ok()) else {
        return Act::Pass;
    };
    let step = if next.owner == target && current.owner == from {
        Step::Transfer
    } else if next.checkpoint != current.checkpoint {
        Step::Publish
    } else if hook.published && next.owner == from {
        Step::Certify
    } else {
        return Act::Pass;
    };
    if fault.step() != Some(step) || hook.met.contains(&step) {
        hook.published |= step == Step::Publish;
        return Act::Pass;
    }
    hook.met.push(step);
    let (act, crash) = match fault {
        HandoffFault::StoreDown => {
            hook.down = true;
            (Act::Answer(Outcome::Unknown), false)
        }
        HandoffFault::Unpublished | HandoffFault::TransferLost => {
            (Act::Answer(Outcome::Unknown), false)
        }
        HandoffFault::TransferRefused | HandoffFault::UnreadTakeover => {
            (Act::Answer(Outcome::NotCommitted(Refusal::Rejected)), false)
        }
        HandoffFault::TransferUnknown => (Act::CommitUnknown, false),
        HandoffFault::Crash(Boundary::FillsStopped | Boundary::Withdrawn) => {
            (Act::Answer(Outcome::Unknown), true)
        }
        HandoffFault::Crash(Boundary::Published | Boundary::Certified | Boundary::TransferSent) => {
            (Act::Pass, true)
        }
        // These cells meet no store step.
        HandoffFault::Refused
        | HandoffFault::Deadline
        | HandoffFault::StandbyChanged
        | HandoffFault::TargetDies => (Act::Pass, false),
    };
    hook.crashed |= crash;
    hook.published |= step == Step::Publish && matches!(act, Act::Pass);
    act
}

/// Records the answer `outcome` of the write of `key` when that write met a step: `met` and `versions` are the
/// hook's met steps and the key's committed versions before the write.
pub(crate) fn answered(
    hook: &FaultHook,
    (met, versions): (usize, usize),
    store: &Shared,
    key: &Key,
    outcome: Outcome,
) {
    let mut hook = hook.borrow_mut();
    let Some(&step) = hook.met.get(met) else {
        return;
    };
    let reply = match outcome {
        Outcome::Committed(_) => Reply::Committed,
        Outcome::NotCommitted(_) => Reply::Refused,
        Outcome::Unknown | Outcome::Throttled => Reply::Unknown,
    };
    let wrote = store.0.borrow().versions(key).len() > versions;
    hook.answered.push(Answered { step, reply, wrote });
}

/// Whether the store-down the cell's fault began is still open: the fault met its step and the armed cell's duty
/// store has been down for fewer rounds than the cell states.
pub(super) fn down_open(hook: &FaultHook) -> bool {
    let hook = hook.borrow();
    (hook.armed).is_some_and(|(fault, ..)| {
        !hook.answered.is_empty() && hook.down_rounds < fault.down_rounds()
    })
}

thread_local! {
    /// When true, [`target_due`] fires once the gate has admitted the transfer.
    pub(crate) static LOST_AT_ADMISSION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// When set, the target of [`HandoffFault::TargetDies`] loses the store in the place of its crash: no request of
    /// its host, the wait's and its owner process's among them, gets an answer, or none of a start of its owner process
    /// where the flag is true, for the rounds that the second word names, and for good at `None`.
    pub(crate) static STORELESS: std::cell::Cell<Option<(bool, Option<u64>)>> =
        const { std::cell::Cell::new(None) };
}

pub(crate) fn refuse_armed(entry: &str) {
    assert!(
        !LOST_AT_ADMISSION.get(),
        "LOST_AT_ADMISSION is armed, and {entry} stands for a run under no case"
    );
    let storeless = STORELESS.get();
    assert!(
        storeless.is_none(),
        "STORELESS is armed, {storeless:?}, and {entry} stands for a run under no case"
    );
}

/// For `target-dies`, [`target_due`] follows [`target_named`] when [`LOST_AT_ADMISSION`] is false and fires at
/// transfer admission when the flag is true.
pub(super) fn target_due(fleet: &Fleet<'_>) -> bool {
    match LOST_AT_ADMISSION.get() {
        true => fleet.waves.first_transfer().is_some(),
        false => target_named(fleet),
    }
}

/// Whether the handed cell's record names the armed fault's target owner.
pub(super) fn target_named(fleet: &Fleet<'_>) -> bool {
    let hook = fleet.waves.fault.borrow();
    let Some((_, at, _, _, target)) = hook.armed else {
        return false;
    };
    fleet.record_now(at).owner == target
}

/// Whether a report the zone's loop read shows the outgoing owner's exit with the label withdrawn, whatever the cause
/// of the withdrawal. In the `unread-takeover` cell, which uses it, the transfer arm withdrew for the plan, so the
/// entry holds the planned cause as well, and the deploy gate then holds that the owner took the request, which a
/// transfer's release waits for.
pub(super) fn withdrawal_read(fleet: &Fleet<'_>) -> bool {
    fleet
        .waves
        .exit_read(crate::failover::report::ExitStatus::Withdrawn)
}

/// Whether the outgoing owner's restart in place serves: the handed cell holds a recovery after its boot tenure's,
/// which the fleet logs once the restart's tenure has served its sweep. The cell's transfer write is refused, so
/// the recovery is the outgoing host's.
pub(super) fn restarted_serves(fleet: &Fleet<'_>) -> bool {
    fleet.cells[super::hosts::HANDED].recoveries.len() > 1
}

impl<'c> Fleet<'c> {
    /// Arms the cell's fault for the handed cell `at`, whose transfer moves the shard from `from` to `target`; the
    /// standby-changed cell also clears the record's standby here. `Plant::FaultUnarmed` arms nothing.
    pub(super) fn arm_fault(&mut self, at: usize, from: Host, target: Host) {
        let Some(fault) = self.config.scenario.handoff_fault() else {
            return;
        };
        if self.config.planted(super::Plant::FaultUnarmed) {
            self.planted = true;
            return;
        }
        let shard = self.cells[at].placement.shard;
        self.waves.fault.borrow_mut().armed = Some((fault, at, shard, from, target));
        if fault == HandoffFault::StandbyChanged {
            let mut client = crate::storage::store_tests::client(&self.store);
            let read = (client.read::<ShardRecord>(Key::Shard(shard)))
                .expect("the fleet's store answers the shard read");
            let mut next = *read.value();
            next.standby = None;
            let write = Write::Exact {
                expect: read.version(),
                value: next.encode(),
            };
            let mut store = self.store.clone();
            let outcome =
                crate::storage::store::Store::write(&mut store, &Key::Shard(shard), &write);
            assert!(
                matches!(outcome, Outcome::Committed(_)),
                "the scripted standby change commits"
            );
        }
    }

    /// After the duties' turns: counts a round the armed cell's duty store is down, opens the store-down cell's
    /// outage of the duty actor, and drops the tenure a crash cell's write crashed, as a crash drops it, queueing
    /// the process's next incarnation when the record still names its host. The crash ends the process with its
    /// host running on, so its supervisor reads the end at once, under no label and with no final status, as a
    /// kill's end is read ([`Fleet::end_crashed`]): the queued rerun starts from a supervisor that holds no
    /// child, and under a record that names another owner no later start is left to read the end.
    pub(super) fn crash_handed(&mut self, live: &mut Live<'_>) {
        let down = {
            let mut hook = self.waves.fault.borrow_mut();
            let out = (hook.armed).is_some_and(|(_, at, ..)| {
                let faults = self.faults.store.borrow();
                faults.out(super::duty_actor(at))
            });
            hook.down_rounds += u64::from(hook.down || out);
            let at = hook.armed.filter(|_| hook.down).map(|(_, at, ..)| at);
            hook.down = false;
            at
        };
        if let Some(at) = down {
            let since = self.round - self.host_start;
            let actor = super::duty_actor(at);
            let mut faults = self.faults.store.borrow_mut();
            faults.outage(Some(actor), since, since + OUTAGE_ROUNDS);
        }
        let at = {
            let mut hook = self.waves.fault.borrow_mut();
            let Some((_, at, ..)) = hook.armed.filter(|_| hook.crashed && !hook.dropped) else {
                return;
            };
            hook.dropped = true;
            hook.crashed = false;
            at
        };
        let Some(serving) = live[at].take() else {
            return;
        };
        self.cells[at].close(&serving, true);
        self.crashes += 1;
        let tenure = serving.tenure;
        drop(serving);
        self.reread_hosts(at);
        let member = self.cells[at].holder;
        self.end_crashed(member, at, None);
        if self.record_now(at).owner == self.topology.members[member].host {
            let displaced = self.reruns.insert(at, (member, tenure, self.round));
            self.log.rerun_displaced += u32::from(displaced.is_some());
        }
    }
}
