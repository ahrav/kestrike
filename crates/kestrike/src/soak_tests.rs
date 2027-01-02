use std::num::NonZeroU8;
use std::time::Duration;

use crate::soak::{
    Closed, Ended, FillCause, Inconclusive, ReceiptError, Soak, SoakConfig, SoakFailure, content,
    key,
};
use crate::storage::owner_fixture::{
    Device, QuiesceMode, SESSION, SimControl, SimDisk, TestPlatform, arena_on,
    heap_storage_limited_on, heap_storage_on, last_read, poison_maintenance, poison_shard,
    read_tokens, set_clock, write_tokens,
};
use crate::storage::{
    BeginError, BufferArena, Disk, InvalidateError, LookupError, ReadRefusal, RefusalReason,
    Storage, SubmitRefusal, WorkBudget,
};

const CONFIG: SoakConfig = SoakConfig {
    seed: 0x5EED,
    keys: NonZeroU8::new(16).unwrap(),
    body_cap: 40_000,
    capacity: 8,
    pressure: 2,
    cut_every: 8,
    patience: Duration::from_secs(10),
};

type SimSoak<'s, 'a> = Soak<'s, 'a, TestPlatform, SimDisk, Vec<u8>>;

fn soak<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    config: SoakConfig,
) -> (SimSoak<'s, 'a>, SimControl) {
    let _run = crate::storage::device::sim::Run::hold(config.seed);
    let Device { volume, control } = Device::new(storage, arena);
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, config, Vec::new());
    soak.device = Some(control.clone());
    (soak, control)
}

fn fixture() -> (Storage<TestPlatform>, BufferArena<TestPlatform>) {
    (
        heap_storage_on(512 << 10, 64 << 10),
        arena_on(TestPlatform::heap(4096), 16, 8),
    )
}

/// The payload's first byte, past the fixture's metadata prefix.
const PAYLOAD_START: u64 = crate::storage::TEST_METADATA_UNITS * crate::storage::IO_UNIT as u64;

fn lines(receipt: &[u8]) -> Vec<String> {
    let text = String::from_utf8(receipt.to_vec()).unwrap();
    for line in text.lines() {
        assert!(
            line.starts_with("{\"envelope\": {\"version\": 1, \"section\": \"soak\"}"),
            "{line}"
        );
    }
    text.lines().map(str::to_owned).collect()
}

fn run(soak: &mut SimSoak<'_, '_>, steps: usize) -> usize {
    let mut most = 0;
    for _ in 0..steps {
        let _ = soak.step();
        most = most.max(soak.unsettled());
        assert!(
            soak.unsettled() <= CONFIG.capacity,
            "the ledger stays bounded"
        );
        assert_eq!(soak.failure(), None);
    }
    most
}

pub(crate) fn hold_a_read<D: Disk>(
    soak: &mut Soak<'_, '_, TestPlatform, D, Vec<u8>>,
    control: &SimControl,
) -> crate::storage::CommandToken {
    for _ in 0..10_000 {
        let before = last_read(control);
        let _ = soak.step();
        if let Some(token) = last_read(control).filter(|token| Some(*token) != before)
            && control.try_hold(token).is_ok()
        {
            return token;
        }
    }
    panic!("the soak issued no read to hold");
}

fn lifecycle<D: Disk>(ended: &Ended<'_, '_, TestPlatform, D, Vec<u8>>) -> String {
    lines(&ended.receipt).last().unwrap().clone()
}

/// A soak attached to a volume whose root slots both decode invalid formats it, takes each `Bootstrapping` refusal it meets while slot B's RESET write is held as a transient one, and fills once both RESET roots persist.
#[test]
fn a_soak_formats_its_disposable_volume_and_retries_fills_through_the_bootstrap() {
    let (storage, arena) = fixture();
    let (disk, control) = crate::storage::owner_fixture::device_with(7, 16384);
    let volume = crate::storage::Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        crate::storage::ServingAuthority::fixture(),
        crate::storage::owner_fixture::DEPTH,
        crate::storage::owner_fixture::TICK,
        &mut crate::storage::EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    assert_eq!(
        soak.metadata_outcome(),
        crate::storage::MetadataOutcome::Bootstrapping
    );
    // Slot B's RESET write is held, so every fill the soak draws meanwhile meets `Bootstrapping`.
    let mut held = None;
    for _ in 0..100 {
        let _ = soak.step();
        assert_eq!(soak.failure(), None);
        if held.is_none()
            && let Some(token) = write_tokens(&control).get(1).copied()
        {
            control.hold(token);
            held = Some(token);
        }
    }
    let held = held.expect("slot B's RESET write");
    assert_eq!(
        soak.metadata_outcome(),
        crate::storage::MetadataOutcome::Bootstrapping
    );
    assert_eq!(
        crate::storage::owner_fixture::writes(&control),
        2,
        "no fill wrote during the bootstrap"
    );
    control.release(held);
    run(&mut soak, 200);
    assert_eq!(
        soak.metadata_outcome(),
        crate::storage::MetadataOutcome::Open
    );
    assert!(
        crate::storage::owner_fixture::writes(&control) > 2,
        "fills wrote past the two RESET roots"
    );
}

/// A metadata write whose retries exhaust fails the soak in the step whose poll applied the last `Failed` terminal, so a run that ends on that step reports `MetadataFailed` as its first recorded failure.
#[test]
fn a_soak_fails_in_the_step_whose_poll_recorded_metadata_failed() {
    let (storage, arena) = fixture();
    let (disk, control) = crate::storage::owner_fixture::device_with(7, 16384);
    let authority = crate::storage::ServingAuthority::fixture();
    let tenure = authority.session().get();
    let volume = crate::storage::Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        crate::storage::owner_fixture::DEPTH,
        crate::storage::owner_fixture::TICK,
        &mut crate::storage::EngineBudget::new(1 << 24),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    let mut faulted = 0;
    for _ in 0..100 {
        let _ = soak.step();
        for token in write_tokens(&control).into_iter().skip(faulted) {
            control.fault(
                token,
                crate::storage::owner_fixture::Fault::Status(crate::storage::DeviceStatus::Kernel(
                    -5,
                )),
            );
            faulted += 1;
        }
        if soak.metadata_outcome() == crate::storage::MetadataOutcome::MetadataFailed {
            assert_eq!(
                soak.failure(),
                Some(SoakFailure::Metadata {
                    outcome: crate::storage::MetadataOutcome::MetadataFailed
                }),
                "the step that applied the failing terminal records it"
            );
            assert!(!soak.witnesses().served, "the bootstrap never served");
            let ended = soak.close();
            assert_eq!(
                ended.failure,
                Some(SoakFailure::Metadata {
                    outcome: crate::storage::MetadataOutcome::MetadataFailed
                }),
                "a bootstrap failure stands through a never-serving close"
            );
            let line = lifecycle(&ended);
            assert!(line.contains("MetadataFailed"), "{line}");
            assert!(line.contains("\"session\": 0,"), "{line}");
            assert!(
                line.contains(&format!("\"tenure_session\": {tenure},")),
                "the refused bootstrap's receipt names the session it held: {line}"
            );
            return;
        }
    }
    panic!("the faulted RESET writes never exhausted their retries");
}

#[test]
fn a_metadata_write_the_volume_writes_again_is_counted_in_the_lifecycle_line_of_a_run_that_passes()
{
    use crate::storage::owner_fixture::Fault;
    for retried in [false, true] {
        let (storage, arena) = fixture();
        let (disk, control) = crate::storage::owner_fixture::device_with(7, 16384);
        let volume = crate::storage::Volume::attach(
            &storage,
            &arena,
            disk,
            crate::storage::portable::scripted::ScriptedClock::trusted(),
            crate::storage::ServingAuthority::fixture(),
            crate::storage::owner_fixture::DEPTH,
            crate::storage::owner_fixture::TICK,
            &mut crate::storage::EngineBudget::new(1 << 24),
        )
        .map_err(|(error, _)| error)
        .expect("attach");
        let reader = storage.register().unwrap();
        let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
        soak.device = Some(control.clone());
        let mut faulted = false;
        for _ in 0..300 {
            let _ = soak.step();
            if retried
                && !faulted
                && let Some(token) = write_tokens(&control).first().copied()
            {
                let failed = crate::storage::DeviceStatus::Kernel(-5);
                control.fault(token, Fault::Status(failed));
                faulted = true;
            }
            assert_eq!(soak.failure(), None, "retried={retried}");
        }
        assert_eq!(
            (soak.metadata_outcome(), faulted),
            (crate::storage::MetadataOutcome::Open, retried),
            "premise: the volume opened, behind one failed RESET write where the case fails one"
        );
        for _ in 0..2_000 {
            if soak.unsettled() == 0 {
                break;
            }
            soak.poll();
        }
        let ended = soak.close();
        let line = lifecycle(&ended);
        assert_eq!(ended.failure, None, "retried={retried}: {line}");
        assert!(
            line.contains(&format!("\"metadata_failed\": {}", u8::from(retried))),
            "retried={retried}: the line counts the metadata commands that ended failed: {line}"
        );
    }
}

#[test]
fn a_soak_whose_authority_never_serves_ends_never_serving() {
    use crate::storage::gate_fixture::{arena_with, attach_reserving};
    let (storage, _) = fixture();
    let arena = arena_with(16, 8);
    let (volume, control, _registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture_standby(),
    );
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    for _ in 0..16 {
        let _ = soak.step();
        soak.poll();
        assert_eq!(soak.failure(), None);
    }
    let ended = soak.close();
    assert_eq!(ended.failure, Some(SoakFailure::NeverServing));
    assert!(
        lines(&ended.receipt)
            .last()
            .is_some_and(|line| line.contains("NeverServing")),
        "the lifecycle line names the failure"
    );
}

#[test]
fn a_serving_soak_whose_report_shows_another_host_s_registration_fails_withdrawn_with_the_cause() {
    use crate::failover::evidence::{NotSole, Registrant};
    use crate::failover::serving::{Cause, ReportTrigger};
    use crate::storage::gate_fixture::{Ticking, arena_with, attach_reserving, foreign};
    let (storage, _) = fixture();
    let arena = arena_with(16, 8);
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    volume.set_serving_clock(Box::new(Ticking::default()));
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
    soak.device = Some(control.clone());
    for _ in 0..512 {
        let _ = soak.step();
        if soak.witnesses().served {
            break;
        }
    }
    assert!(soak.witnesses().served, "premise: the soak serves");
    for _ in 0..64 {
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), None, "premise: no failure while it serves");
    registry.borrow_mut().entries.push(Registrant {
        cntlid: 11,
        holder: false,
        pair: foreign(),
    });
    for _ in 0..512 {
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    let trigger = ReportTrigger::new(NotSole::ForeignRegistrant).unwrap();
    let withdrawn = Some(SoakFailure::Withdrawn {
        cause: Cause::Report(trigger),
    });
    assert_eq!(soak.failure(), withdrawn);
    let ended = soak.close();
    assert_eq!(ended.failure, withdrawn, "the close keeps it");
    let line = lines(&ended.receipt).last().unwrap().clone();
    assert!(
        line.contains("Withdrawn { cause: Report(ReportTrigger(ForeignRegistrant)) }"),
        "{line}"
    );
}

#[test]
fn a_report_that_withdraws_the_authority_behind_the_read_back_fails_the_close_withdrawn() {
    use crate::failover::evidence::{NotSole, Registrant};
    use crate::failover::serving::{Cause, ReportTrigger};
    use crate::storage::gate_fixture::{Ticking, arena_with, attach_reserving, foreign};
    let (storage, _) = fixture();
    let arena = arena_with(16, 8);
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    volume.set_serving_clock(Box::new(Ticking::default()));
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, UNTIMED, Vec::new());
    soak.device = Some(control.clone());
    for _ in 0..512 {
        let _ = soak.step();
        if soak.witnesses().served {
            break;
        }
    }
    assert!(soak.witnesses().served, "premise: the soak serves");
    for _ in 0..64 {
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), None, "premise: no failure while it serves");
    let registers = |others: &crate::storage::gate_fixture::Control| {
        others.borrow_mut().entries.push(Registrant {
            cntlid: 11,
            holder: false,
            pair: foreign(),
        });
    };
    let waited = pend_until_a_report(&registry, registers, || {});
    let ended = soak.close();
    crate::soak::AT_FLUSH.take();
    assert!(
        waited.delivered.get() && waited.pending.get() > 0,
        "premise: the other host registered behind the read-back, at the first flush of the close's cut, \
         and the cut waited until the driver delivered a Report: {waited:?}"
    );
    let trigger = ReportTrigger::new(NotSole::ForeignRegistrant).unwrap();
    assert_eq!(
        ended.failure,
        Some(SoakFailure::Withdrawn {
            cause: Cause::Report(trigger),
        }),
        "{}",
        lines(&ended.receipt).last().unwrap()
    );
}

