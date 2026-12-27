//! Tests that a pick polls only the I/O qpair while statistics work is pending, and that
//! `Disk::service` does the statistics work, one step per call.
//!
//! `driven` builds one `SpdkDisk<Scripted>` over the namespace the fixture scripts as the one it accepted and,
//! when `request` is set, asks for a reading through
//! `StatisticsHandle::request`. It then runs `PICKS` picks, each after an accepted read, in three phases:
//! with the request pending and no log-page command submitted, with the command outstanding, and after the
//! reading is published. A `Disk::service` call follows the first phase, a second one the second phase, and
//! a third one the second service call. After every step `driven` cuts the Scripted fixture's call log,
//! so each step's native calls are checked alone, and reads the sequence of the latest published reading.
//!
//! The fixture's page is private to `disk_tests`, so the admin poll completes the command over a zeroed
//! page; the tests check the call log and the reading's sequence, which need no page.
//!
//! Every value is read into `Seen` and the driver is let go before a test asserts. A premise that fails
//! to form is reported under the premise's name, apart from the check of a pick's or a service call's
//! native calls.

use std::ptr::NonNull;

use super::super::disk::{CommandToken, CompletionSink, Disk, DmaRange};
use super::super::geometry::DeviceRange;
use super::disk::{PICKS_PER_REMOVAL_READ, SpdkDisk};
use super::disk_tests::{Call, Scripted, calls, limits, script_accepted};

/// The native calls of a service call that polls an outstanding log-page command: the admin poll, the failure
/// flag behind it, and the read of SPDK's cached namespace that holds it to the one the attach accepted.
const POLLED: [Call; 7] = [
    Call::Admin,
    Call::Failed,
    Call::ControllerData,
    Call::ActiveNamespace,
    Call::Namespace,
    Call::NamespaceData,
    Call::NamespaceFacts,
];

/// The native calls of the service call that publishes a statistics page: [`POLLED`], then the submit of the
/// driver's own read of the Changed Namespace List with the failure flag behind it.
const PUBLISHED: [Call; 9] = [
    Call::Admin,
    Call::Failed,
    Call::ControllerData,
    Call::ActiveNamespace,
    Call::Namespace,
    Call::NamespaceData,
    Call::NamespaceFacts,
    Call::ChangedList,
    Call::Failed,
];

/// Each phase spans one removal-flag read period. Each pick follows one accepted read.
const PICKS: u64 = PICKS_PER_REMOVAL_READ as u64;

/// One phase of picks: the native calls they logged, how many returned exactly their own read's
/// completion, and the sequence of the latest reading after the phase.
#[derive(Debug, PartialEq, Eq)]
struct Phase {
    calls: Vec<Call>,
    completed: u64,
    reading: Option<u64>,
}

/// One `Disk::service` call: the native calls it logged and the sequence of the latest reading after it.
#[derive(Debug, PartialEq, Eq)]
struct Service {
    calls: Vec<Call>,
    reading: Option<u64>,
}

/// What each step of `driven` logged, in step order.
#[derive(Debug)]
struct Seen {
    /// Native calls the fixture logged before the first pick.
    at_start: Vec<Call>,
    /// Picks with the request pending and no log-page command submitted.
    pending: Phase,
    first: Service,
    /// Picks with the log-page command outstanding.
    outstanding: Phase,
    second: Service,
    third: Service,
    /// Picks after the reading is published.
    published: Phase,
}

/// The fixture's call log from `from` on, and the log's new length.
fn cut(from: usize) -> (Vec<Call>, usize) {
    let log = calls();
    (log[from..].to_vec(), log.len())
}

/// The steps the header describes over one scripted driver, with a statistics request when `request` is
/// set.
fn driven(address: &str, request: bool) -> Seen {
    let mut disk = SpdkDisk::<Scripted>::scripted(address, limits(8));
    script_accepted();
    let handle = disk.statistics();
    if request {
        handle.request();
    }
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096);
    disk.mark_verified(memory);
    let device = DeviceRange::new(0, 4096).unwrap();
    let reading = || handle.latest().map(|reading| reading.sequence);

    let (at_start, mut mark) = cut(0);
    let mut out = Vec::with_capacity(1);
    let mut picks = |disk: &mut SpdkDisk<'_, Scripted>, mark: &mut usize, phase: u64| {
        let mut completed = 0;
        for pick in 0..PICKS {
            let token = CommandToken::from_raw(phase * PICKS + pick);
            // SAFETY: the scripted native layer never touches `memory`.
            let accepted = unsafe { disk.submit_read(token, device, memory) }.is_ok();
            out.clear();
            disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
            completed += u64::from(accepted && out.len() == 1 && out[0].token == token);
        }
        let (calls, end) = cut(*mark);
        *mark = end;
        Phase {
            calls,
            completed,
            reading: reading(),
        }
    };
    let service = |disk: &mut SpdkDisk<'_, Scripted>, mark: &mut usize| {
        disk.service();
        let (calls, end) = cut(*mark);
        *mark = end;
        Service {
            calls,
            reading: reading(),
        }
    };

    let pending = picks(&mut disk, &mut mark, 0);
    let first = service(&mut disk, &mut mark);
    let outstanding = picks(&mut disk, &mut mark, 1);
    let second = service(&mut disk, &mut mark);
    let third = service(&mut disk, &mut mark);
    let published = picks(&mut disk, &mut mark, 2);
    Seen {
        at_start,
        pending,
        first,
        outstanding,
        second,
        third,
        published,
    }
}

