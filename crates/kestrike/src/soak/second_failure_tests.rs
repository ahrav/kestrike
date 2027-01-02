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

#[derive(Clone, Default)]
struct Tape {
    lines: Rc<std::cell::RefCell<Vec<u8>>>,
    shut: Rc<Cell<bool>>,
}

impl Write for Tape {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.shut.get() {
            return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
        }
        self.lines.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Other {
    Nobody,
    /// Another host's pair holds the reservation.
    Holder,
    Registrant,
    /// Each listed pair appears only as a registrant.
    Unheld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Roots {
    OtherLayout,
    LaterSession,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum History {
    Gate { steps: usize },
    Recovery,
    Refused(Roots),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Time,
    Sigterm,
    ReceiptLine,
}

struct Unserved {
    failure: Option<SoakFailure>,
    replaced: Option<SoakFailure>,
    at_loop: Option<SoakFailure>,
    served: bool,
    recovering: bool,
    withdrawn_at_loop: Option<crate::failover::serving::Cause>,
    withdrawn: Option<crate::failover::serving::Cause>,
    outcome: MetadataOutcome,
    line: String,
}

fn appear(registry: &crate::storage::gate_fixture::Control, other: Other) {
    use crate::failover::evidence::Registrant;
    match other {
        Other::Nobody => {}
        Other::Holder => another_host_holds(registry),
        Other::Registrant => registry.borrow_mut().entries.push(Registrant {
            cntlid: 11,
            holder: false,
            pair: crate::storage::gate_fixture::foreign(),
        }),
        Other::Unheld => {
            for entry in &mut registry.borrow_mut().entries {
                entry.holder = false;
            }
        }
    }
}

fn place(media: &crate::storage::device::sim::Media, roots: Roots) {
    use crate::storage::volume_fixture::root_of_unit;
    use crate::storage::{FormatId, IO_UNIT, Slot};
    match roots {
        Roots::OtherLayout => {
            let block = root_of_unit(IO_UNIT as u32, FormatId([0x43; 16]), 1, Slot::A);
            media.borrow_mut()[..IO_UNIT].copy_from_slice(&block);
        }
        Roots::LaterSession => {
            let (storage, _) = fixture();
            let arena = crate::storage::gate_fixture::arena_with(16, 8);
            let (_later, control, _) = serving(&storage, &arena, CONFIG, Vec::new());
            let written = control.shared_media();
            media.borrow_mut()[..2 * IO_UNIT].copy_from_slice(&written.borrow()[..2 * IO_UNIT]);
        }
    }
}

fn unserved(history: History, other: Other, answers: Option<usize>, stop: Stop) -> Unserved {
    use crate::failover::serving::State;
    use crate::storage::gate_fixture::{Ticking, arena_with, attach_reserving};
    let (storage, _) = fixture();
    let arena = arena_with(16, 8);
    let authority = crate::storage::ServingAuthority::fixture();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    if let History::Refused(roots) = history {
        place(&control.shared_media(), roots);
    }
    volume.set_serving_clock(Box::new(Ticking::default()));
    let reader = storage.register().unwrap();
    let tape = Tape::default();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, tape.clone());
    soak.device = Some(control.clone());
    soak.clock = Some(super::stepped::Stepped::by(NOW, 1_000));
    let (appears, steps) = match history {
        History::Gate { steps } => (0, steps),
        History::Recovery => (20, 600),
        History::Refused(_) => (usize::MAX, 600),
    };
    let (mut held, mut recovering) = (false, false);
    for step in 0..steps {
        if step == appears {
            recovering = soak.volume.authority_state() == State::Recovering;
            appear(&registry, other);
            registry.borrow_mut().budget = answers;
        }
        let _ = soak.step();
        let root = crate::storage::owner_fixture::read_tokens(&control);
        if history == History::Recovery
            && !held
            && let Some(&root) = root.first()
        {
            held = control.try_hold(root).is_ok();
        }
        if soak.failure().is_some() {
            break;
        }
    }
    assert_eq!(
        held,
        history == History::Recovery,
        "premise: the first root read is out"
    );
    if let History::Refused(_) = history {
        appear(&registry, other);
        registry.borrow_mut().budget = answers;
        let asked = registry.borrow().reports();
        for _ in 0..4096 {
            if registry.borrow().reports() > asked {
                break;
            }
            soak.poll();
        }
        assert!(
            registry.borrow().reports() > asked,
            "premise: a Report went out behind the refused roots"
        );
    }
    match stop {
        Stop::Time => {}
        Stop::Sigterm => soak.interrupt(),
        Stop::ReceiptLine => {
            tape.shut.set(true);
            soak.checkpoint();
        }
    }
    let (at_loop, served) = (soak.failure(), soak.witnesses().served);
    let before = soak.volume.authority_withdrawal();
    let (answering, device) = (Rc::clone(&registry), control.clone());
    AT_QUIESCE.set(Some(Box::new(move || {
        answering.borrow_mut().budget = None;
        for held in device.held() {
            device.release(held.token);
        }
    })));
    let ended = soak.close();
    AT_QUIESCE.take();
    let volume = match &ended.closed {
        Closed::Drained(volume) | Closed::Retained(volume) => volume,
    };
    let text = String::from_utf8(tape.lines.borrow().clone()).unwrap();
    let line = text
        .lines()
        .rev()
        .find(|line| line.contains("\"lifecycle\""));
    Unserved {
        failure: ended.failure,
        replaced: ended.replaced,
        at_loop,
        served,
        recovering,
        withdrawn_at_loop: before,
        withdrawn: volume.authority_withdrawal(),
        outcome: volume.metadata_outcome(),
        line: line.unwrap_or_default().to_owned(),
    }
}

fn conflict() -> crate::failover::serving::Cause {
    use crate::failover::serving::{Cause, Deposing};
    Cause::Status(Deposing::Conflict)
}

fn another_registrant() -> crate::failover::serving::Cause {
    use crate::failover::evidence::NotSole;
    use crate::failover::serving::{Cause, ReportTrigger};
    Cause::Report(ReportTrigger::new(NotSole::ForeignRegistrant).unwrap())
}

fn runs_again(failure: Option<SoakFailure>) {
    let failure = failure.expect("a failure");
    let act = failure.remedy(Reach::Shared);
    assert!(
        failure.reruns() && (act.contains("run again") || act.contains("run the soak again")),
        "{failure:?}: {act}"
    );
}

fn names(line: &str, failure: SoakFailure, replaced: Option<SoakFailure>) {
    let replaced = replaced.map_or(String::new(), |replaced| {
        format!(", \"replaced\": \"{replaced:?}\"")
    });
    assert!(
        line.contains(&format!("\"failure\": \"Some({failure:?})\""))
            && line.ends_with(&format!("{replaced}}}}}")),
        "the lifecycle line names {failure:?} and {replaced:?}: {line}"
    );
}

const GATE: History = History::Gate { steps: 10 };

#[test]
fn another_host_that_takes_the_reservation_while_a_run_recovers_ends_the_run_withdrawn() {
    let seen = unserved(History::Recovery, Other::Holder, None, Stop::Time);
    let refused = seen.at_loop;
    assert!(
        matches!(
            refused,
            Some(SoakFailure::Fill {
                cause: FillCause::Reservation,
                ..
            })
        ),
        "premise: the loop ended on a fill that the volume refused: {refused:?}"
    );
    assert_eq!(
        (seen.served, seen.recovering, seen.outcome),
        (false, true, MetadataOutcome::Bootstrapping),
        "premise: the run recovered behind its gate, which recorded no refusal, and never served"
    );
    assert_eq!(
        (seen.withdrawn_at_loop, seen.withdrawn),
        (Some(another_holder()), Some(another_holder())),
        "premise: a Report of the loop showed the other holder"
    );
    let withdrawn = withdrawn();
    assert_eq!((seen.failure, seen.replaced), (Some(withdrawn), refused));
    keeps_the_volume(seen.failure);
    names(&seen.line, withdrawn, refused);

    let alone = unserved(History::Recovery, Other::Nobody, None, Stop::Time);
    assert_eq!(
        (alone.served, alone.recovering, alone.withdrawn),
        (false, true, None),
        "premise: the same recovery with no other host"
    );
    assert_eq!(
        (alone.at_loop, alone.failure, alone.replaced),
        (None, Some(SoakFailure::NeverServing), None)
    );
    runs_again(alone.failure);
}

#[test]
fn a_sigterm_while_the_acquire_is_out_on_a_volume_another_host_holds_ends_the_run_withdrawn() {
    let seen = unserved(GATE, Other::Holder, Some(1), Stop::Sigterm);
    assert_eq!(
        (seen.served, seen.recovering, seen.outcome),
        (false, false, MetadataOutcome::Bootstrapping),
        "premise: the run stood at its gate, which recorded no refusal"
    );
    assert_eq!(
        (seen.at_loop, seen.withdrawn_at_loop, seen.withdrawn),
        (Some(SoakFailure::Interrupted), None, Some(conflict())),
        "premise: the SIGTERM is the first failure, and the close collected the Acquire's conflict"
    );
    let withdrawn = SoakFailure::Withdrawn { cause: conflict() };
    assert_eq!(
        (seen.failure, seen.replaced),
        (Some(withdrawn), Some(SoakFailure::Interrupted))
    );
    keeps_the_volume(seen.failure);
    names(&seen.line, withdrawn, Some(SoakFailure::Interrupted));

    let alone = unserved(GATE, Other::Nobody, Some(1), Stop::Sigterm);
    assert_eq!(
        (alone.served, alone.withdrawn),
        (false, None),
        "premise: the same Acquire, out to the close, on a volume no other host holds"
    );
    assert_eq!(
        (alone.failure, alone.replaced),
        (Some(SoakFailure::Interrupted), None)
    );
    runs_again(alone.failure);
}

#[test]
fn a_run_whose_time_ends_while_the_gate_s_report_is_out_beside_another_registrant_ends_withdrawn() {
    let seen = unserved(GATE, Other::Registrant, Some(2), Stop::Time);
    assert_eq!(
        (seen.served, seen.recovering, seen.outcome),
        (false, false, MetadataOutcome::Bootstrapping),
        "premise: the run stood at its gate, which recorded no refusal"
    );
    assert_eq!(
        (seen.at_loop, seen.withdrawn_at_loop, seen.withdrawn),
        (None, None, Some(another_registrant())),
        "premise: the loop ended with no failure, and the close collected the Report"
    );
    let withdrawn = SoakFailure::Withdrawn {
        cause: another_registrant(),
    };
    assert_eq!((seen.failure, seen.replaced), (Some(withdrawn), None));
    keeps_the_volume(seen.failure);
    names(&seen.line, withdrawn, None);

    let alone = unserved(GATE, Other::Nobody, Some(2), Stop::Time);
    assert_eq!(
        (alone.served, alone.withdrawn),
        (false, None),
        "premise: the same Report, out to the close, beside no other registrant"
    );
    assert_eq!(
        (alone.failure, alone.replaced),
        (Some(SoakFailure::NeverServing), None)
    );
    runs_again(alone.failure);
}

fn refused_roots_beside_another_holder(roots: Roots, outcome: MetadataOutcome, step: &str) {
    let refused = SoakFailure::Metadata { outcome };
    let history = History::Refused(roots);
    let seen = unserved(history, Other::Holder, Some(0), Stop::Time);
    assert_eq!(
        (seen.served, seen.at_loop, seen.outcome),
        (false, Some(refused), outcome),
        "premise: the gate passed and the bootstrap refused the roots in the loop"
    );
    assert_eq!(
        (seen.withdrawn_at_loop, seen.withdrawn),
        (None, Some(another_holder())),
        "premise: the close collected the Report that shows the other holder"
    );
    let withdrawn = withdrawn();
    assert_eq!(
        (seen.failure, seen.replaced),
        (Some(withdrawn), Some(refused))
    );
    keeps_the_volume(seen.failure);
    names(&seen.line, withdrawn, Some(refused));

    let alone = unserved(history, Other::Nobody, Some(0), Stop::Time);
    assert_eq!(
        (alone.served, alone.at_loop, alone.withdrawn),
        (false, Some(refused), None),
        "premise: the same refusal and the same Report with no other host"
    );
    assert_eq!((alone.failure, alone.replaced), (Some(refused), None));
    let act = refused.remedy(Reach::Shared);
    assert!(!refused.reruns() && act.contains(step), "{act}");
    names(&alone.line, refused, None);
}

#[test]
fn another_host_that_takes_the_reservation_behind_roots_of_another_layout_ends_the_run_withdrawn() {
    refused_roots_beside_another_holder(
        Roots::OtherLayout,
        MetadataOutcome::FormatMismatch,
        "Zeroing the root area",
    );
}

#[test]
fn another_host_that_takes_the_reservation_behind_roots_of_a_later_session_ends_the_run_withdrawn()
{
    refused_roots_beside_another_holder(
        Roots::LaterSession,
        MetadataOutcome::StaleSession,
        "restore whole, into an absent soak-store, the copy of this soak-store made behind the last run that opened the volume",
    );
}

fn keyless(failure: Option<SoakFailure>) -> Option<SoakFailure> {
    failure.map(|failure| match failure {
        SoakFailure::Fill { cause, .. } => SoakFailure::Fill { key: 0, cause },
        other => other,
    })
}

#[test]
fn a_run_that_never_served_names_another_run_only_where_no_withdrawal_and_no_gate_refusal_stands() {
    use crate::failover::serving::Cause;
    use crate::storage::{GateRefusal, GateStep};
    let full = ReceiptError::of(&std::io::Error::from_raw_os_error(libc::ENOSPC));
    let unwritten = |withdrawn| SoakFailure::Receipt {
        error: full,
        withdrawn,
    };
    let refused_at_the_gate = |refusal| SoakFailure::Metadata {
        outcome: MetadataOutcome::Unfenced(refusal),
    };
    let withdrawn = |cause| SoakFailure::Withdrawn { cause };
    let refused_fill = SoakFailure::Fill {
        key: 0,
        cause: FillCause::Reservation,
    };
    let first_step = History::Gate { steps: 1 };
    let (time, sigterm, line) = (Stop::Time, Stop::Sigterm, Stop::ReceiptLine);
    let rows = [
        (
            "a gate whose Report lists another registrant",
            (GATE, Other::Registrant, None, time),
            (refused_at_the_gate(GateRefusal::ForeignRegistrant), None),
            (true, true),
        ),
        (
            "a gate whose Acquire another holder refuses",
            (GATE, Other::Holder, None, time),
            (
                refused_at_the_gate(GateRefusal::CommandFailed(GateStep::Acquire)),
                None,
            ),
            (true, true),
        ),
        (
            "a stop at the first step",
            (first_step, Other::Nobody, None, sigterm),
            (SoakFailure::Interrupted, None),
            (false, false),
        ),
        (
            "a stop at the first step on a volume another host holds",
            (first_step, Other::Holder, None, sigterm),
            (withdrawn(conflict()), Some(SoakFailure::Interrupted)),
            (true, true),
        ),
        (
            "a reservation that no pair holds while the run recovers",
            (History::Recovery, Other::Unheld, None, time),
            (withdrawn(Cause::Unheld), Some(refused_fill)),
            (true, true),
        ),
        (
            "reservation answers that stop while the run recovers",
            (History::Recovery, Other::Nobody, Some(0), time),
            (SoakFailure::NeverServing, None),
            (false, false),
        ),
        (
            "a receipt line that fails while the Acquire is out on a volume another host holds",
            (GATE, Other::Holder, Some(1), line),
            (unwritten(Some(conflict())), None),
            (true, true),
        ),
        (
            "a receipt line that fails while the Acquire is out on a volume no other host holds",
            (GATE, Other::Nobody, Some(1), line),
            (unwritten(None), None),
            (false, false),
        ),
    ];
    for (end, (history, other, answers, stop), (failure, replaced), (withdrew, keeps)) in rows {
        let seen = unserved(history, other, answers, stop);
        assert!(!seen.served, "premise of {end}: the run never served");
        assert_eq!(
            seen.withdrawn.is_some(),
            withdrew,
            "premise of {end}: the authority's withdrawal at the run's end is {:?}",
            seen.withdrawn
        );
        assert_eq!(
            (seen.failure, keyless(seen.replaced)),
            (Some(failure), replaced),
            "{end}"
        );
        if stop != Stop::ReceiptLine {
            names(&seen.line, seen.failure.unwrap(), seen.replaced);
        }
        match keeps {
            true => keeps_the_volume(seen.failure),
            false => runs_again(seen.failure),
        }
    }
}