pub(crate) type ReservingSoak<'s, 'a, W> =
    Soak<'s, 'a, TestPlatform, crate::storage::gate_fixture::Reserving, W>;

/// `UNTIMED` gives each wait of the soak a patience of `Duration::MAX`, so an event of the case's doubles ends
/// the wait.
const UNTIMED: SoakConfig = SoakConfig {
    patience: Duration::MAX,
    ..CONFIG
};

/// The hook of [`pend_until_a_report`] panics at its `REPORT_POLLS`th pending flush.
const REPORT_POLLS: u32 = 4_096;

#[derive(Debug, Default)]
struct Waited {
    pending: std::cell::Cell<u32>,
    delivered: std::cell::Cell<bool>,
}

fn pend_until_a_report(
    registry: &crate::storage::gate_fixture::Control,
    change: impl FnOnce(&crate::storage::gate_fixture::Control) + 'static,
    delivered: impl FnOnce() + 'static,
) -> std::rc::Rc<Waited> {
    use std::rc::Rc;
    let waited = Rc::new(Waited::default());
    let (seen, table) = (Rc::clone(&waited), Rc::clone(registry));
    let (mut change, mut delivered) = (Some(change), Some(delivered));
    let mut logged = 0;
    crate::soak::AT_FLUSH.set(Some(Box::new(move || {
        if let Some(change) = change.take() {
            change(&table);
            let mut table = table.borrow_mut();
            table.budget = Some(1);
            logged = table.log.len().saturating_sub(1);
        }
        if let Some(delivered) = delivered.take_if(|_| table.borrow().budget == Some(0)) {
            let since = table.borrow().log[logged..].to_vec();
            assert!(
                since.iter().all(|command| command.is_report()),
                "premise: the driver's answer behind the change is a Report's: {since:?}"
            );
            table.borrow_mut().budget = None;
            seen.delivered.set(true);
            delivered();
        }
        if seen.delivered.get() {
            return false;
        }
        seen.pending.set(seen.pending.get() + 1);
        assert!(
            seen.pending.get() < REPORT_POLLS,
            "premise: the driver delivers a Report within {REPORT_POLLS} polls of the change"
        );
        true
    })));
    waited
}

pub(crate) fn serving<'s, 'a, W: std::io::Write>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    config: SoakConfig,
    receipt: W,
) -> (
    ReservingSoak<'s, 'a, W>,
    SimControl,
    crate::storage::gate_fixture::Control,
) {
    use crate::storage::gate_fixture::{Ticking, attach_reserving};
    let (mut volume, control, registry) =
        attach_reserving(storage, arena, crate::storage::ServingAuthority::fixture());
    volume.set_serving_clock(Box::new(Ticking::default()));
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(storage, volume, reader, config, receipt);
    soak.clock = Some(crate::soak::stepped::Stepped::by(0, 1));
    soak.device = Some(control.clone());
    for _ in 0..512 {
        let _ = soak.step();
        if soak.witnesses().served {
            break;
        }
    }
    assert!(soak.witnesses().served, "premise: the soak serves");
    for _ in 0..64 {
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), None, "premise: no failure while it serves");
    (soak, control, registry)
}

pub(crate) fn leave_a_report_out<W: std::io::Write>(
    soak: &mut ReservingSoak<'_, '_, W>,
    registry: &crate::storage::gate_fixture::Control,
) {
    registry.borrow_mut().budget = Some(1);
    for _ in 0..4096 {
        if registry.borrow().budget == Some(0) {
            break;
        }
        let _ = soak.step();
    }
    assert_eq!(
        registry.borrow().budget,
        Some(0),
        "premise: the driver delivered its last reservation answer"
    );
    let asked = registry.borrow().reports();
    for _ in 0..4096 {
        if registry.borrow().reports() > asked {
            break;
        }
        let _ = soak.step();
    }
    assert!(
        registry.borrow().reports() > asked,
        "premise: a Report is pending at the driver"
    );
    assert_eq!(
        soak.failure(),
        None,
        "premise: no failure with the Report pending"
    );
}

pub(crate) fn another_host_holds(registry: &crate::storage::gate_fixture::Control) {
    use crate::failover::evidence::Registrant;
    let mut registry = registry.borrow_mut();
    for entry in &mut registry.entries {
        entry.holder = false;
    }
    registry.entries.push(Registrant {
        cntlid: 11,
        holder: true,
        pair: crate::storage::gate_fixture::foreign(),
    });
}

pub(crate) fn answer_from_the_quiesce(
    registry: &crate::storage::gate_fixture::Control,
) -> std::rc::Rc<std::cell::Cell<u32>> {
    use std::cell::Cell;
    use std::rc::Rc;
    let turns = Rc::new(Cell::new(0_u32));
    let (seen, answers) = (Rc::clone(&turns), Rc::clone(registry));
    crate::soak::AT_QUIESCE.set(Some(Box::new(move || {
        answers.borrow_mut().budget = None;
        seen.set(seen.get() + 1);
    })));
    turns
}

pub(crate) fn another_holder() -> crate::failover::serving::Cause {
    use crate::failover::evidence::NotSole;
    use crate::failover::serving::{Cause, ReportTrigger};
    Cause::Report(ReportTrigger::new(NotSole::ForeignHolder).unwrap())
}

fn withdrawn_by_another_holder() -> Option<SoakFailure> {
    Some(SoakFailure::Withdrawn {
        cause: another_holder(),
    })
}

#[test]
fn a_report_the_quiesce_is_the_first_to_pick_that_shows_another_holder_fails_the_close_withdrawn() {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, _control, registry) = serving(&storage, &arena, CONFIG, Vec::new());
    leave_a_report_out(&mut soak, &registry);
    another_host_holds(&registry);
    let turns = answer_from_the_quiesce(&registry);
    let ended = soak.close();
    crate::soak::AT_QUIESCE.take();
    assert!(turns.get() > 0, "premise: the quiesce took a turn");
    let line = lifecycle(&ended);
    assert_eq!(ended.failure, withdrawn_by_another_holder(), "{line}");
    assert!(
        line.contains("Withdrawn { cause: Report(ReportTrigger(ForeignHolder)) }"),
        "{line}"
    );
}

#[test]
fn a_report_the_device_s_stop_ends_with_no_answer_leaves_the_close_with_no_failure() {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control, registry) = serving(&storage, &arena, CONFIG, Vec::new());
    leave_a_report_out(&mut soak, &registry);
    another_host_holds(&registry);
    control.set_quiesce(QuiesceMode::Reset);
    let ended = soak.close();
    let line = lifecycle(&ended);
    assert_eq!(ended.failure, None, "{line}");
    assert!(matches!(ended.closed, Closed::Drained(_)), "{line}");
}

#[test]
fn a_report_answered_in_the_turn_of_the_device_s_stop_that_shows_another_holder_fails_the_close_withdrawn()
 {
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, control, registry) = serving(&storage, &arena, CONFIG, Vec::new());
    hold_a_read(&mut soak, &control);
    leave_a_report_out(&mut soak, &registry);
    another_host_holds(&registry);
    control.set_quiesce(QuiesceMode::Reset);
    let turns = answer_from_the_quiesce(&registry);
    let ended = soak.close();
    crate::soak::AT_QUIESCE.take();
    assert_eq!(
        turns.get(),
        1,
        "premise: the quiesce ended in its first turn, at the device's stop"
    );
    let line = lifecycle(&ended);
    assert_eq!(ended.failure, withdrawn_by_another_holder(), "{line}");
}

#[test]
fn a_report_answered_behind_a_first_quiesce_that_reads_pending_and_shows_another_holder_fails_the_close_withdrawn()
 {
    use std::cell::Cell;
    use std::rc::Rc;
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let (mut soak, _control, registry) = serving(&storage, &arena, CONFIG, Vec::new());
    leave_a_report_out(&mut soak, &registry);
    another_host_holds(&registry);
    let turns = Rc::new(Cell::new(0_u32));
    let out_at_first = Rc::new(Cell::new(false));
    let (seen, out, answers) = (
        Rc::clone(&turns),
        Rc::clone(&out_at_first),
        Rc::clone(&registry),
    );
    crate::soak::AT_QUIESCE.set(Some(Box::new(move || {
        match seen.get() {
            0 => out.set(answers.borrow().budget == Some(0)),
            _ => answers.borrow_mut().budget = None,
        }
        seen.set(seen.get() + 1);
    })));
    let ended = soak.close();
    crate::soak::AT_QUIESCE.take();
    assert!(
        out_at_first.get(),
        "premise: the driver held the Report's answer through the first quiesce"
    );
    assert!(
        turns.get() > 1,
        "premise: the first quiesce read Pending, so the close took a second turn: {}",
        turns.get()
    );
    let line = lifecycle(&ended);
    assert_eq!(ended.failure, withdrawn_by_another_holder(), "{line}");
    assert!(matches!(ended.closed, Closed::Drained(_)), "{line}");
}

fn unwritten_beside(withdrawn: Option<crate::failover::serving::Cause>) -> Option<SoakFailure> {
    let error = ReceiptError::of(&std::io::Error::from_raw_os_error(libc::ENOSPC));
    Some(SoakFailure::Receipt { error, withdrawn })
}

pub(crate) fn printed(failure: Option<SoakFailure>) -> String {
    let reach = crate::failover::records::Reach::Shared;
    let failure = failure.map(|failure| (failure, reach, None));
    let (status, lines) =
        crate::soak::soak_status(Ok(failure), std::path::Path::new("/receipts/soak"));
    assert_eq!(status, 1);
    lines.expect("a failure prints its lines")
}

const UNWRITTEN_BESIDE_ANOTHER_HOLDER: &str = "kestrike-soak: Receipt { error: No space left on device (os error 28), withdrawn: Some(Report(ReportTrigger(ForeignHolder))) }\n\
     kestrike-soak: cause: a line of the receipt did not reach its file: No space left on device (os error 28), and the volume's serving authority withdrew with cause Report(ReportTrigger(ForeignHolder))\n\
     kestrike-soak: remedy: keep the receipt, the file of its name with .partial behind it where one stands, and the volume as they stand until someone has read them: start no run, release, bind or zeroing on this volume, and escalate with this failure's lines and both files. A partial file that this run made holds this run's lines, and the receipt's name then holds what stood before the run. A next run that concludes at the same receipt path replaces the receipt\n\
     kestrike-soak: the receipt \"/receipts/soak\" is not confirmed as this run's whole receipt. The lines this run wrote stand in the file of its name with .partial behind it where that file stands. A receipt that took its lines in place, or whose rename had begun, holds them itself";

#[test]
fn a_receipt_line_that_fails_behind_a_withdrawal_in_its_wait_names_the_withdrawal_and_keeps_the_volume()
 {
    use std::cell::Cell;
    use std::rc::Rc;
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let shut = Rc::new(Cell::new(false));
    let (mut soak, _control, registry) = serving(&storage, &arena, UNTIMED, Shut(Rc::clone(&shut)));
    let waited = pend_until_a_report(&registry, another_host_holds, move || shut.set(true));
    soak.checkpoint();
    crate::soak::AT_FLUSH.take();
    assert!(
        waited.delivered.get() && waited.pending.get() > 0,
        "premise: the line's flush was pending until the driver delivered a Report behind the other host's \
         hold, and the receipt was shut there: {waited:?}"
    );
    assert_eq!(soak.failure(), unwritten_beside(Some(another_holder())));
    assert_eq!(printed(soak.failure()), UNWRITTEN_BESIDE_ANOTHER_HOLDER);
}

pub(crate) struct Shut(pub(crate) std::rc::Rc<std::cell::Cell<bool>>);

