//! Failure precedence during `Soak::close`.

use std::cell::Cell;
use std::io::Write;
use std::num::NonZeroU8;
use std::rc::Rc;
use std::time::Duration;

use super::monitor_tests::fixture;
use super::*;
use crate::failover::records::Reach;
use crate::soak_tests::{
    Shut, another_holder, another_host_holds, answer_from_the_quiesce, hold_a_read,
    leave_a_report_out, serving,
};
use crate::storage::owner_fixture::{Device, SimControl, SimDisk, TestPlatform, last_read};
use crate::storage::{BufferArena, CommandToken};

const NOW: u64 = 10;

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: NonZeroU8::new(16).unwrap(),
    body_cap: 100,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    patience: Duration::from_secs(10),
};

const KEEPS: &str = "keep the receipt, the file of its name with .partial behind it where one stands, and the volume as they \
     stand until someone has read them: start no run";

type Plain<'s, 'a, W> = Soak<'s, 'a, TestPlatform, SimDisk, W>;

fn published<'s, 'a, W: Write>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    patience: Duration,
    receipt: W,
) -> (Plain<'s, 'a, W>, SimControl) {
    let Device { volume, control } = Device::new(storage, arena);
    let reader = storage.register().unwrap();
    let config = SoakConfig { patience, ..CONFIG };
    let mut soak = Soak::new(storage, volume, reader, config, receipt);
    soak.device = Some(control.clone());
    soak.clock = Some(super::stepped::Stepped::still(NOW));
    soak.fill(0).unwrap();
    for _ in 0..2_000 {
        if soak.unsettled() == 0 {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.published[0].is_some_and(|publication| publication.generation == 0),
        "premise: key 0 holds generation 0"
    );
    assert_eq!(
        (soak.unsettled(), soak.failure(), soak.witnesses().served),
        (0, None, true),
        "premise: a served run with an empty ledger and no failure"
    );
    (soak, control)
}

fn held<W: Write>(soak: &mut Plain<'_, '_, W>, control: &SimControl) -> CommandToken {
    soak.read(0).unwrap();
    let token = last_read(control).unwrap();
    control.try_hold(token).unwrap();
    assert_eq!(soak.reads.len(), 1, "premise: one read is out");
    token
}

fn keeps_the_volume(failure: Option<SoakFailure>) {
    let failure = failure.expect("a failure");
    let act = failure.remedy(Reach::Shared);
    assert!(
        !failure.reruns() && act.starts_with(KEEPS),
        "{failure:?}: {act}"
    );
}

fn lifecycle(receipt: &[u8]) -> String {
    let text = String::from_utf8(receipt.to_vec()).unwrap();
    let line = text.lines().last().expect("a lifecycle line");
    assert!(line.contains("\"lifecycle\""), "{line}");
    line.to_owned()
}

const OTHER_BYTES: SoakFailure = SoakFailure::Bytes {
    key: 0,
    generation: 1,
};

#[test]
fn a_read_that_completes_with_other_bytes_in_the_close_behind_a_sigterm_ends_the_run_bytes() {
    let (storage, arena) = fixture();
    let (mut soak, control) = published(&storage, &arena, CONFIG.patience, Vec::new());
    let token = held(&mut soak, &control);
    soak.interrupt();
    assert_eq!(soak.failure(), Some(SoakFailure::Interrupted), "premise");
    soak.reads[0].generation = 1;
    control.release(token);
    let ended = soak.close();
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(OTHER_BYTES), Some(SoakFailure::Interrupted)),
        "the read's bytes are generation 0's, and the soak expects generation 1"
    );
    keeps_the_volume(ended.failure);
    let line = lifecycle(&ended.receipt);
    assert!(
        line.contains("\"failure\": \"Some(Bytes { key: 0, generation: 1 })\"")
            && line.contains("\"replaced\": \"Interrupted\""),
        "{line}"
    );
    assert!(matches!(ended.closed, Closed::Drained(_)));
}

#[test]
fn a_read_that_completes_with_other_bytes_in_the_close_behind_a_receipt_line_that_timed_out_ends_the_run_bytes()
 {
    let (storage, arena) = fixture();
    let patience = Duration::from_millis(100);
    let (mut soak, control) = published(&storage, &arena, patience, Vec::new());
    let token = held(&mut soak, &control);
    AT_FLUSH.set(Some(Box::new(|| true)));
    soak.checkpoint();
    AT_FLUSH.take();
    let error = ReceiptError::of(&std::io::Error::from(std::io::ErrorKind::TimedOut));
    let unwritten = SoakFailure::Receipt {
        error,
        withdrawn: None,
    };
    assert_eq!(
        (soak.failure(), soak.reads.len()),
        (Some(unwritten), 1),
        "premise: the cut's line timed out with the read still out"
    );
    soak.reads[0].generation = 1;
    control.release(token);
    let ended = soak.close();
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(OTHER_BYTES), Some(unwritten))
    );
    keeps_the_volume(ended.failure);
}