/// `io_only` checks phase-wide call kinds and totals, including exactly one removal-flag read (`Call::Requested`).
fn io_only(calls: &[Call]) -> bool {
    let count = |kind: Call| calls.iter().filter(|&&call| call == kind).count() as u64;
    calls.iter().copied().all(Call::of_an_io_pick)
        && count(Call::Submit) == PICKS
        && count(Call::Poll) >= PICKS
        && count(Call::Requested) == 1
}

/// With a request pending and with the log-page command outstanding, every pick completes its read and
/// logs only I/O-queue calls: no log-page submit, no admin poll, and no reading published by a pick.
#[test]
fn a_pick_polls_only_the_io_qpair_while_statistics_work_is_pending() {
    let seen = driven("scripted:picks-pending", true);

    assert_eq!(
        (seen.pending.completed, seen.outstanding.completed),
        (PICKS, PICKS),
        "premise: every pick returns the completion of the read accepted before it: {seen:?}"
    );
    assert_eq!(
        seen.first.calls,
        [Call::LogPage, Call::Failed],
        "premise: the request was pending through the first phase; the first service call submits it"
    );
    assert_eq!(
        seen.second.calls, PUBLISHED,
        "premise: the command was outstanding through the second phase; the second service call polls it"
    );

    assert!(
        io_only(&seen.pending.calls),
        "a pick with a statistics request pending polls only the I/O qpair: {:?}",
        seen.pending.calls
    );
    assert!(
        io_only(&seen.outstanding.calls),
        "a pick with the log-page command outstanding polls only the I/O qpair: {:?}",
        seen.outstanding.calls
    );
    assert_eq!(
        (seen.pending.reading, seen.outstanding.reading),
        (None, None),
        "no pick publishes a reading"
    );
}

/// Each service call does one step of the statistics work: the first submits the log-page command, the
/// second polls the admin queue once, publishes reading 1 and submits the driver's read of the Changed
/// Namespace List, and the third polls the admin queue once more, for that read, and publishes nothing. Picks
/// after the reading still log only I/O-queue calls.
#[test]
fn service_submits_the_log_page_command_then_polls_the_admin_queue_once_per_call() {
    let seen = driven("scripted:service-steps", true);

    assert!(
        io_only(&seen.pending.calls) && seen.pending.reading.is_none(),
        "premise: the picks before the first service call left the request pending: {seen:?}"
    );

    assert_eq!(
        (seen.first.calls.as_slice(), seen.first.reading),
        ([Call::LogPage, Call::Failed].as_slice(), None),
        "the first service call submits the log-page command and publishes nothing"
    );
    assert_eq!(
        (seen.second.calls.as_slice(), seen.second.reading),
        (PUBLISHED.as_slice(), Some(1)),
        "the next service call polls the admin queue once, reads the cached namespace, publishes reading 1 and submits the list read"
    );
    assert_eq!(
        (seen.third.calls.as_slice(), seen.third.reading),
        (POLLED.as_slice(), Some(1)),
        "a service call with the list read outstanding polls the admin queue once and publishes no reading"
    );
    assert!(
        io_only(&seen.published.calls) && seen.published.reading == Some(1),
        "picks after the reading poll only the I/O qpair: {:?}",
        seen.published
    );
}

/// The same steps with no statistics request: picks log only I/O-queue calls, the service calls make no
/// native call, and no reading is published.
#[test]
fn with_no_request_neither_picks_nor_service_touch_the_admin_queue() {
    let seen = driven("scripted:no-request", false);

    assert_eq!(
        (
            seen.pending.completed,
            seen.outstanding.completed,
            seen.published.completed
        ),
        (PICKS, PICKS, PICKS),
        "premise: every pick returns the completion of the read accepted before it: {seen:?}"
    );

    for phase in [&seen.pending, &seen.outstanding, &seen.published] {
        assert!(
            io_only(&phase.calls) && phase.reading.is_none(),
            "a pick polls only the I/O qpair: {phase:?}"
        );
    }
    for service in [&seen.first, &seen.second, &seen.third] {
        assert_eq!(
            (service.calls.as_slice(), service.reading),
            ([].as_slice(), None),
            "a service call submits the log-page command only once a handle asked for it"
        );
    }
    assert!(
        !seen
            .at_start
            .iter()
            .any(|call| matches!(call, Call::LogPage | Call::Admin)),
        "the fixture's setup logged no statistics call: {:?}",
        seen.at_start
    );
}