impl std::io::Write for Shut {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self.0.get() {
            true => Err(std::io::Error::from_raw_os_error(libc::ENOSPC)),
            false => Ok(bytes.len()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self.0.get() {
            true => Err(std::io::Error::from_raw_os_error(libc::ENOSPC)),
            false => Ok(()),
        }
    }
}

#[test]
fn a_withdrawal_the_close_reads_behind_a_failed_receipt_line_joins_it_and_keeps_the_volume() {
    use std::cell::Cell;
    use std::rc::Rc;
    let (storage, _) = fixture();
    let arena = crate::storage::gate_fixture::arena_with(16, 8);
    let shut = Rc::new(Cell::new(false));
    let (mut soak, _control, registry) = serving(&storage, &arena, CONFIG, Shut(Rc::clone(&shut)));
    leave_a_report_out(&mut soak, &registry);
    shut.set(true);
    soak.checkpoint();
    assert_eq!(
        soak.failure(),
        unwritten_beside(None),
        "premise: the cut's line failed with no withdrawal"
    );
    another_host_holds(&registry);
    let turns = answer_from_the_quiesce(&registry);
    let ended = soak.close();
    crate::soak::AT_QUIESCE.take();
    assert!(turns.get() > 0, "premise: the quiesce took a turn");
    assert_eq!(ended.failure, unwritten_beside(Some(another_holder())));
    assert_eq!(printed(ended.failure), UNWRITTEN_BESIDE_ANOTHER_HOLDER);
}

#[test]
fn a_key_with_no_read_at_the_read_back_s_expiry_poll_ends_the_run_inconclusive_behind_a_credited_key()
 {
    use std::cell::Cell;
    use std::rc::Rc;
    let (storage, arena) = fixture();
    let patience = Duration::from_millis(200);
    let config = SoakConfig {
        patience,
        body_cap: 1,
        capacity: 1,
        pressure: 0,
        ..CONFIG
    };
    let (mut soak, control) = soak(&storage, &arena, config);
    filled_alone(&mut soak, 0);
    filled_alone(&mut soak, 1);
    assert!(soak.witnesses().served, "premise: the volume served");
    let before = read_tokens(&control).len();
    let held = Rc::new(Cell::new(None));
    let (holds, device) = (Rc::clone(&held), control.clone());
    crate::soak::AT_READ_BACK.set(Some(Box::new(move || {
        if holds.get().is_none() {
            let token = last_read(&device).expect("premise: the read-back submitted its read");
            device
                .try_hold(token)
                .expect("premise: the read is at the device");
            holds.set(Some(token));
        }
    })));
    let released = Rc::new(Cell::new(false));
    let (holds, frees, device) = (Rc::clone(&held), Rc::clone(&released), control.clone());
    crate::soak::AT_EXPIRY.set(Some(Box::new(move |head| {
        if let (true, Some(token), false) = (head, holds.get(), frees.get()) {
            device.release(token);
            std::thread::sleep(patience);
            frees.set(true);
        }
    })));
    let ended = soak.close();
    crate::soak::AT_READ_BACK.take();
    crate::soak::AT_EXPIRY.take();
    let line = lifecycle(&ended);
    assert!(
        released.get(),
        "premise: the device released the first key's read at a pass's head and the patience passed there: {line}"
    );
    assert_eq!(
        (read_tokens(&control).len() - before, ended.failure),
        (1, Some(SoakFailure::Inconclusive)),
        "(the reads the close submitted with a ledger of one entry, its failure): {line}"
    );
}

#[test]
fn a_read_back_read_the_device_queue_refuses_at_every_submit_ends_stalled_and_the_close_drains() {
    use crate::storage::Operation;
    let (storage, arena) = fixture();
    let patience = Duration::from_millis(200);
    let config = SoakConfig {
        patience,
        body_cap: 1,
        ..CONFIG
    };
    let (mut soak, control) = soak(&storage, &arena, config);
    filled_alone(&mut soak, 0);
    assert!(soak.witnesses().served, "premise: the volume served");
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    let device = control.clone();
    let refuse = move || while device.try_refuse_next(full).is_ok() {};
    refuse();
    crate::soak::AT_READ_BACK.set(Some(Box::new(refuse)));
    let before = control.accepted(Operation::Read);
    let ended = soak.close();
    crate::soak::AT_READ_BACK.take();
    let line = lifecycle(&ended);
    assert_eq!(
        control.accepted(Operation::Read) - before,
        0,
        "premise: the device took no read command: {line}"
    );
    assert!(
        matches!(ended.failure, Some(SoakFailure::Stalled { .. })),
        "{line}"
    );
    assert!(matches!(ended.closed, Closed::Drained(_)), "{line}");
}

fn held(storage: &Storage<TestPlatform>) -> Vec<u8> {
    let mut reader = storage.register().unwrap();
    let mut found = |n: u8| {
        let lease = reader.lookup(&key(n), 4, &mut WorkBudget::new(1 << 16));
        lease.is_ok()
    };
    (0..CONFIG.keys.get()).filter(|&n| found(n)).collect()
}

#[test]
fn the_close_reads_each_published_key_back_once_and_a_run_with_no_fault_drains_with_no_failure() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let held = held(&storage);
    assert!(held.len() > 1, "premise: the soak holds records: {held:?}");
    soak.checkpoint();
    let cuts = soak.windows();
    let ended = soak.close();
    assert_eq!(ended.failure, None, "{}", lifecycle(&ended));
    assert!(matches!(ended.closed, Closed::Drained(_)));
    let lines = lines(&ended.receipt);
    let [.., cut, _lifecycle] = lines.as_slice() else {
        panic!("the close's cut and the lifecycle line: {lines:?}");
    };
    assert!(
        cut.contains(&format!("\"cut\": {cuts}, \"settled\": {}, ", held.len())),
        "the close cuts one window, which settles one read for each of the keys {held:?} and nothing else: {cut}"
    );
}

#[test]
fn a_fill_whose_write_the_device_changed_under_a_reported_success_fails_the_close_s_read_back() {
    use crate::storage::ReadStatus;
    use crate::storage::owner_fixture::{Fault, writes_from};
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let unpublished =
        |soak: &SimSoak<'_, '_>| (0..CONFIG.keys.get()).find(|&n| !soak.is_published(n));
    let healing = unpublished(&soak).expect("premise: a key with no publication");
    soak.fill(healing).unwrap();
    for _ in 0..2_000 {
        if soak.is_published(healing) && soak.unsettled() == 0 {
            break;
        }
        soak.poll();
    }
    assert!(
        soak.is_published(healing) && soak.unsettled() == 0,
        "premise: a fill ahead of the last heals a pressure the run left, and its read settles"
    );
    let n = unpublished(&soak).expect("premise: a second key with no publication");
    let mut seen: std::collections::HashSet<_> =
        writes_from(&control, PAYLOAD_START).into_iter().collect();
    soak.fill(n).unwrap();
    let mut changed = 0;
    for _ in 0..2_000 {
        if soak.is_published(n) {
            break;
        }
        soak.poll();
        for token in writes_from(&control, PAYLOAD_START) {
            if seen.insert(token) {
                control.fault(token, Fault::CorruptSuccess);
                changed += 1;
            }
        }
    }
    assert!(
        soak.is_published(n) && changed > 0,
        "premise: the last fill published behind {changed} changed writes"
    );
    assert_eq!(
        (soak.unsettled(), soak.failure()),
        (0, None),
        "premise: the run read nothing of the last fill and recorded no failure"
    );
    let ended = soak.close();
    assert!(
        matches!(
            ended.failure,
            Some(SoakFailure::Read {
                key,
                status: ReadStatus::HeaderMismatch(_)
            }) if key == n
        ),
        "the read-back's read of the last fill ends at a header the write changed: {}",
        lifecycle(&ended)
    );
    assert!(matches!(ended.closed, Closed::Drained(_)));
    let failed = ended
        .failure
        .map(|failure| (failure, crate::failover::records::Reach::Shared, None));
    assert_eq!(
        crate::soak::soak_status(Ok(failed), std::path::Path::new("receipt")).0,
        1
    );
}

#[test]
fn a_key_whose_complete_read_differs_from_its_generation_fails_the_close_s_read_back_as_bytes() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let held = held(&storage);
    let n = *held.last().expect("premise: a published key");
    soak.misremember(n, 1, 0);
    assert_eq!(soak.failure(), None, "premise: no read judged the key");
    let ended = soak.close();
    assert!(
        matches!(ended.failure, Some(SoakFailure::Bytes { key, .. }) if key == n),
        "{}",
        lifecycle(&ended)
    );
    assert!(matches!(ended.closed, Closed::Drained(_)));
}

#[test]
fn a_read_the_lost_device_refuses_at_the_close_s_read_back_fails_the_run_with_the_refusal() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let held = held(&storage);
    assert!(!held.is_empty() && soak.failure().is_none(), "premise");
    control.set_gone();
    let ended = soak.close();
    assert!(
        matches!(
            ended.failure,
            Some(SoakFailure::Refused { key, .. }) if key == held[0]
        ),
        "the read-back's first read is refused: {}",
        lifecycle(&ended)
    );
}

#[test]
fn a_read_the_device_never_answers_at_the_close_s_read_back_fails_the_run_stalled_at_its_deadline()
{
    let (storage, arena) = fixture();
    let patience = Duration::from_secs(1);
    let config = SoakConfig { patience, ..CONFIG };
    let (mut soak, control) = soak(&storage, &arena, config);
    settled_publications(&mut soak);
    let held = held(&storage);
    assert!(!held.is_empty() && soak.failure().is_none(), "premise");
    control.set_halted(true);
    let open = (0..CONFIG.keys.get())
        .find(|&n| !soak.is_published(n))
        .expect("premise: a key with no publication");
    soak.fill(open).unwrap();
    soak.poll();
    assert_eq!(
        (soak.unsettled(), soak.failure()),
        (1, None),
        "premise: an open fill whose write the halted device holds"
    );
    let began = std::time::Instant::now();
    let ended = soak.close();
    let closed_in = began.elapsed();
    assert!(
        matches!(ended.failure, Some(SoakFailure::Stalled { .. })),
        "a read-back read with no verdict at its deadline: {}",
        lifecycle(&ended)
    );
    assert!(
        closed_in >= 2 * patience && closed_in < 3 * patience,
        "one patience for the read-back and the drain together, and one for the quiesce: {closed_in:?}"
    );
}

#[test]
fn a_read_back_that_another_reader_s_leases_block_is_recorded_inconclusive_and_ends_on_their_credits()
 {
    let storage = heap_storage_limited_on(512 << 10, 64 << 10, 8, 2);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let patience = Duration::from_millis(200);
    let config = SoakConfig { patience, ..CONFIG };
    let (mut soak, _control) = soak(&storage, &arena, config);
    filled_alone(&mut soak, 0);
    assert!(soak.witnesses().served, "premise: the volume served");
    let mut other = storage.register().unwrap();
    let mut lease = || other.lookup(&key(0), 4, &mut WorkBudget::new(1 << 16));
    let leases = [lease().unwrap(), lease().unwrap()];
    let began = std::time::Instant::now();
    let ended = soak.close();
    assert_eq!(
        ended.replaced,
        Some(SoakFailure::Inconclusive),
        "another reader holds both lease credits, so the read-back's lookup of key 0 is never admitted: {}",
        lifecycle(&ended)
    );
    assert_eq!(
        ended.failure,
        Some(SoakFailure::Credits {
            leases: 0,
            reported: Some(2)
        }),
        "the close's cut then counts the other reader's two credits against an empty ledger, and that \
         failure's act keeps the volume: {}",
        lifecycle(&ended)
    );
    assert!(began.elapsed() >= patience, "{:?}", began.elapsed());
    drop(leases);
}

#[test]
fn a_read_back_pass_delayed_past_its_patience_between_two_keys_submits_no_read_for_the_later_key() {
    use std::cell::Cell;
    use std::rc::Rc;
    let (storage, arena) = fixture();
    let patience = Duration::from_millis(200);
    let config = SoakConfig {
        patience,
        body_cap: 1,
        ..CONFIG
    };
    let (mut soak, control) = soak(&storage, &arena, config);
    filled_alone(&mut soak, 0);
    filled_alone(&mut soak, 1);
    assert!(soak.witnesses().served, "premise: the volume served");
    let before = read_tokens(&control).len();
    let checks = Rc::new(Cell::new(0_u32));
    let seen = Rc::clone(&checks);
    crate::soak::AT_EXPIRY.set(Some(Box::new(move |head| {
        if !head {
            seen.set(seen.get() + 1);
            if seen.get() == 2 {
                std::thread::sleep(patience);
            }
        }
    })));
    let ended = soak.close();
    crate::soak::AT_EXPIRY.take();
    let reads = read_tokens(&control).len() - before;
    assert!(
        checks.get() >= 2,
        "premise: the pass reached its second key, where the hook slept for the patience"
    );
    assert_eq!(
        (reads, ended.failure),
        (1, Some(SoakFailure::Inconclusive)),
        "(the reads the close submitted, its failure): {}",
        lifecycle(&ended)
    );
}