#[test]
fn a_read_still_out_at_its_deadline_in_the_close_behind_a_sigterm_ends_the_run_stalled() {
    let (storage, arena) = fixture();
    let patience = Duration::from_millis(200);
    let (mut soak, control) = published(&storage, &arena, patience, Vec::new());
    let token = held(&mut soak, &control);
    let read = &soak.reads[0];
    let (run, id, op) = (read.run, read.id, read.op);
    soak.interrupt();
    soak.clock = Some(super::stepped::Stepped::by(NOW + 200_000, 1_000));
    let (device, mut out) = (control.clone(), Some(token));
    AT_QUIESCE.set(Some(Box::new(move || {
        if let Some(token) = out.take() {
            device.release(token);
        }
    })));
    let ended = soak.close();
    AT_QUIESCE.take();
    let stalled = SoakFailure::Stalled {
        run,
        id,
        op,
        deadline: NOW + 200_000,
    };
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(stalled), Some(SoakFailure::Interrupted)),
        "the read was admitted at {NOW} with 200,000 microseconds of patience"
    );
    keeps_the_volume(ended.failure);
}

thread_local! {
    /// The identity of the read a close's cancel met last, and whether it stood Stalled there.
    static AT_CANCEL: Cell<Option<(u64, bool)>> = const { Cell::new(None) };
}

/// The close judges its reads at the clock it reads behind its collection, ahead of its cancels. The held read
/// is one microsecond short of its deadline at the reading of the close's poll and past it at every later
/// reading, so the cancel meets it Stalled and the run ends with that read's failure. A close that sweeps at its
/// first reading alone cancels the read unmarked, takes its `Cancelled` outcome and ends with no `Stalled`.
#[test]
fn a_read_that_crosses_its_deadline_inside_the_close_s_collection_stands_stalled_at_its_cancel() {
    let (storage, arena) = fixture();
    let patience = Duration::from_millis(200);
    let (mut soak, control) = published(&storage, &arena, patience, Vec::new());
    let token = held(&mut soak, &control);
    let read = &soak.reads[0];
    let (run, id, op, deadline) = (read.run, read.id, read.op, read.deadline);
    assert_eq!(
        deadline,
        NOW + 200_000,
        "premise: the read was admitted at {NOW} with 200,000 microseconds of patience"
    );
    soak.interrupt();
    soak.clock = Some(super::stepped::Stepped::by(deadline - 1, 1_000));
    AT_CANCEL.set(None);
    soak.observe_cancel = Some(|read| AT_CANCEL.set(Some((read.id, read.stalled))));
    let (device, mut out) = (control.clone(), Some(token));
    AT_QUIESCE.set(Some(Box::new(move || {
        if let Some(token) = out.take() {
            device.release(token);
        }
    })));
    let ended = soak.close();
    AT_QUIESCE.take();
    assert_eq!(
        AT_CANCEL.get(),
        Some((id, true)),
        "the close's cancel meets the held read, and meets it Stalled"
    );
    let stalled = SoakFailure::Stalled {
        run,
        id,
        op,
        deadline,
    };
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(stalled), Some(SoakFailure::Interrupted))
    );
    keeps_the_volume(ended.failure);
}

fn withdrawn() -> SoakFailure {
    SoakFailure::Withdrawn {
        cause: another_holder(),
    }
}

#[test]
fn a_withdrawal_the_close_reads_behind_a_sigterm_ends_the_run_withdrawn() {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, _control, registry) = serving(&storage, &arena, CONFIG, Vec::new());
    leave_a_report_out(&mut soak, &registry);
    soak.interrupt();
    another_host_holds(&registry);
    let turns = answer_from_the_quiesce(&registry);
    let ended = soak.close();
    AT_QUIESCE.take();
    assert!(turns.get() > 0, "premise: the quiesce took a turn");
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(withdrawn()), Some(SoakFailure::Interrupted))
    );
    keeps_the_volume(ended.failure);
    let line = lifecycle(&ended.receipt);
    assert!(line.contains("\"replaced\": \"Interrupted\""), "{line}");
}

/// A cancelled read retains its outstanding command until `close` applies the command's terminal. When quiesce
/// collects that terminal with the final `Report` terminal, `close` applies both before reporting `drained`.
#[test]
fn the_close_applies_a_cancelled_read_s_terminal_that_the_quiesce_collects_beside_the_last_report()
{
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control, registry) = serving(&storage, &arena, CONFIG, Vec::new());
    let token = hold_a_read(&mut soak, &control);
    leave_a_report_out(&mut soak, &registry);
    another_host_holds(&registry);
    soak.interrupt();
    soak.config.patience = Duration::from_millis(20);
    let turns = Rc::new(Cell::new(0_u32));
    let (seen, answers, device) = (Rc::clone(&turns), Rc::clone(&registry), control.clone());
    AT_QUIESCE.set(Some(Box::new(move || {
        seen.set(seen.get() + 1);
        if seen.get() > 1 {
            return;
        }
        assert!(
            device.held().iter().any(|held| held.token == token),
            "premise: the drain ended with the read's command at the device"
        );
        answers.borrow_mut().budget = None;
        device.release(token);
        device.tick(64);
        assert_eq!(
            (device.pending(), device.deliverable() > 0),
            (0, true),
            "premise: (the commands the device has not posted, a completion a pick would deliver)"
        );
    })));
    let ended = soak.close();
    AT_QUIESCE.take();
    assert!(turns.get() > 0, "premise: the quiesce took a turn");
    let line = lifecycle(&ended.receipt);
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(withdrawn()), Some(SoakFailure::Interrupted)),
        "{line}"
    );
    assert!(
        line.contains("\"lifecycle\": \"drained\"")
            && line.contains("\"unsettled\": 0, \"reads\": 0, \"commands_pending\": 0, \"commands_abandoned\": 0,"),
        "{line}"
    );
    assert!(matches!(ended.closed, Closed::Drained(_)), "{line}");
}