#[test]
fn a_read_back_read_whose_completion_waits_at_the_device_as_the_patience_passes_is_credited() {
    use std::cell::Cell;
    use std::rc::Rc;
    let (storage, arena) = fixture();
    let patience = Duration::from_millis(200);
    let config = SoakConfig {
        patience,
        body_cap: 1,
        ..CONFIG
    };
    let (mut soak, control) = soak(&storage, &arena, config);
    filled_alone(&mut soak, 0);
    assert!(soak.witnesses().served, "premise: the volume served");
    let held = Rc::new(Cell::new(None));
    let (holds, device) = (Rc::clone(&held), control.clone());
    crate::soak::AT_READ_BACK.set(Some(Box::new(move || {
        if holds.get().is_none() {
            let token = last_read(&device).expect("premise: the read-back submitted its read");
            device
                .try_hold(token)
                .expect("premise: the read is at the device");
            holds.set(Some(token));
        }
    })));
    let released = Rc::new(Cell::new(false));
    let (holds, frees, device) = (Rc::clone(&held), Rc::clone(&released), control.clone());
    crate::soak::AT_EXPIRY.set(Some(Box::new(move |head| {
        if let (true, Some(token), false) = (head, holds.get(), frees.get()) {
            device.release(token);
            std::thread::sleep(patience);
            frees.set(true);
        }
    })));
    let ended = soak.close();
    crate::soak::AT_READ_BACK.take();
    crate::soak::AT_EXPIRY.take();
    let line = lifecycle(&ended);
    assert!(
        released.get(),
        "premise: the device released the read at a pass's head and the patience passed there: {line}"
    );
    assert_eq!(ended.failure, None, "{line}");
    assert!(matches!(ended.closed, Closed::Drained(_)), "{line}");
}

#[test]
fn a_workload_read_whose_completion_waits_at_the_device_as_the_read_back_s_patience_passes_is_credited()
 {
    use std::cell::Cell;
    use std::rc::Rc;
    for at_head in [true, false] {
        let (storage, arena) = fixture();
        let patience = Duration::from_millis(200);
        let config = SoakConfig {
            patience,
            keys: NonZeroU8::new(1).unwrap(),
            body_cap: 1,
            capacity: 1,
            pressure: 0,
            ..CONFIG
        };
        let (mut soak, control) = soak(&storage, &arena, config);
        filled_alone(&mut soak, 0);
        assert!(soak.witnesses().served, "premise: the volume served");
        let token = hold_a_read(&mut soak, &control);
        assert_eq!(
            (soak.unsettled(), soak.failure()),
            (1, None),
            "premise: the workload's one read of key 0 fills the ledger of one entry"
        );
        let before = read_tokens(&control).len();
        let (heads, released) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(false)));
        let (passes, frees, device) = (Rc::clone(&heads), Rc::clone(&released), control.clone());
        crate::soak::AT_EXPIRY.set(Some(Box::new(move |head| {
            passes.set(passes.get() + u32::from(head));
            if head == at_head && passes.get() == 2 && !frees.get() {
                device.release(token);
                std::thread::sleep(patience);
                frees.set(true);
            }
        })));
        let ended = soak.close();
        crate::soak::AT_EXPIRY.take();
        let line = lifecycle(&ended);
        assert!(
            released.get(),
            "premise: the device released the workload's read in the read-back's second pass, behind its \
             first submit attempt, and the patience passed there, at the pass's head ({at_head}) or at its \
             check for the key: {line}"
        );
        assert_eq!(
            (read_tokens(&control).len() - before, ended.failure),
            (0, None),
            "at_head={at_head}: (the reads the read-back submitted with the ledger full, the run's \
             failure): {line}"
        );
        assert!(matches!(ended.closed, Closed::Drained(_)), "{line}");
    }
}

#[test]
fn a_run_that_recorded_a_failure_reads_nothing_back_at_its_close() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    assert!(
        !held(&storage).is_empty(),
        "premise: the soak holds records"
    );
    soak.checkpoint();
    let cuts = usize::try_from(soak.windows()).unwrap();
    let reads = control.accepted(crate::storage::Operation::Read);
    soak.interrupt();
    let ended = soak.close();
    assert_eq!(ended.failure, Some(SoakFailure::Interrupted));
    assert_eq!(
        control.accepted(crate::storage::Operation::Read),
        reads,
        "the close issued no read"
    );
    assert_eq!(
        lines(&ended.receipt).len(),
        cuts + 1,
        "the lifecycle line alone: no read settled in the close, so the close cut no window"
    );
}

#[test]
fn a_no_fault_soak_reads_exact_bytes_across_many_bounded_windows_and_drains() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    let most = run(&mut soak, 2_000);
    assert!(soak.windows() >= 20, "{} windows", soak.windows());
    assert!(most > 0, "work stayed live between settlements");
    let witnesses = soak.witnesses();
    assert!(
        witnesses.queue_full && witnesses.near_capacity && witnesses.healed,
        "{witnesses:?}"
    );
    let windows = soak.windows();
    let ended = soak.close();
    assert_eq!(ended.failure, None);
    assert!(matches!(ended.closed, Closed::Drained(_)));
    let receipt = lines(&ended.receipt);
    assert!(
        receipt.len() as u64 == windows + 1 || receipt.len() as u64 == windows + 2,
        "one line per cut, the window in progress included, and the lifecycle: {} lines, {windows} windows",
        receipt.len()
    );
    assert!(
        receipt
            .last()
            .unwrap()
            .contains(&format!("\"windows\": {}", receipt.len() - 1)),
        "the lifecycle counts every cut: {}",
        receipt.last().unwrap()
    );
    let line = lifecycle(&ended);
    assert!(line.contains("\"lifecycle\": \"drained\""), "{line}");
    assert!(!line.contains("\"paused_turns\""), "{line}");
    assert!(
        line.contains(&format!(
            "\"session\": {SESSION}, \"tenure_session\": {SESSION},"
        )),
        "the lifecycle line names the volume's session: {line}"
    );
}

/// The counts are worked by hand: the run publishes two records and compares each read that `pressure` issued but
/// the one the device holds, which the close cancels with its bytes unchecked. The close reads back each record
/// once.
#[test]
fn the_lifecycle_line_counts_the_fills_published_and_the_reads_compared_beside_the_reads_still_open()
 {
    let counts = |line: &str| {
        ["reads", "fills_published", "reads_compared"].map(|name| {
            let (_, rest) = line.split_once(&format!("\"{name}\": "))?;
            rest.split([',', '}']).next()?.parse::<usize>().ok()
        })
    };
    let (storage, arena) = fixture();
    let (idle, _control) = soak(&storage, &arena, CONFIG);
    let line = lifecycle(&idle.close());
    assert_eq!(counts(&line), [Some(0), Some(0), Some(0)], "{line}");
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    filled_alone(&mut soak, 1);
    filled_alone(&mut soak, 2);
    soak.pressure(1).unwrap();
    let issued = soak.reads.len();
    assert!(issued > 1, "premise: {issued} reads");
    control.hold(last_read(&control).unwrap());
    for _ in 0..2_000 {
        soak.poll();
    }
    assert_eq!(soak.reads.len(), 1, "premise: the held read alone is open");
    let ended = soak.close();
    let line = lifecycle(&ended);
    assert_eq!(ended.failure, None, "{line}");
    let compared = issued - 1 + 2;
    assert_eq!(counts(&line), [Some(0), Some(2), Some(compared)], "{line}");
}

#[test]
fn a_read_the_device_holds_stays_in_the_ledger_across_cuts_until_its_terminal() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    run(&mut soak, 200);
    let held = hold_a_read(&mut soak, &control);
    for _ in 0..2_000 {
        if soak.reads.len() == 1 {
            break;
        }
        soak.poll();
    }
    assert_eq!(soak.reads.len(), 1, "every read but the held one settled");
    let held_id = soak.reads[0].id;
    let mut carried = soak.unresolved();
    let windows = soak.windows();
    for _ in 0..10_000 {
        if soak.windows() >= windows + 3 {
            break;
        }
        let window = soak.windows();
        let _ = soak.step();
        if soak.windows() != window {
            let unresolved = soak.unresolved();
            carried.retain(|id| unresolved.contains(id));
        }
    }
    assert!(
        soak.windows() >= windows + 3 && carried.contains(&held_id),
        "the held read stays unresolved across every cut: {carried:?}"
    );
    assert!(soak.witnesses().held_read);
    control.release(held);
    run(&mut soak, 200);
    assert!(
        !soak.unresolved().contains(&held_id),
        "its terminal settled it"
    );
    let ended = soak.close();
    assert_eq!(ended.failure, None);
    let id = held_id.to_string();
    let named = lines(&ended.receipt)
        .iter()
        .filter(|line| {
            line.split("\"unresolved\": [").nth(1).is_some_and(|rest| {
                rest.split(']')
                    .next()
                    .unwrap()
                    .split(", ")
                    .any(|unresolved| unresolved == id)
            })
        })
        .count();
    assert!(named >= 3, "each cut while the read was held names it");
    assert!(matches!(ended.closed, Closed::Drained(_)));
}

#[test]
fn an_incorrect_or_short_read_fails_the_byte_check() {
    for (generation, len) in [(1, 0), (0, 1)] {
        let (storage, arena) = fixture();
        let (mut soak, _control) = soak(&storage, &arena, CONFIG);
        for _ in 0..2_000 {
            for n in 0..CONFIG.keys.get() {
                soak.misremember(n, generation, len);
            }
            let _ = soak.step();
            if soak.failure().is_some() {
                break;
            }
        }
        assert!(
            matches!(soak.failure(), Some(SoakFailure::Bytes { .. })),
            "{generation} {len}: {:?}",
            soak.failure()
        );
    }
}

#[test]
fn a_lease_held_outside_the_ledger_fails_the_credit_check() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    let mut other = storage.register().unwrap();
    let mut leaked = None;
    for _ in 0..2_000 {
        let _ = soak.step();
        if leaked.is_none() {
            leaked = (0..CONFIG.keys.get())
                .find_map(|n| other.lookup(&key(n), 4, &mut WorkBudget::new(1 << 16)).ok());
        }
        if soak.failure().is_some() {
            break;
        }
    }
    assert!(leaked.is_some(), "a published key was leased");
    assert!(
        matches!(soak.failure(), Some(SoakFailure::Credits { .. })),
        "{:?}",
        soak.failure()
    );
}

#[test]
fn a_full_ledger_refuses_the_next_operation_as_inconclusive() {
    let (storage, arena) = fixture();
    let config = SoakConfig {
        capacity: 1,
        pressure: 1,
        ..CONFIG
    };
    let (mut soak, control) = soak(&storage, &arena, config);
    hold_a_read(&mut soak, &control);
    let windows = soak.windows();
    let refused = (0..2_000).find_map(|_| soak.step().err());
    assert_eq!(refused, Some(Inconclusive::Ledger));
    assert_eq!(soak.windows(), windows + 1, "the refusal cut the window");
    assert_eq!(soak.unsettled(), 1, "the refusal dropped nothing");
}

#[test]
fn a_close_whose_stop_stays_unproven_retains_custody_in_its_receipt() {
    let (storage, arena) = fixture();
    let config = SoakConfig {
        patience: Duration::from_millis(200),
        ..CONFIG
    };
    let (mut soak, control) = soak(&storage, &arena, config);
    run(&mut soak, 200);
    hold_a_read(&mut soak, &control);
    control.set_quiesce(QuiesceMode::Unproven);
    let ended = soak.close();
    assert!(matches!(ended.closed, Closed::Retained(_)));
    let line = lifecycle(&ended);
    assert!(line.contains("\"lifecycle\": \"retained\""), "{line}");
    let abandoned: u32 = line
        .split("\"commands_abandoned\": ")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .unwrap()
        .parse()
        .unwrap();
    assert!(
        abandoned >= 1,
        "the cancelled read's command stays with the device: {line}"
    );
}

#[test]
fn the_receipt_names_the_clock_trust_and_the_absent_pairs() {
    use crate::storage::portable::scripted::ScriptedClock;
    for trusted in [true, false] {
        let (storage, arena) = fixture();
        let clock = if trusted {
            ScriptedClock::trusted()
        } else {
            ScriptedClock::untrusted()
        };
        let Device { volume, control } = Device::clocked(&storage, &arena, clock);
        let reader = storage.register().unwrap();
        let mut soak = Soak::new(&storage, volume, reader, CONFIG, Vec::new());
        soak.device = Some(control.clone());
        run(&mut soak, 200);
        let line = lifecycle(&soak.close());
        let absent: u64 = line
            .split("\"absent_expiry\": ")
            .nth(1)
            .and_then(|rest| rest.split(',').next())
            .unwrap_or_else(|| panic!("the receipt names no absent pairs: {line}"))
            .parse()
            .unwrap();
        if trusted {
            assert!(
                line.contains("\"clock_trust\": \"Some(Trusted)\""),
                "{line}"
            );
            assert_eq!(absent, 0, "{line}");
        } else {
            assert!(
                line.contains("\"clock_trust\": \"Some(Untrusted(NoSnapshot))\""),
                "{line}"
            );
            assert!(
                absent > 0,
                "the soak published under an untrusted clock: {line}"
            );
        }
    }
}

#[test]
fn content_is_a_function_of_key_generation_and_length() {
    assert_eq!(content(1, 2, 64), content(1, 2, 64));
    assert_ne!(content(1, 2, 64), content(1, 3, 64));
    assert_ne!(content(1, 2, 64), content(2, 2, 64));
    assert_eq!(content(1, 2, 64)[..10], content(1, 2, 10)[..]);
}

#[test]
#[ignore = "needs a start that issues the soak's PreBoundary serving authority a token, as a restart's own-holder Report does, so its attach gate runs and crosses the fencing boundary, a disposable EBS volume that scripts/bind-holders.sh showed no process holds, that kestrike-bind then bound and that no qualification profile attaches in the same boot, a process-owned 0700 state directory outside /run containing 0600 host.key, assignment and authority files, IMDSv2, and KESTRIKE_MAPPINGS, KESTRIKE_N_REG, KESTRIKE_N_RESV, KESTRIKE_T_REPORT, KESTRIKE_T_PA, KESTRIKE_N_RETRY, KESTRIKE_SERVING_WINDOW_US, KESTRIKE_REPORT_PERIOD_US and KESTRIKE_CLOCK_ERROR_US"]
fn the_soak_smoke_drains_on_the_bound_volume() {
    use std::os::fd::AsFd as _;
    let mappings = std::env::var("KESTRIKE_MAPPINGS").unwrap();
    let seconds: u64 =
        std::env::var("KESTRIKE_SOAK_SECONDS").map_or(120, |text| text.parse().unwrap());
    assert!(seconds > 0, "a zero-second soak exercises nothing");
    let bound = crate::soak::BoundConfig {
        run: Duration::from_secs(seconds),
        allow_no_iommu: true,
        ..crate::soak::SMOKE_BOUND
    };
    let given = |value| crate::soak::Given { value, given: true };
    let no_iommu = crate::soak::Given {
        value: true,
        given: true,
    };
    let inputs = crate::soak::InForce::soak(None, given(seconds), given(1), no_iommu, |_| None);
    let log = std::io::stderr().as_fd().try_clone_to_owned().unwrap();
    let (receipt, forwarder) = forwarded(std::fs::File::from(log), inputs.receipt_line());
    let failure = crate::soak::soak_bound(
        std::path::Path::new(&mappings),
        crate::soak::SMOKE,
        bound,
        |_| Ok(receipt),
    );
    forwarder.join().unwrap().unwrap();
    assert_eq!(failure.unwrap(), None);
}

fn forwarded(
    log: std::fs::File,
    first: String,
) -> (
    crate::soak::Receipt,
    std::thread::JoinHandle<std::io::Result<u64>>,
) {
    let (mut lines, receipt) = std::io::pipe().unwrap();
    let forwarder = std::thread::spawn(move || {
        let mut log = log;
        std::io::copy(&mut lines, &mut log)
    });
    let receipt = std::fs::File::from(std::os::fd::OwnedFd::from(receipt));
    let patience = crate::soak::SMOKE.patience;
    (
        crate::soak::Receipt::over(receipt, None, first, patience),
        forwarder,
    )
}

#[test]
fn a_receipt_forwarded_to_a_log_adds_its_lines_behind_the_bytes_the_log_holds() {
    use std::io::Write as _;
    use std::os::unix::fs::MetadataExt as _;
    const HELD: &str = "a line the log held\n";
    let owner = std::fs::metadata("/proc/self").unwrap().uid();
    let base = crate::scratch::temp_base(owner);
    let scratch = crate::scratch::own_dir(&base, "soak-forwarded", 0o700);
    let path = scratch.join("log");
    std::fs::write(&path, HELD).unwrap();
    let log = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    let (mut receipt, forwarder) = forwarded(log, "the inputs line\n".to_owned());
    receipt.write_all(b"the run line\n").unwrap();
    let written = loop {
        match receipt.flush() {
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::yield_now()
            }
            flushed => break flushed,
        }
    };
    drop(receipt);
    let forwarded = forwarder.join().unwrap();
    let held = std::fs::read_to_string(&path);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&scratch).unwrap();
    assert!(
        written.is_ok() && forwarded.is_ok(),
        "{written:?} {forwarded:?}"
    );
    assert_eq!(
        held.unwrap(),
        format!("{HELD}the inputs line\nthe run line\n"),
        "the log's bytes, then the receipt's lines"
    );
}

#[test]
fn a_read_the_ledger_lost_fails_as_untracked() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    let held = hold_a_read(&mut soak, &control);
    soak.reads.pop();
    control.release(held);
    for _ in 0..2_000 {
        soak.poll();
        if soak.failure().is_some() {
            break;
        }
    }
    assert_eq!(soak.failure(), Some(SoakFailure::Untracked));
}

#[test]
fn a_close_during_a_fill_s_writes_aborts_the_fill_and_keeps_or_drains_its_commands() {
    for released in [false, true] {
        let (storage, arena) = fixture();
        let config = SoakConfig {
            patience: Duration::from_millis(200),
            ..CONFIG
        };
        let (mut soak, control) = soak(&storage, &arena, config);
        run(&mut soak, 100);
        let mut seen: std::collections::HashSet<_> =
            crate::storage::owner_fixture::writes_from(&control, PAYLOAD_START)
                .into_iter()
                .collect();
        let held = (0..10_000)
            .find_map(|_| {
                let _ = soak.step();
                let fresh: Vec<_> =
                    crate::storage::owner_fixture::writes_from(&control, PAYLOAD_START)
                        .into_iter()
                        .filter(|token| seen.insert(*token))
                        .collect();
                fresh
                    .into_iter()
                    .rev()
                    .find(|&token| control.try_hold(token).is_ok())
            })
            .expect("a fill's write reached the device");
        if released {
            control.release(held);
        }
        let ended = soak.close();
        let line = lifecycle(&ended);
        assert!(line.contains("\"aborted_fill\": true"), "{line}");
        assert_eq!(
            matches!(ended.closed, Closed::Drained(_)),
            released,
            "{line}"
        );
    }
}

#[test]
fn a_fill_whose_final_submit_is_refused_retries_it_and_publishes() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    for step in 0..600 {
        if step % 3 == 0 {
            let _ = control.try_refuse_next(full);
        }
        let _ = soak.step();
        assert_eq!(soak.failure(), None);
    }
    let open = soak.unresolved();
    for _ in 0..2_000 {
        let _ = soak.step();
    }
    let unresolved = soak.unresolved();
    assert!(
        open.iter().all(|id| !unresolved.contains(id)),
        "every fill, lease and read open after the refusals settled: {open:?} still {unresolved:?}"
    );
    assert_eq!(soak.failure(), None);
}

#[test]
fn a_pressure_after_the_queue_full_witness_still_issues_reads() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    for _ in 0..2_000 {
        if soak.witnesses().queue_full {
            break;
        }
        let _ = soak.step();
    }
    assert!(soak.witnesses().queue_full, "the workload filled the queue");
    for _ in 0..2_000 {
        if soak.reads.is_empty() {
            break;
        }
        soak.poll();
    }
    assert!(soak.reads.is_empty(), "every live read settled");
    let pressed = (0..CONFIG.keys.get()).any(|n| {
        let before = soak.reads.len();
        soak.pressure(n).is_ok() && soak.reads.len() > before
    });
    assert!(pressed, "a pressure on a published key issued reads");
    assert_eq!(soak.failure(), None);
}

#[test]
fn a_terminal_fill_start_refusal_fails_the_soak() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    storage.close();
    for _ in 0..200 {
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    assert!(
        matches!(
            soak.failure(),
            Some(SoakFailure::Begin {
                error: BeginError::Closed,
                ..
            })
        ),
        "{:?}",
        soak.failure()
    );
}

#[test]
fn a_read_the_lost_volume_refuses_fails_the_soak() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    run(&mut soak, 300);
    for _ in 0..2_000 {
        if soak.reads.is_empty() {
            break;
        }
        soak.poll();
    }
    assert!(soak.reads.is_empty(), "every live read settled");
    assert_eq!(soak.failure(), None);
    control.set_gone();
    for n in 0..CONFIG.keys.get() {
        let _ = soak.pressure(n);
        if soak.failure().is_some() {
            break;
        }
    }
    assert!(
        matches!(
            soak.failure(),
            Some(SoakFailure::Refused {
                refusal: ReadRefusal::Lost,
                ..
            })
        ),
        "{:?}",
        soak.failure()
    );
}

#[test]
fn a_fill_whose_publication_fails_for_a_lasting_cause_fails_the_soak() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let _ = soak.invalidate(0);
    assert_eq!(soak.failure(), None);
    soak.fill(0).unwrap();
    assert_eq!(soak.unsettled(), 1, "key 0's fill is open");
    for _ in 0..2_000 {
        // The expiry sweep takes the first sample; the publication's own
        // sample is the second.
        set_clock(&storage, &[Some(1), None]);
        soak.poll();
        if soak.failure().is_some() {
            break;
        }
    }
    assert_eq!(
        soak.failure(),
        Some(SoakFailure::Fill {
            key: 0,
            cause: FillCause::Publication
        })
    );
}

fn filled_alone(soak: &mut SimSoak<'_, '_>, n: u8) {
    soak.fill(n).unwrap();
    for _ in 0..2_000 {
        if soak.unsettled() == 0 {
            break;
        }
        soak.poll();
    }
    assert_eq!((soak.unsettled(), soak.failure()), (0, None));
}

#[test]
fn a_full_index_at_reservation_is_pressure_the_soak_retries() {
    let storage = heap_storage_limited_on(512 << 10, 64 << 10, 1, 16);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    filled_alone(&mut soak, 0);
    let mut other = storage.register().unwrap();
    let visible = other.lookup(&key(0), 4, &mut WorkBudget::new(1 << 16));
    assert!(visible.is_ok(), "key 0 fills the one-key index");
    drop(visible);
    soak.fill(1).unwrap();
    assert_eq!(soak.failure(), None, "a full index is retried");
    assert_eq!(soak.unsettled(), 0);
    assert!(soak.witnesses().near_capacity);
}

#[test]
fn a_full_lease_limit_at_reservation_is_pressure_the_soak_retries() {
    // A fill reserves two credits; the soak's lease and another reader's
    // lease then hold both, so the next fill's reservation refuses.
    let storage = heap_storage_limited_on(512 << 10, 64 << 10, 8, 2);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    filled_alone(&mut soak, 0);
    let mut other = storage.register().unwrap();
    let held = other
        .lookup(&key(0), 4, &mut WorkBudget::new(1 << 16))
        .unwrap();
    soak.fill(1).unwrap();
    assert_eq!(soak.failure(), None, "a full lease limit is retried");
    assert_eq!(soak.unsettled(), 0);
    assert!(!soak.witnesses().near_capacity);
    drop(held);
}

#[test]
fn a_retired_backlog_at_reservation_is_pressure_the_soak_retries_without_a_capacity_witness() {
    let storage = heap_storage_limited_on(512 << 10, 64 << 10, 8, 16);
    let arena = arena_on(TestPlatform::heap(4096), 16, 8);
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    let mut other = storage.register().unwrap();
    let mut held = Vec::new();
    let mut n = 0;
    loop {
        let domain = storage.domain_report().unwrap();
        if domain.retired_units >= domain.retired_limit {
            break;
        }
        filled_alone(&mut soak, n);
        held.push(
            other
                .lookup(&key(n), 4, &mut WorkBudget::new(1 << 16))
                .unwrap(),
        );
        soak.invalidate(n).unwrap();
        assert_eq!(soak.failure(), None);
        n += 1;
    }
    let domain = storage.domain_report().unwrap();
    assert!(domain.free_units > domain.low_units, "{domain:?}");
    assert!(!soak.witnesses().near_capacity);
    soak.fill(n).unwrap();
    assert_eq!(soak.failure(), None, "retired pressure is retried");
    assert_eq!(soak.unsettled(), 0);
    assert!(!soak.witnesses().near_capacity);
    drop(held);
}