#[test]
fn a_withdrawal_the_close_reads_behind_a_step_the_full_ledger_refused_ends_the_run_withdrawn() {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, _control, registry) = serving(&storage, &arena, CONFIG, Vec::new());
    leave_a_report_out(&mut soak, &registry);
    soak.config.capacity = 0;
    let refused = (0..2_000).find_map(|_| soak.step().err());
    assert_eq!(
        (refused, soak.failure()),
        (Some(Inconclusive::Ledger), Some(SoakFailure::Inconclusive)),
        "premise: a ledger with room for no entry refuses a step"
    );
    another_host_holds(&registry);
    let turns = answer_from_the_quiesce(&registry);
    let ended = soak.close();
    AT_QUIESCE.take();
    assert!(turns.get() > 0, "premise: the quiesce took a turn");
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(withdrawn()), Some(SoakFailure::Inconclusive))
    );
    keeps_the_volume(ended.failure);
}

#[test]
fn a_receipt_line_that_fails_in_the_close_behind_a_withdrawal_leaves_the_run_withdrawn() {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let shut = Rc::new(Cell::new(false));
    let receipt = Shut(Rc::clone(&shut));
    let (mut soak, _control, registry) = serving(&storage, &arena, CONFIG, receipt);
    another_host_holds(&registry);
    for _ in 0..4_096 {
        if soak.failure().is_some() {
            break;
        }
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), Some(withdrawn()), "premise");
    shut.set(true);
    let ended = soak.close();
    assert_eq!((ended.failure, ended.replaced), (Some(withdrawn()), None));
    keeps_the_volume(ended.failure);
}

#[test]
fn a_receipt_line_that_fails_in_the_close_behind_a_sigterm_leaves_the_run_interrupted() {
    let (storage, arena) = fixture();
    let shut = Rc::new(Cell::new(false));
    let receipt = Shut(Rc::clone(&shut));
    let (mut soak, _control) = published(&storage, &arena, CONFIG.patience, receipt);
    soak.interrupt();
    shut.set(true);
    let ended = soak.close();
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(SoakFailure::Interrupted), None),
        "both acts are a rerun, so the first failure stands"
    );
}

fn never_served<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
) -> (
    crate::soak_tests::ReservingSoak<'s, 'a, Vec<u8>>,
    crate::storage::gate_fixture::Control,
) {
    let standby = crate::storage::ServingAuthority::fixture_standby();
    let (volume, control, registry) =
        crate::storage::gate_fixture::attach_reserving(storage, arena, standby);
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control);
    for _ in 0..16 {
        let _ = soak.step();
    }
    assert_eq!(
        (soak.failure(), soak.witnesses().served),
        (None, false),
        "premise: the volume never served"
    );
    (soak, registry)
}

#[test]
fn a_refused_read_in_the_close_of_a_volume_that_never_served_leaves_the_run_interrupted() {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, _registry) = never_served(&storage, &arena);
    soak.interrupt();
    soak.closing = true;
    let refused = SoakFailure::Refused {
        key: 0,
        refusal: ReadRefusal::Closed,
    };
    assert!(
        refused.follows_from_not_serving() && !refused.reruns(),
        "premise: a volume that never served explains the refusal, whose own act keeps the volume"
    );
    soak.fail(refused);
    let ended = soak.close();
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(SoakFailure::Interrupted), None)
    );
}

#[test]
fn a_ledger_failure_in_the_close_replaces_a_recorded_fill_failure_of_a_volume_that_never_served() {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, _registry) = never_served(&storage, &arena);
    let refused = SoakFailure::Fill {
        key: 0,
        cause: FillCause::Admission,
    };
    let credits = SoakFailure::Credits {
        leases: 0,
        reported: Some(2),
    };
    assert!(
        refused.follows_from_not_serving() && !refused.reruns(),
        "premise: a volume that never served explains the fill's refusal, whose own act keeps the volume"
    );
    assert!(
        !credits.follows_from_not_serving() && !credits.reruns(),
        "premise: the ledger's failure stands on its own, and its act keeps the volume"
    );
    soak.fail(refused);
    soak.closing = true;
    soak.fail(credits);
    let ended = soak.close();
    assert_eq!(
        (ended.failure, ended.replaced),
        (Some(credits), Some(refused)),
        "the close would end the recorded failure NeverServing, whose act is a rerun"
    );
}