#[test]
fn a_window_with_nothing_settling_still_cuts_and_carries_its_fill() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    control.set_halted(true);
    for _ in 0..20_000 {
        let _ = soak.step();
    }
    assert_eq!(soak.failure(), None, "the patience has not expired");
    assert!(
        soak.windows() >= 1,
        "steps alone cut a window; the tape stays bounded"
    );
    assert_eq!(soak.unsettled(), 1, "the pending fill carries across cuts");
}

#[test]
fn a_fill_whose_receive_the_lost_volume_refuses_fails_the_soak_at_once() {
    let (storage, arena) = fixture();
    let (mut soak, control) = soak(&storage, &arena, CONFIG);
    control.set_gone();
    for _ in 0..2_000 {
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    assert!(
        matches!(
            soak.failure(),
            Some(SoakFailure::Fill {
                cause: FillCause::Receive,
                ..
            })
        ),
        "{:?}",
        soak.failure()
    );
}

/// Publishes objects, then settles every fill and read.
fn settled_publications(soak: &mut SimSoak<'_, '_>) {
    run(soak, 300);
    for _ in 0..2_000 {
        if soak.unsettled() == 0 {
            break;
        }
        soak.poll();
    }
    assert_eq!(soak.unsettled(), 0, "every fill and read settled");
}

#[test]
fn an_invalidation_the_closed_storage_refuses_fails_the_soak() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    storage.close();
    for n in 0..CONFIG.keys.get() {
        let _ = soak.invalidate(n);
        if soak.failure().is_some() {
            break;
        }
    }
    assert!(
        matches!(
            soak.failure(),
            Some(SoakFailure::Invalidate {
                error: InvalidateError::Closed,
                ..
            })
        ),
        "{:?}",
        soak.failure()
    );
}

#[test]
fn a_lookup_without_a_clock_sample_fails_the_soak() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    set_clock(&storage, &[None]);
    for n in 0..CONFIG.keys.get() {
        let _ = soak.pressure(n);
        if soak.failure().is_some() {
            break;
        }
    }
    assert!(
        matches!(
            soak.failure(),
            Some(SoakFailure::Lookup {
                error: LookupError::ClockUnavailable,
                ..
            })
        ),
        "{:?}",
        soak.failure()
    );
}

#[test]
fn a_close_after_steps_without_a_cut_records_the_partial_window() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    let _ = soak.step();
    assert_eq!(soak.windows(), 0, "one step settles below the cut");
    let ended = soak.close();
    let receipt = lines(&ended.receipt);
    assert_eq!(
        receipt.len(),
        2,
        "the partial window's cut, then the lifecycle: {receipt:?}"
    );
    assert!(receipt[0].contains("\"cut\": 0"), "{}", receipt[0]);
    assert!(receipt[1].contains("\"windows\": 1"), "{}", receipt[1]);
}

#[test]
fn an_interrupted_soak_fails_as_interrupted_and_says_so_in_its_receipt() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    run(&mut soak, 50);
    soak.interrupt();
    let ended = soak.close();
    assert_eq!(ended.failure, Some(SoakFailure::Interrupted));
    assert!(lifecycle(&ended).contains("Interrupted"));
}

#[test]
fn a_soak_s_receipt_opens_with_its_first_line_and_one_that_takes_no_byte_ends_the_run_with_its_failure()
 {
    let state = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "soak-receipt", 0o700);
    let path = state.join("receipt");
    for (receipt, failure) in [
        (path.as_path(), None),
        (
            std::path::Path::new("/dev/full"),
            Some(SoakFailure::Receipt {
                error: ReceiptError::of(&std::io::Error::from_raw_os_error(libc::ENOSPC)),
                withdrawn: None,
            }),
        ),
    ] {
        std::fs::write(&path, b"an earlier receipt").unwrap();
        let (storage, arena) = fixture();
        let Device { volume, control } = Device::new(&storage, &arena);
        let reader = storage.register().unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(receipt)
            .unwrap();
        let file = crate::soak::Receipt::over(
            file,
            None,
            "{\"first\": true}\n".to_owned(),
            CONFIG.patience,
        );
        let mut soak = Soak::new(&storage, volume, reader, CONFIG, file);
        soak.device = Some(control);
        assert_eq!(std::fs::read(&path).unwrap(), b"an earlier receipt");
        for _ in 0..100 {
            let _ = soak.step();
        }
        let ended = soak.close();
        assert_eq!(ended.failure, failure, "{}", receipt.display());
        if failure.is_none() {
            let written = std::fs::read(&path).unwrap();
            let behind = written.strip_prefix(b"{\"first\": true}\n").unwrap();
            let lines = lines(behind);
            assert!(
                lines.len() > 1 && lines[0].contains("\"cut\": 0"),
                "{lines:?}"
            );
            assert!(lines.last().unwrap().contains("\"lifecycle\""), "{lines:?}");
        }
    }
    std::fs::remove_dir_all(&state).unwrap();
}

#[test]
fn an_inconclusive_step_records_the_failure_before_the_lifecycle_line() {
    let (storage, arena) = fixture();
    let config = SoakConfig {
        capacity: 1,
        pressure: 1,
        ..CONFIG
    };
    let (mut soak, control) = soak(&storage, &arena, config);
    let held = hold_a_read(&mut soak, &control);
    let refused = (0..2_000).find_map(|_| soak.step().err());
    assert_eq!(refused, Some(Inconclusive::Ledger));
    assert_eq!(soak.failure(), Some(SoakFailure::Inconclusive));
    control.release(held);
    let ended = soak.close();
    assert!(
        lifecycle(&ended).contains("Inconclusive"),
        "{}",
        lifecycle(&ended)
    );
}

#[test]
fn a_fill_longer_than_the_storage_s_body_cap_fails_the_soak_at_its_admission() {
    let (storage, arena) = fixture();
    let config = SoakConfig {
        body_cap: 1 << 30,
        ..CONFIG
    };
    let (mut soak, _control) = soak(&storage, &arena, config);
    soak.fill(0).unwrap();
    assert_eq!(
        soak.failure(),
        Some(SoakFailure::Fill {
            key: 0,
            cause: FillCause::Admission
        }),
        "the storage admits bodies up to 64 KiB, and the soak drew one of up to 1 GiB"
    );
    assert_eq!(
        soak.unsettled(),
        0,
        "the refused fill holds no ledger entry"
    );
}

#[test]
fn a_fill_whose_reservation_meets_a_poisoned_pool_gate_fails_the_soak_at_its_reservation() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    crate::storage::owner_fixture::poison_pool(&storage);
    soak.fill(0).unwrap();
    assert_eq!(
        soak.failure(),
        Some(SoakFailure::Fill {
            key: 0,
            cause: FillCause::Reservation
        })
    );
    assert_eq!(
        soak.unsettled(),
        0,
        "the refused fill holds no ledger entry"
    );
}

#[test]
fn a_poisoned_gate_fails_the_soak_as_contention() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    poison_shard(&storage);
    for _ in 0..2_000 {
        let _ = soak.step();
        if soak.failure().is_some() {
            break;
        }
    }
    assert!(
        matches!(
            soak.failure(),
            Some(
                SoakFailure::Begin {
                    error: BeginError::Contended,
                    ..
                } | SoakFailure::Lookup {
                    error: LookupError::Contended,
                    ..
                } | SoakFailure::Invalidate {
                    error: InvalidateError::Contended,
                    ..
                } | SoakFailure::Maintenance { .. }
            )
        ),
        "{:?}",
        soak.failure()
    );
}

#[test]
fn a_poisoned_maintenance_gate_fails_the_soak() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    poison_maintenance(&storage);
    soak.poll();
    assert_eq!(
        soak.failure(),
        Some(SoakFailure::Maintenance {
            contended: 1,
            clock_unavailable: false,
        })
    );
}

#[test]
fn maintenance_without_a_clock_sample_fails_the_soak() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    set_clock(&storage, &[None]);
    soak.poll();
    assert!(
        matches!(
            soak.failure(),
            Some(SoakFailure::Maintenance {
                clock_unavailable: true,
                ..
            })
        ),
        "{:?}",
        soak.failure()
    );
}

/// What one run of [`advanced_past_a_refusal`] observed.
struct Refused {
    failure: Option<SoakFailure>,
    /// The feed position just before and just after the refused invalidation.
    feed: (u64, u64),
}

/// Settles a run, then invalidates published keys: the first under a held shard gate, which refuses it `Contended`, and the rest freely.
fn advanced_past_a_refusal() -> Refused {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let published: Vec<u8> = (0..CONFIG.keys.get())
        .filter(|&n| soak.is_published(n))
        .collect();
    assert!(published.len() >= 2, "{published:?}");
    let before = soak.feed();
    {
        let _held = crate::storage::owner_fixture::hold_shard(&storage);
        soak.invalidate(published[0]).unwrap();
    }
    let after = soak.feed();
    assert!(soak.is_published(published[0]));
    for &n in &published[1..] {
        soak.invalidate(n).unwrap();
    }
    soak.poll();
    Refused {
        failure: soak.failure(),
        feed: (before, after),
    }
}

/// The soak fails a `Contended` invalidation, which its one thread cannot cause, and gives it no feed position.
#[test]
fn a_contended_invalidation_takes_no_feed_position() {
    let refused = advanced_past_a_refusal();
    assert!(
        matches!(
            refused.failure,
            Some(SoakFailure::Invalidate {
                error: InvalidateError::Contended,
                ..
            })
        ),
        "{:?}",
        refused.failure
    );
    assert_eq!(refused.feed.0, refused.feed.1);
}

/// A key the storage removed behind the soak's back, as an eviction does, is invalidated with `removed: None`, which excludes nothing; after the volume settled, the close has no durable exclusion to wait for and ends with no failure.
#[test]
fn a_close_after_an_absent_key_s_invalidation_ends_with_no_failure() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let n = (0..CONFIG.keys.get())
        .find(|&n| soak.is_published(n))
        .expect("a published key");
    let removed = storage
        .invalidate(&key(n), 4, &mut WorkBudget::new(1 << 16))
        .unwrap();
    assert!(removed.removed.is_some(), "the key was published");
    for _ in 0..200 {
        soak.poll();
    }
    assert!(
        soak.is_published(n),
        "the soak still records the key published"
    );
    soak.invalidate(n).unwrap();
    assert!(!soak.is_published(n));
    let ended = soak.close();
    assert!(
        lifecycle(&ended).contains("\"failure\": \"None\""),
        "{}",
        lifecycle(&ended)
    );
}

/// An invalidation refused `BudgetExhausted` keeps its key in the workload and takes no feed position, and the run continues without a failure.
#[test]
fn an_exhausted_invalidation_budget_takes_no_feed_position() {
    let (storage, arena) = fixture();
    let (mut soak, _control) = soak(&storage, &arena, CONFIG);
    settled_publications(&mut soak);
    let n = (0..CONFIG.keys.get())
        .find(|&n| soak.is_published(n))
        .expect("a published key");
    let before = soak.feed();
    soak.invalidation_budget = Some(0);
    soak.invalidate(n).unwrap();
    assert_eq!(soak.feed(), before);
    assert!(soak.is_published(n));
    assert_eq!(soak.failure(), None);
    soak.invalidation_budget = None;
    soak.invalidate(n).unwrap();
    assert_eq!(soak.feed(), before + 1);
    assert!(!soak.is_published(n));
}

#[test]
fn a_volume_whose_roots_record_another_layout_names_the_root_slot_wipe() {
    use crate::failover::records::Reach;
    use crate::storage::MetadataOutcome;
    let mismatch = SoakFailure::Metadata {
        outcome: MetadataOutcome::FormatMismatch,
    };
    let remedy = mismatch.remedy(Reach::Instance);
    assert!(remedy.contains("root slots"), "{remedy}");
    let root_area = crate::failover::records::ROOT_UNITS * crate::storage::IO_UNIT as u64;
    assert!(
        remedy.contains(&format!("the volume's first {root_area} bytes")),
        "the wipe spans the root area, which holds both root slots of every layout: {remedy}"
    );
    assert!(remedy.contains("discards its recovery state"), "{remedy}");
    assert!(remedy.contains("kestrike-bind --release"), "{remedy}");
    assert!(remedy.contains("store that last attached"), "{remedy}");
    assert!(remedy.contains("is replaced"), "{remedy}");
    let stale = SoakFailure::Metadata {
        outcome: MetadataOutcome::StaleSession,
    }
    .remedy(Reach::Instance);
    assert!(
        stale.contains("so that store is not the one that last attached the volume"),
        "the act names its cause: {stale}"
    );
    assert!(
        stale.contains("raises the store's attempt by one")
            && stale.contains("opens the volume cold")
            && !stale.contains("no remedy"),
        "the act names what a repeat does: {stale}"
    );
    assert!(
        stale.contains(
            "Restore the soak-store of the state directory that last attached the volume, or bind a replacement volume into a new state directory"
        ),
        "{stale}"
    );
    assert!(remedy.contains("BlankDevice"), "{remedy}");
    let blank = SoakFailure::Metadata {
        outcome: MetadataOutcome::BlankDevice,
    }
    .remedy(Reach::Instance);
    assert!(blank.contains("committed label"), "{blank}");
    assert!(blank.contains("new state directory"), "{blank}");
    assert!(
        blank.contains("sessions a new store would issue again"),
        "{blank}"
    );
}

#[test]
fn a_stalled_read_s_cause_states_no_verdict_by_its_own_deadline() {
    let op = crate::storage::ReadOp {
        slot: 3,
        generation: 2,
    };
    let stalled = SoakFailure::Stalled {
        run: 1,
        id: 7,
        op,
        deadline: 1_500_000,
    };
    assert_eq!(
        stalled.to_string(),
        "read 7 was still live at its deadline, 1500000 microseconds after the run began, so the volume gave it no verdict by that deadline"
    );
}

const KEEP: &str = "keep the receipt, the file of its name with .partial behind it where one stands, and the volume as they stand until someone has read them: start no run, release, bind or zeroing on this volume, and escalate with this failure's lines and both files. A partial file that this run made holds this run's lines, and the receipt's name then holds what stood before the run. A next run that concludes at the same receipt path replaces the receipt";

#[test]
fn the_shared_kind_s_remedy_is_the_same_text_for_every_outcome_and_single_reach_adds_its_own() {
    use crate::failover::records::Reach;
    use crate::storage::{MetadataOutcome, Slot};
    const FORMAT_MISMATCH: &str = "the volume's root slots record another metadata layout or format. Zeroing the root area, the volume's first 32768 bytes, where every layout of this build puts both root slots, discards its recovery state and every object its payload holds, so zero it only for the volume this state directory was bound for, never for one that can be another owner's, and only where its contents may go, while kestrike-bind --release has returned it to its kernel driver, and only under the soak store that last attached the volume: the next run formats it under that store's next session, which is above every session its leftover payload records carry. A volume this store did not last attach is replaced, and its replacement takes a new state directory";
    const SHARED_MISMATCH: &str = "the volume's root slots record another metadata layout or format. Zeroing the root area, the volume's first 32768 bytes, where every layout of this build puts both root slots, discards its recovery state and every object its payload holds, so only where three things are shown, that the volume is still given to this soak, that no other owner of it runs or may start, and that its registrants, read first, are none or this run's pair alone, zero it, only for the volume this state directory was bound for, never for one that can be another owner's, and only where its contents may go, while kestrike-bind --release has returned it to its kernel driver, and only under the soak store that last attached the volume: the next run formats it under that store's next session, which is above every session its leftover payload records carry. A volume this store did not last attach is replaced, and its replacement takes a new state directory. Under the same three things alone the next run starts, from this same state directory. Where one of them cannot be shown, start nothing and escalate with this failure's lines and the receipt. RB-bind-volume, \"What the run leaves on the volume\", states the steps";
    const HELD_BACK: &str = "this run wrote no byte to the volume. On a volume of shared reach it sent no unregister, like every run that recorded a failure, and read no Report of what it left: its registration may remain and may hold a type-2 (Exclusive Access) reservation, under which the controller refuses the reads and writes of every other host, another owner's hosts among them. Its root slots hold no root of this cache and its first format was held back; the line on standard error that begins `kestrike-soak: the first format was held back:` names the check. One of three checks holds a format back: a 4096-byte block of a root slot that is neither zero nor this build's reset root holds one byte value more than 64 times, or more than 24 times in one of its eight 512-byte sectors, where a 512-byte sector that is all zeros is left out of both counts; a Btrfs or ZFS signature stands in the volume's first 262144 bytes; or a read of a signature place did not complete. A read that did not complete says nothing of the bytes of the volume: a further run, which the escalation can order in place of a zeroing, reads the place again and formats the volume where all three checks pass. The volume can be another owner's, as a mistyped volume ID binds it, so compare the volume in the receipt's run line with the volume meant. Keep the receipt, the volume and its binding as they stand: start no run, release, bind, zeroing or reboot for this volume, and escalate with this failure's lines and the receipt. The escalation can order a zeroing, for the volume meant alone and behind a read of its namespace under the kernel's nvme driver (lsblk -f, blkid -p; a read that finds no signature shows no empty volume): the volume's first 262144 bytes, which hold every place the three checks read, and then a new bind. A format that these checks pass shows no empty volume either: compressed or encrypted data, a short text over random bytes, data that fills whole 512-byte sectors densely and is followed by zeros, as a few sectors of encoded text or a boot sector of dense code with no partition table does, and data that leaves the root slots zero or untouched or lies behind the volume's first 262144 bytes pass them, and blkid -p may name none of these, so the read of the namespace ahead of the bind stays the first guard. A new volume whose unwritten bytes are independent and uniform is held back with a chance of about 8 in 10^16 under a unit of 4096 bytes and 3 in 10^15 under a unit of 16384. A store that stopped inside its own first format asks for no zeroing: its next run formats again. A next run at the same receipt path replaces the receipt at its first write";
    const OTHER_STORE: &str = "this run wrote nothing to the volume: a valid root slot carries another format ID than the label record of the soak store in the state directory's soak-store directory, or that record states that the store formatted no volume. Another store formatted the volume, or this soak-store is an older copy of the store that did, as a restore of the state directory's disk leaves it, or it ended StaleSession at an earlier run, which marked it as a store that formatted no volume. A further run under this store is no remedy: its label refuses the volume at every run. For an older copy, and for a store that ended StaleSession before, only where three things are shown, that the volume is still given to this soak, that no other owner of it runs or may start, and that its registrants, read first, are none or this run's pair alone, with no run, bind or owner at work on the state directory, and where no line of this run says that the label record could not be marked, restore whole, into an absent soak-store, the copy of this soak-store made behind the last run that opened the volume, and, only once `sync -f` on that soak-store has exited 0, start one soak from this same state directory with a receipt path of its own; a copy made behind a refused run holds the refusal's label. Where one of the three cannot be shown, or where that line stands, start nothing and escalate with this failure's lines and the receipt. Where the store of another state directory formatted the volume or last attached it, start no run under that directory, and escalate the same way: this run sent no unregister, so its registration may remain and may hold the reservation, and a run from another state directory registers beside it and takes it off at no end. RB-bind-volume, \"What the run leaves on the volume\", states the steps. Where no such copy stands, or the restored store is refused again, bind a replacement volume into a new state directory. A soak store that an earlier build made holds no label record: its first run under this build adopts the volume where its earlier sessions cover the volume's roots, and a store that is refused once is refused from then on. Where two state directories ever ran on one volume, the first to run under this build keeps it, so start neither and name both in the escalation";
    const STALE_SESSION: &str = "a valid root slot of the volume holds a session at or above the one this run took from the soak store in the state directory's soak-store directory, so that store is not the one that last attached the volume. A further run under this store is no remedy: a store that did not format the volume is refused at every run, whatever its session count. For an older copy of the store that did, only where three things are shown, that the volume is still given to this soak, that no other owner of it runs or may start, and that its registrants, read first, are none or this run's pair alone, with no run, bind or owner at work on the state directory, and where no line of this run says that the label record could not be marked, restore whole, into an absent soak-store, the copy of this soak-store made behind the last run that opened the volume, and, only once `sync -f` on that soak-store has exited 0, start one soak from this same state directory with a receipt path of its own; a copy made behind a refused run holds the refusal's label. Where one of the three cannot be shown, or where that line stands, start nothing and escalate with this failure's lines and the receipt. Where the store of another state directory formatted the volume or last attached it, start no run under that directory, and escalate the same way: this run sent no unregister, so its registration may remain and may hold the reservation, and a run from another state directory registers beside it and takes it off at no end. RB-bind-volume, \"What the run leaves on the volume\", states the steps. Where no such copy stands, or the restored store is refused again, bind a replacement volume into a new state directory; zeroing the root slots leaves its payload records under sessions a new store would issue again";
    const STALE_SINGLE: &str = "a valid root slot of the volume holds a session at or above the one this run took from the soak store in the state directory's soak-store directory, so that store is not the one that last attached the volume. On a device that one host reaches this run wrote nothing to the volume, and a further run under this store raises the store's attempt by one: it is refused the same way until that attempt passes both roots, and then it opens the volume cold. Restore the soak-store of the state directory that last attached the volume, or bind a replacement volume into a new state directory; zeroing the root slots leaves its payload records under sessions a new store would issue again";
    let shared = |failure: SoakFailure| failure.remedy(Reach::Shared);
    let outcomes = [
        (MetadataOutcome::FormatMismatch, SHARED_MISMATCH),
        (MetadataOutcome::StaleSession, STALE_SESSION),
        (MetadataOutcome::BlankDevice, KEEP),
        (MetadataOutcome::OtherDevice, OTHER_STORE),
        (MetadataOutcome::Bootstrapping, KEEP),
        (MetadataOutcome::Unformatted, HELD_BACK),
        (MetadataOutcome::Open, KEEP),
        (MetadataOutcome::SlotUnreadable { slot: Slot::A }, KEEP),
        (MetadataOutcome::TiedRoots, KEEP),
        (MetadataOutcome::EntropyUnavailable, KEEP),
        (MetadataOutcome::MetadataFailed, KEEP),
        (MetadataOutcome::Collided, KEEP),
    ];
    for (outcome, expected) in outcomes {
        let failure = SoakFailure::Metadata { outcome };
        assert_eq!(shared(failure), expected, "{outcome:?}");
    }
    for reach in [Reach::Instance, Reach::Attached] {
        let remedy = |outcome| SoakFailure::Metadata { outcome }.remedy(reach);
        let mismatch = remedy(MetadataOutcome::FormatMismatch);
        let added = mismatch.strip_prefix(FORMAT_MISMATCH);
        assert!(
            added.is_some_and(|added| added.starts_with(". On a single-reach device")),
            "{reach:?}: {mismatch}"
        );
        let blank = remedy(MetadataOutcome::BlankDevice);
        assert!(
            blank.contains("restore the volume the store last attached, or replace the volume"),
            "{reach:?}: {blank}"
        );
        assert_eq!(
            remedy(MetadataOutcome::StaleSession),
            STALE_SINGLE,
            "{reach:?}"
        );
        assert_eq!(remedy(MetadataOutcome::OtherDevice), KEEP, "{reach:?}");
    }
}

const AHEAD: &str = "the steps of RB-bind-volume, \"What the run leaves on the volume\", come first, ahead of a further run and ahead of giving the volume away. A further run starts only where they allow it: ";

#[derive(Debug, Clone, Copy)]
enum Act {
    Rerun,
    Step(&'static str),
    Keep,
}

fn kind(failure: &SoakFailure) -> usize {
    match failure {
        SoakFailure::Bytes { .. } => 0,
        SoakFailure::Cancelled { .. } => 1,
        SoakFailure::Stalled { .. } => 2,
        SoakFailure::Missing { .. } => 3,
        SoakFailure::Read { .. } => 4,
        SoakFailure::Refused { .. } => 5,
        SoakFailure::Begin { .. } => 6,
        SoakFailure::Fill { .. } => 7,
        SoakFailure::Lookup { .. } => 8,
        SoakFailure::Invalidate { .. } => 9,
        SoakFailure::Coverage { .. } => 10,
        SoakFailure::Credits { .. } => 11,
        SoakFailure::Untracked => 12,
        SoakFailure::Inconclusive => 13,
        SoakFailure::Metadata { .. } => 14,
        SoakFailure::Withheld => 15,
        SoakFailure::NeverServing => 16,
        SoakFailure::Maintenance { .. } => 17,
        SoakFailure::Interrupted => 18,
        SoakFailure::Receipt { .. } => 19,
        SoakFailure::Withdrawn { .. } => 20,
        SoakFailure::Records { .. } => 21,
        SoakFailure::Unrenewed { .. } => 22,
        SoakFailure::Label => 23,
    }
}

#[test]
fn each_of_the_24_kinds_prints_its_failure_a_cause_sentence_and_an_act_of_its_class() {
    use crate::failover::records::Reach;
    use crate::failover::report::StoreClass;
    use crate::storage::store::StoreError;
    use crate::storage::{CoverageError, MetadataOutcome, ReadOp, ReadStatus};
    let op = ReadOp {
        slot: 7,
        generation: 19,
    };
    let unavailable = StoreError::Unavailable;
    let full = std::io::Error::from_raw_os_error(libc::ENOSPC);
    let metadata = |outcome| SoakFailure::Metadata { outcome };
    let fill = |cause| SoakFailure::Fill { key: 2, cause };
    let (run, id) = (5, 11);
    let rows = [
        (
            SoakFailure::Bytes {
                key: 2,
                generation: 9,
            },
            Act::Keep,
        ),
        (SoakFailure::Cancelled { run, id, op }, Act::Keep),
        (
            SoakFailure::Stalled {
                run,
                id,
                op,
                deadline: 13,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Missing {
                key: 2,
                generation: 9,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Read {
                key: 2,
                status: ReadStatus::DeviceError,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Refused {
                key: 2,
                refusal: ReadRefusal::Lost,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Begin {
                key: 2,
                error: BeginError::Corrupt,
            },
            Act::Keep,
        ),
        (fill(FillCause::Admission), Act::Keep),
        (fill(FillCause::Reservation), Act::Keep),
        (fill(FillCause::Receive), Act::Keep),
        (fill(FillCause::Write), Act::Keep),
        (fill(FillCause::Overdue), Act::Keep),
        (fill(FillCause::Publication), Act::Keep),
        (
            SoakFailure::Lookup {
                key: 2,
                error: LookupError::ClockUnavailable,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Invalidate {
                key: 2,
                error: InvalidateError::Corrupt,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Coverage {
                error: CoverageError::Closed,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Credits {
                leases: 2,
                reported: Some(3),
            },
            Act::Keep,
        ),
        (
            SoakFailure::Credits {
                leases: 2,
                reported: None,
            },
            Act::Keep,
        ),
        (SoakFailure::Untracked, Act::Keep),
        (SoakFailure::Inconclusive, Act::Rerun),
        (
            metadata(MetadataOutcome::FormatMismatch),
            Act::Step("Zeroing the root area, the volume's first 32768 bytes"),
        ),
        (
            metadata(MetadataOutcome::StaleSession),
            Act::Step(
                "Restore the soak-store of the state directory that last attached the volume",
            ),
        ),
        (metadata(MetadataOutcome::MetadataFailed), Act::Keep),
        (SoakFailure::Withheld, Act::Keep),
        (SoakFailure::NeverServing, Act::Rerun),
        (
            SoakFailure::Maintenance {
                contended: 1,
                clock_unavailable: true,
            },
            Act::Keep,
        ),
        (SoakFailure::Interrupted, Act::Rerun),
        (
            SoakFailure::Receipt {
                error: ReceiptError::of(&full),
                withdrawn: None,
            },
            Act::Step(
                "Clear the cause the line above names: give the receipt's file system room, make the receipt writable, or give its pipe a reader that stays. Then run again once this process has exited. Where the receipt is a file, give that run a receipt path of its own: a run at this path replaces what this run wrote, and it is refused while the file of this receipt's name with .partial behind it stands",
            ),
        ),
        (
            SoakFailure::Receipt {
                error: ReceiptError::of(&full),
                withdrawn: Some(crate::failover::serving::Cause::Unheld),
            },
            Act::Keep,
        ),
        (
            SoakFailure::Withdrawn {
                cause: crate::failover::serving::Cause::Unheld,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Records {
                class: StoreClass::from(&unavailable),
                error: unavailable,
            },
            Act::Keep,
        ),
        (
            SoakFailure::Unrenewed {
                reads: 3,
                store: None,
            },
            Act::Keep,
        ),
        (SoakFailure::Label, Act::Keep),
    ];
    let mut covered = [false; 24];
    let mut causes = std::collections::BTreeSet::new();
    for (failure, act) in rows {
        covered[kind(&failure)] = true;
        let unwritten_alone = matches!(
            failure,
            SoakFailure::Receipt {
                withdrawn: None,
                ..
            }
        );
        assert_eq!(
            failure.reruns(),
            matches!(act, Act::Rerun) || unwritten_alone,
            "{failure:?}: the act is a rerun for the three kinds whose remedy says so and for a failed \
             receipt line with no withdrawal, whose step ends in a rerun"
        );
        for reach in [Reach::Shared, Reach::Instance, Reach::Attached] {
            let receipt = std::path::Path::new("/receipts/soak");
            let (status, printed) =
                crate::soak::soak_status(Ok(Some((failure, reach, None))), receipt);
            let printed = printed.expect("a failure prints its lines");
            let lines: Vec<&str> = printed.lines().collect();
            let named = matches!(failure, SoakFailure::Receipt { .. });
            assert_eq!(
                (status, lines.len()),
                (1, 3 + usize::from(named)),
                "{printed}"
            );
            assert_eq!(
                lines.get(3).is_some_and(|last| last.contains(
                    "the receipt \"/receipts/soak\" is not confirmed as this run's whole receipt"
                )),
                named,
                "a failed receipt line alone adds the line that names the receipt: {printed}"
            );
            assert_eq!(lines[0], format!("kestrike-soak: {failure:?}"));
            let cause = lines[1]
                .strip_prefix("kestrike-soak: cause: ")
                .unwrap_or_else(|| panic!("the second line states the cause: {printed}"));
            assert!(
                cause.len() > 20 && cause != format!("{failure:?}"),
                "a sentence, apart from the debug form: {printed}"
            );
            causes.insert(cause.to_owned());
            let remedy = lines[2]
                .strip_prefix("kestrike-soak: remedy: ")
                .unwrap_or_else(|| panic!("the third line states the act: {printed}"));
            let shared = reach == Reach::Shared;
            let behind = remedy.strip_prefix(AHEAD);
            assert_eq!(
                behind.is_some(),
                shared && failure.reruns(),
                "the steps stand ahead of each rerun on a shared reach alone: {printed}"
            );
            let remedy = behind.unwrap_or(remedy);
            let stale =
                matches!(act, Act::Step(step) if step.starts_with("Restore the soak-store"));
            let act = match shared && stale {
                true => Act::Step(
                    ", with no run, bind or owner at work on the state directory, and where no line of this run says that the label record could not be marked, restore whole, into an absent soak-store, the copy of this soak-store made behind the last run that opened the volume, and, only once `sync -f` on that soak-store has exited 0, start one soak from this same state directory",
                ),
                false => act,
            };
            match act {
                Act::Rerun => assert!(
                    remedy.starts_with("this run proves nothing about the volume")
                        && remedy.contains("run the soak again")
                        && remedy.ends_with(" once this process has exited, and with a receipt path of its own, since a run that concludes at the same receipt path replaces the receipt"),
                    "{failure:?}: {remedy}"
                ),
                Act::Step(step) => {
                    let guarded = "Then, only where the steps of RB-bind-volume allow a further run, run again";
                    let step = match shared {
                        true => step.replace("Then run again", guarded),
                        false => step.to_owned(),
                    };
                    assert!(
                        remedy.contains(&step)
                            && !remedy.contains("proves nothing")
                            && !remedy.contains("as they stand"),
                        "{failure:?}: {remedy}"
                    );
                }
                Act::Keep => assert_eq!(remedy, KEEP, "{failure:?}"),
            }
        }
    }
    assert_eq!(covered, [true; 24], "a row for each kind");
    assert_eq!(causes.len(), rows.len(), "each row words its own cause");
}

#[test]
fn each_metadata_outcome_words_its_own_cause_apart_from_its_value() {
    use crate::failover::records::Reach;
    use crate::storage::{GateRefusal, GateStep, LoadRefusal, MetadataOutcome, Slot};
    let outcomes = [
        (
            MetadataOutcome::Bootstrapping,
            "the bootstrap had not ended, waiting for serving authority, probing the root slots, writing its first roots or loading, or a stop or the volume's loss ended it with no evidence of whether a root write landed",
        ),
        (
            MetadataOutcome::Unformatted,
            "both root slots decode invalid, and the volume was not formatted",
        ),
        (
            MetadataOutcome::Open,
            "the volume stood open: both first roots are persisted, or a warm load committed its readiness",
        ),
        (
            MetadataOutcome::SlotUnreadable { slot: Slot::A },
            "the read of that root slot ended in a failure or a stop, or the command table refused its submit for good",
        ),
        (
            MetadataOutcome::Unsupported {
                slot: Slot::B,
                version: 0x8004,
            },
            "that root slot holds a block of the encoding version shown, which this build reads as foreign or damaged",
        ),
        (
            MetadataOutcome::FormatMismatch,
            "the root slots hold roots of two formats, or a slot records another layout than this build's",
        ),
        (
            MetadataOutcome::TiedRoots,
            "both root slots hold roots of one generation and root sequence whose other fields differ",
        ),
        (
            MetadataOutcome::StaleSession,
            "a valid root slot holds a session at or above the one this run took from its soak store",
        ),
        (
            MetadataOutcome::Unfenced(GateRefusal::ForeignHolder),
            "the attach was refused at its gate, ahead of any command to the medium: another registrant holds the volume's reservation",
        ),
        (
            MetadataOutcome::Unfenced(GateRefusal::CommandFailed(GateStep::Acquire)),
            "the attach was refused at its gate, ahead of any command to the medium: that command was refused, failed or had no answer within KESTRIKE_T_PA, a count of microseconds",
        ),
        (
            MetadataOutcome::Unfenced(GateRefusal::AuthorityLost),
            "the attach was refused at its gate, ahead of any command to the medium: the serving authority was lost while the gate ran, as where its Report had no answer within KESTRIKE_T_REPORT, a count of microseconds",
        ),
        (
            MetadataOutcome::Unfenced(GateRefusal::CommandFailed(GateStep::Report)),
            "the attach was refused at its gate for the reason shown, ahead of any command to the medium",
        ),
        (
            MetadataOutcome::EntropyUnavailable,
            "the format drew no entropy",
        ),
        (
            MetadataOutcome::MetadataFailed,
            "a metadata write or the warm load failed for good",
        ),
        (
            MetadataOutcome::Collided,
            "two restored keys share one fingerprint",
        ),
        (
            MetadataOutcome::ForeignFormat {
                slot: Slot::A,
                version: 0x8004,
            },
            "that root slot holds a whole root of the encoding version shown, which this build refuses, and neither slot holds a root of this build's version: another build formatted the volume",
        ),
        (
            MetadataOutcome::Unloadable(LoadRefusal::Unreadable),
            "the warm load refused for the reason shown, ahead of any device or record write",
        ),
        (
            MetadataOutcome::OtherDevice,
            "a valid root carries another format ID than the soak store's label, or stands under a soak store that holds no label",
        ),
        (
            MetadataOutcome::BlankDevice,
            "both root slots decode invalid under a committed label of the soak store",
        ),
    ];
    let mut sentences = std::collections::BTreeSet::new();
    for (outcome, clause) in outcomes {
        let failure = SoakFailure::Metadata { outcome };
        let receipt = std::path::Path::new("/receipts/soak");
        let (status, printed) =
            crate::soak::soak_status(Ok(Some((failure, Reach::Shared, None))), receipt);
        let printed = printed.expect("a failure prints its lines");
        let cause = printed
            .lines()
            .nth(1)
            .and_then(|line| line.strip_prefix("kestrike-soak: cause: "))
            .unwrap_or_else(|| panic!("the second line states the cause: {printed}"))
            .to_owned();
        let value = format!("{outcome:?}");
        assert_eq!(status, 1, "{printed}");
        assert_eq!(
            cause,
            format!("the volume's metadata ended {value}: {clause}"),
            "the cause line names the outcome and states its clause"
        );
        sentences.insert(cause.replace(&value, "<outcome>"));
    }
    assert_eq!(
        sentences.len(),
        outcomes.len(),
        "each outcome's cause line holds a sentence of its own beside its value: {sentences:#?}"
    );
    let [register, acquire] = [GateStep::Register, GateStep::Acquire].map(|step| {
        let outcome = MetadataOutcome::Unfenced(GateRefusal::CommandFailed(step));
        SoakFailure::Metadata { outcome }.to_string()
    });
    assert_eq!(register.replace("(Register)", "(Acquire)"), acquire);
}
