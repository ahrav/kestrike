//! These cases exercise both settings of the scripted driver's hold on write terminals behind a Flush.

use std::ptr::NonNull;

use super::super::super::ledger::EngineBudget;
use super::super::acceptance::assume_supplies;
use super::super::disk::{
    CommandToken, CompletionSink, Disk, DmaRange, QuiesceStatus, RefusalReason, SubmitRefusal,
};
use super::super::geometry::DeviceRange;
use super::super::status::{Classification, ControllerEvent, DeviceStatus};
use super::super::{
    CommandTable, PoolKind, QuiesceProgress, Quiesced, Refusal, TableError, Terminal,
};
use super::attach_tests::{CONFIG, own};
use super::disk::{SpdkAttachError, SpdkDisk, hold_behind_flush};
use super::disk_tests::{ABORTED_BY_REQUEST, Answer, Call, SCRIPT, Scripted, calls, count};
use super::limits::LimitsError;
use super::outstanding_tests::arena;
use super::staging::Hold;
use super::{Live, recorded_attach};
use crate::bind::DeviceKind;
use crate::bind::authority_tests::Setup;
use crate::native::{ArenaRegistration, Environment, registration_tests};
use crate::storage::ReservationLimits;

const CD02: (u16, u16) = (0x1d0f, 0xcd02);
const EBS: usize = 0;
const NVME_CD01: usize = 1;
const HDD_CD02: usize = 2;
const HDD_8061: usize = 3;
const LEN: u32 = 4096;
const INTERNAL_ERROR: u16 = 0x0006 << 1;
const DATA_TRANSFER_ERROR: u16 = 0x0004 << 1;
const SQ_DELETION: u16 = 0x0008 << 1;

fn setup(row: usize, bdf: &str, entries: u32) -> Setup {
    let setup = recorded_attach(row, Live::Recorded, bdf);
    SCRIPT.with_borrow_mut(|script| {
        let facts = script
            .facts
            .as_mut()
            .expect("the recorded row scripts its facts");
        facts.max_queue_size = entries;
    });
    setup
}

fn attach<'l>(
    setup: &'l Setup,
    registration: &mut ArenaRegistration<'_>,
) -> Result<SpdkDisk<'l, Scripted>, SpdkAttachError> {
    SpdkDisk::<Scripted>::attach_without_authority(
        setup.host(),
        &setup.lock,
        registration,
        CONFIG,
        own(),
        ReservationLimits::new(2, 2, 10, 10).unwrap(),
    )
}

const SLOTS: usize = 16;

struct Page(NonNull<u8>);

impl Page {
    fn new() -> Self {
        let backing = Box::leak(vec![0u8; SLOTS * LEN as usize].into_boxed_slice());
        Self(NonNull::from(backing).cast())
    }

    fn slot(&self, token: u64) -> DmaRange {
        let index = usize::try_from(token).unwrap();
        assert!(index < SLOTS, "token {token} has no slot");
        let offset = index * LEN as usize;
        let addr = NonNull::new(self.0.as_ptr().wrapping_add(offset)).unwrap();
        DmaRange::new(addr, offset, LEN)
    }
}

fn device(block: u64) -> DeviceRange {
    DeviceRange::new(block * u64::from(LEN), LEN).unwrap()
}

fn write(disk: &mut SpdkDisk<'_, Scripted>, page: &mut Page, token: u64) -> usize {
    // SAFETY: the scripted native layer never touches the page.
    unsafe {
        disk.submit_write(
            CommandToken::from_raw(token),
            device(token),
            page.slot(token),
        )
    }
    .unwrap();
    SCRIPT.with_borrow(|script| script.submits.len() - 1)
}

fn read(disk: &mut SpdkDisk<'_, Scripted>, page: &mut Page, token: u64) {
    try_read(disk, page, token).unwrap();
}

fn try_read(
    disk: &mut SpdkDisk<'_, Scripted>,
    page: &mut Page,
    token: u64,
) -> Result<(), SubmitRefusal> {
    // SAFETY: the scripted native layer never touches the page.
    unsafe {
        disk.submit_read(
            CommandToken::from_raw(token),
            device(token),
            page.slot(token),
        )
    }
}

fn pick(disk: &mut SpdkDisk<'_, Scripted>) -> Vec<(u64, u16)> {
    pick_within(disk, 8)
}

fn pick_within(disk: &mut SpdkDisk<'_, Scripted>, room: usize) -> Vec<(u64, u16)> {
    let mut out = Vec::with_capacity(room);
    disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    out.iter()
        .map(|completion| match completion.status {
            DeviceStatus::Nvme(raw) => (completion.token.raw(), raw),
            other => panic!("the driver passes NVMe status raw: {other:?}"),
        })
        .collect()
}

fn stop(disk: &mut SpdkDisk<'_, Scripted>, mut registration: ArenaRegistration<'_>) {
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(disk.detach(&registration_tests::undone(registration)));
}

fn hold(disk: &mut SpdkDisk<'_, Scripted>) -> Hold {
    disk.flush_hold()
}

fn finishing(counts: &[usize]) {
    SCRIPT.with_borrow_mut(|script| script.finished.extend(counts));
}

/// The script log must show that the driver staged the write terminal for `submission` before submitting a Flush.
/// The Flush's callback must report a success status inside a certifying completion poll.
/// A certifying poll returns a non-negative count, and the very next call reads the failure flag as false.
fn behind_a_covering_flush(submission: usize) -> Result<(), &'static str> {
    let log = calls();
    let submitted = (log.iter().enumerate())
        .filter(|&(_, &call)| call == Call::Flush)
        .map(|(at, _)| at);
    SCRIPT.with_borrow(|script| {
        let staged =
            |index: usize| (script.origins.iter()).find(|origin| origin.submission == Some(index));
        let succeeded = |status: Option<u16>| {
            status.is_some_and(|raw| DeviceStatus::Nvme(raw).classify(0) == Classification::Success)
        };
        let certifying = |call: usize| {
            (script.answers.iter())
                .any(|&(at, answer)| at == call && matches!(answer, Answer::Rc(rc) if rc >= 0))
                && script.answers.contains(&(call + 1, Answer::Failed(false)))
        };
        let written = staged(submission)
            .expect("a delivered write has a callback")
            .call;
        let completed: Vec<usize> = (script.submits.iter().enumerate())
            .filter(|(_, submit)| submit.call == Call::Flush)
            .zip(submitted)
            .filter(|((_, submit), _)| submit.rc == 0)
            .filter_map(|((index, _), at)| {
                let done = staged(index).filter(|origin| {
                    succeeded(origin.status)
                        && origin.inside == Call::Poll
                        && certifying(origin.call)
                })?;
                (done.call > written).then_some(at)
            })
            .collect();
        if completed.iter().any(|&at| at > written) {
            Ok(())
        } else if completed.is_empty() {
            Err("no written terminal before a Flush completes")
        } else {
            Err("a Flush covers only the write terminals staged before its submit")
        }
    })
}

/// `Plant` selects which violation of the hold the test injects between picks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plant {
    Nothing,
    /// Before each pick, `DeliverAhead` certifies held terminals so the pick can deliver a write before its Flush
    /// completes.
    DeliverAhead,
    /// After the second write's terminal is staged, `CoverLater` widens the outstanding Flush's cover to include it.
    CoverLater,
}

/// The second write completes between the first Flush's submit and its completion, so it must wait for the second
/// Flush.
fn written_only_behind_a_covering_flush(bdf: &str, plant: Plant) {
    let setup = setup(HDD_CD02, bdf, 256);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let _hold = hold_behind_flush(DeviceKind::Hdd, CD02);
    let _supplies = assume_supplies(DeviceKind::Hdd);
    let mut disk = attach(&setup, &mut registration).unwrap();
    assert_eq!(hold(&mut disk), Hold::BehindFlush);
    let mut page = Page::new();
    disk.mark_verified(page.slot(0));
    let writes = [
        write(&mut disk, &mut page, 1),
        write(&mut disk, &mut page, 2),
    ];
    finishing(&[1, 1, 1, 1]);
    let mut delivered = Vec::new();
    for turn in 0..4 {
        if plant == Plant::DeliverAhead {
            disk.certify_held();
        }
        let out = pick(&mut disk);
        for &(token, status) in &out {
            assert_eq!(status, 0, "turn {turn}");
            behind_a_covering_flush(writes[token as usize - 1])
                .unwrap_or_else(|broken| panic!("{broken}"));
        }
        delivered.push(out);
        if turn == 1 && plant == Plant::CoverLater {
            disk.cover_staged();
        }
    }
    assert_eq!(
        delivered,
        [vec![], vec![], vec![(1, 0)], vec![(2, 0)]],
        "the write staged while the first Flush was outstanding is held for the second"
    );
    assert_eq!(count(Call::Flush), 2);
    stop(&mut disk, registration);
}

#[test]
fn a_written_terminal_is_delivered_only_behind_a_flush_submitted_after_its_staging() {
    written_only_behind_a_covering_flush("0000:c2:00.1", Plant::Nothing);
}

#[test]
#[should_panic(expected = "no written terminal before a Flush completes")]
fn negative_control_a_delivery_ahead_of_the_flush_hands_over_a_held_write() {
    written_only_behind_a_covering_flush("0000:c2:00.2", Plant::DeliverAhead);
}

#[test]
#[should_panic(expected = "a Flush covers only the write terminals staged before its submit")]
fn negative_control_a_cover_that_takes_a_later_write_releases_it_early() {
    written_only_behind_a_covering_flush("0000:c2:00.3", Plant::CoverLater);
}

fn attached(
    row: usize,
    bdf: &str,
    entries: u32,
    holding: bool,
    case: impl FnOnce(&mut SpdkDisk<'_, Scripted>, &mut Page),
) {
    let setup = setup(row, bdf, entries);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let _hold = holding.then(|| hold_behind_flush(DeviceKind::Hdd, CD02));
    let kind = [
        DeviceKind::Ebs,
        DeviceKind::Nvme,
        DeviceKind::Hdd,
        DeviceKind::Hdd,
    ][row];
    let _supplies = (row != EBS).then(|| assume_supplies(kind));
    let mut disk = attach(&setup, &mut registration).unwrap();
    let expected = if holding && row == HDD_CD02 {
        Hold::BehindFlush
    } else {
        Hold::Off
    };
    assert_eq!(hold(&mut disk), expected);
    let mut page = Page::new();
    disk.mark_verified(page.slot(0));
    case(&mut disk, &mut page);
    stop(&mut disk, registration);
}

fn holding(bdf: &str, case: impl FnOnce(&mut SpdkDisk<'_, Scripted>, &mut Page)) {
    attached(HDD_CD02, bdf, 256, true, case);
}

fn calls_since(mark: usize) -> Vec<Call> {
    calls().split_off(mark)
}

#[test]
fn the_pick_submits_a_flush_on_the_attached_namespace_before_its_poll_once_a_write_is_held() {
    holding("0000:c2:01.0", |disk, page| {
        let written = write(disk, page, 1);
        assert_eq!(pick(disk), [], "a held write waits for its Flush");
        let mark = calls().len();
        assert_eq!(pick(disk), [(1, 0)]);
        assert_eq!(
            calls_since(mark),
            [Call::Flush, Call::Failed, Call::Poll, Call::Failed],
            "the Flush goes through the guard of the driver's other submits, ahead of the poll"
        );
        SCRIPT.with_borrow(|script| {
            let flush = script
                .submits
                .iter()
                .find(|submit| submit.call == Call::Flush);
            let flush = flush.expect("one Flush submitted");
            let write = script.submits[written];
            assert_eq!((flush.ns, flush.qpair), (write.ns, write.qpair));
            assert_eq!(
                flush.qpair,
                super::disk::SCRIPTED_QPAIR,
                "the Flush runs on the allocated I/O qpair"
            );
            assert_ne!(
                flush.ns,
                script
                    .connected_ctrlr
                    .expect("the attach connected a controller")
            );
            assert_ne!(
                flush.arg, write.arg,
                "the Flush runs on a callback context of its own"
            );
        });
    });
}

#[test]
fn a_pick_whose_deliveries_fill_its_sink_submits_no_flush() {
    holding("0000:c2:08.4", |disk, page| {
        write(disk, page, 1);
        read(disk, page, 2);
        write(disk, page, 3);
        finishing(&[2, 1, 1]);
        assert_eq!(pick(disk), []);
        assert_eq!(
            pick(disk),
            [],
            "the second write completes behind the first Flush's submit"
        );
        assert_eq!(pick_within(disk, 1), [(1, 0)]);
        let mark = calls().len();
        assert_eq!(pick_within(disk, 1), [(2, 0)]);
        assert_eq!(
            calls_since(mark),
            [],
            "the pick has no room left for a poll, so it leaves the held write's Flush to the next pick"
        );
        assert_eq!(pick(disk), [(3, 0)]);
        assert_eq!(count(Call::Flush), 2);
    });
}

#[test]
fn a_flush_refused_for_want_of_a_request_leaves_the_writes_held_and_the_next_pick_submits_again() {
    holding("0000:c2:01.1", |disk, page| {
        write(disk, page, 1);
        assert_eq!(pick(disk), []);
        SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
        assert_eq!(pick(disk), [], "the refused Flush releases nothing");
        assert_eq!(disk.controller_event(), None);
        assert_eq!(pick(disk), [(1, 0)], "the next pick submits again");
        assert_eq!(count(Call::Flush), 2);
    });
}

#[test]
fn a_flush_refused_on_a_failed_queue_pair_or_with_another_result_turns_the_driver_gone() {
    for (rc, bdf) in [
        (-libc::ENXIO, "0000:c2:01.2"),
        (-libc::EINVAL, "0000:c2:01.3"),
    ] {
        holding(bdf, |disk, page| {
            write(disk, page, 1);
            assert_eq!(pick(disk), []);
            SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(rc));
            assert_eq!(pick(disk), [], "{rc}");
            assert_eq!(pick(disk), [], "{rc}: a gone driver delivers no held write");
            let refused = try_read(disk, page, 2);
            assert_eq!(
                refused.map_err(|refusal| (refusal.reason, refusal.code)),
                Err((RefusalReason::DeviceGone, Some(-rc))),
                "{rc}"
            );
            assert_eq!(count(Call::Flush), 1, "{rc}");
        });
    }
}

#[test]
fn a_failed_flush_fails_each_write_it_covers_with_its_status_and_leaves_the_driver_attached() {
    holding("0000:c2:01.4", |disk, page| {
        let first = write(disk, page, 1);
        write(disk, page, 2);
        assert_eq!(pick(disk), []);
        SCRIPT.with_borrow_mut(|script| script.status.push_back(INTERNAL_ERROR));
        assert_eq!(
            pick(disk),
            [(1, INTERNAL_ERROR), (2, INTERNAL_ERROR)],
            "each covered write carries the status the device gave its Flush"
        );
        assert_eq!(
            behind_a_covering_flush(first),
            Err("no written terminal before a Flush completes"),
            "a Flush that completed with a failure status covers no write"
        );
        assert_eq!(disk.controller_event(), None);
        write(disk, page, 3);
        assert_eq!(pick(disk), []);
        assert_eq!(
            pick(disk),
            [(3, 0)],
            "the driver stays attached and serving"
        );
    });
}

#[test]
fn a_flush_whose_status_sets_only_the_phase_bit_releases_each_write_with_its_own_status() {
    holding("0000:c2:08.5", |disk, page| {
        let first = write(disk, page, 1);
        let second = write(disk, page, 2);
        SCRIPT.with_borrow_mut(|script| script.status.extend([0x0001, 0]));
        assert_eq!(
            pick(disk),
            [],
            "a write whose status sets only the phase bit succeeded and is held"
        );
        SCRIPT.with_borrow_mut(|script| script.status.push_back(0x0001));
        assert_eq!(
            pick(disk),
            [(1, 0x0001), (2, 0)],
            "a Flush whose status sets only the phase bit succeeded, so each write keeps the status the device gave it"
        );
        for written in [first, second] {
            behind_a_covering_flush(written).unwrap_or_else(|broken| panic!("{broken}"));
        }
        assert_eq!(disk.controller_event(), None);
        assert_eq!(count(Call::Flush), 1);
    });
}

#[test]
fn an_aborted_flush_ends_the_incarnation_and_delivers_its_writes_failed() {
    let cases = [
        (ABORTED_BY_REQUEST, ControllerEvent::Abort, "0000:c2:01.5"),
        (SQ_DELETION, ControllerEvent::QueueDelete, "0000:c2:06.5"),
    ];
    for (status, event, bdf) in cases {
        holding(bdf, |disk, page| {
            write(disk, page, 1);
            assert_eq!(pick(disk), []);
            SCRIPT.with_borrow_mut(|script| script.status.push_back(status));
            assert_eq!(pick(disk), [(1, status)]);
            assert_eq!(disk.controller_event(), Some(event));
            assert_eq!(
                try_read(disk, page, 2).map_err(|refusal| refusal.reason),
                Err(RefusalReason::DeviceGone)
            );
        });
    }
}

#[test]
fn a_flush_staged_in_a_poll_that_does_not_certify_releases_nothing_and_turns_the_driver_gone() {
    for (failing, bdf) in [(true, "0000:c2:01.6"), (false, "0000:c2:01.7")] {
        holding(bdf, |disk, page| {
            write(disk, page, 1);
            assert_eq!(pick(disk), []);
            SCRIPT.with_borrow_mut(|script| {
                if failing {
                    script.poll.push_back((-libc::ENXIO, true));
                } else {
                    script.failed.extend([false, true]);
                }
            });
            assert_eq!(pick(disk), []);
            assert_eq!(pick(disk), [], "a gone driver delivers no held write");
            let staged = SCRIPT.with_borrow(|script| {
                (script.origins.iter())
                    .any(|origin| origin.inside == Call::Poll && origin.submission == Some(1))
            });
            assert!(staged, "the Flush's terminal was staged in the poll");
            assert_eq!(
                try_read(disk, page, 2).map_err(|refusal| refusal.reason),
                Err(RefusalReason::DeviceGone)
            );
        });
    }
}

#[test]
fn a_flush_staged_inside_its_submit_turns_the_driver_gone() {
    holding("0000:c2:02.0", |disk, page| {
        write(disk, page, 1);
        assert_eq!(pick(disk), []);
        SCRIPT.with_borrow_mut(|script| script.submit_inline = true);
        assert_eq!(pick(disk), []);
        SCRIPT.with_borrow_mut(|script| script.submit_inline = false);
        assert_eq!(pick(disk), []);
        assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
        assert_eq!(count(Call::Flush), 1);
    });
}

#[test]
fn a_flush_staged_inside_a_log_page_submit_releases_nothing_and_turns_the_driver_gone() {
    holding("0000:c2:08.6", |disk, page| {
        let written = write(disk, page, 1);
        finishing(&[1, 0]);
        assert_eq!(pick(disk), []);
        assert_eq!(pick(disk), [], "the Flush stays outstanding");
        assert_eq!(count(Call::Flush), 1);
        read(disk, page, 2);
        disk.statistics().request();
        SCRIPT.with_borrow_mut(|script| script.log_page_runs_io = 1);
        disk.service();
        let inside = SCRIPT.with_borrow(|script| {
            let flush = (script.submits.iter()).position(|submit| submit.call == Call::Flush);
            (script.origins.iter())
                .find(|origin| origin.submission == flush)
                .map(|origin| origin.inside)
        });
        assert_eq!(
            inside,
            Some(Call::LogPage),
            "the Flush's callback ran inside the log-page submit"
        );
        assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
        assert_eq!(
            pick(disk),
            [],
            "a Flush staged outside a certifying poll releases no write"
        );
        assert_eq!(
            behind_a_covering_flush(written),
            Err("no written terminal before a Flush completes")
        );
        assert_eq!(
            try_read(disk, page, 3).map_err(|refusal| refusal.reason),
            Err(RefusalReason::DeviceGone)
        );
    });
}

#[test]
fn a_flush_that_never_completes_keeps_its_writes_held_on_a_running_driver() {
    holding("0000:c2:02.1", |disk, page| {
        write(disk, page, 1);
        finishing(&[1, 0, 0, 0, 0]);
        for _ in 0..5 {
            assert_eq!(pick(disk), []);
        }
        assert_eq!(count(Call::Flush), 1, "one Flush outstanding at most");
        assert_eq!(disk.controller_event(), None);
        read(disk, page, 2);
    });
}

#[test]
fn a_completion_on_the_flush_record_with_no_flush_outstanding_is_a_stray() {
    holding("0000:c2:02.2", |disk, page| {
        write(disk, page, 1);
        assert_eq!(pick(disk), []);
        assert_eq!(pick(disk), [(1, 0)]);
        let flush = SCRIPT.with_borrow(|script| {
            (script.submits.iter()).position(|submit| submit.call == Call::Flush)
        });
        SCRIPT.with_borrow_mut(|script| script.replay.push_back((flush.unwrap(), Some(0))));
        let later = write(disk, page, 2);
        assert_eq!(
            pick(disk),
            [],
            "the stray completion releases no write staged behind it"
        );
        assert_eq!(disk.witness().strays, 1);
        assert_eq!(disk.controller_event(), None);
        assert_eq!(pick(disk), [(2, 0)]);
        behind_a_covering_flush(later).unwrap_or_else(|broken| panic!("{broken}"));
        assert_eq!(count(Call::Flush), 2);
    });
}

#[test]
fn a_read_and_a_failed_write_staged_behind_a_held_write_wait_for_its_flush_in_order() {
    holding("0000:c2:02.3", |disk, page| {
        write(disk, page, 1);
        read(disk, page, 2);
        write(disk, page, 3);
        SCRIPT.with_borrow_mut(|script| script.status.extend([0, 0, INTERNAL_ERROR]));
        assert_eq!(
            pick(disk),
            [],
            "everything behind the held write waits with it"
        );
        assert_eq!(pick(disk), [(1, 0), (2, 0), (3, INTERNAL_ERROR)]);
        assert_eq!(count(Call::Flush), 1);
    });
}

#[test]
fn a_failed_write_is_never_held() {
    holding("0000:c2:02.4", |disk, page| {
        write(disk, page, 1);
        read(disk, page, 2);
        SCRIPT.with_borrow_mut(|script| script.status.push_back(INTERNAL_ERROR));
        assert_eq!(pick(disk), [(1, INTERNAL_ERROR), (2, 0)]);
        assert_eq!(pick(disk), []);
        assert_eq!(count(Call::Flush), 0);
    });
}

fn table_case(
    bdf: &str,
    case: impl for<'a> FnOnce(
        &mut CommandTable<'a, SpdkDisk<'a, Scripted>>,
        &'a super::super::BufferArena<super::super::super::test_platform::TestPlatform>,
    ),
) {
    table_on(HDD_CD02, bdf, true, case);
}

fn table_on(
    row: usize,
    bdf: &str,
    holding: bool,
    case: impl for<'a> FnOnce(
        &mut CommandTable<'a, SpdkDisk<'a, Scripted>>,
        &'a super::super::BufferArena<super::super::super::test_platform::TestPlatform>,
    ),
) {
    let setup = setup(row, bdf, 256);
    let env = Environment::detached();
    let arena = arena();
    let mut registration = registration_tests::ready(&env, &arena);
    let _hold = holding.then(|| hold_behind_flush(DeviceKind::Hdd, CD02));
    let kind = [
        DeviceKind::Ebs,
        DeviceKind::Nvme,
        DeviceKind::Hdd,
        DeviceKind::Hdd,
    ][row];
    let _supplies = (row != EBS).then(|| assume_supplies(kind));
    let mut disk = attach(&setup, &mut registration).unwrap();
    let expected = if holding && row == HDD_CD02 {
        Hold::BehindFlush
    } else {
        Hold::Off
    };
    assert_eq!(hold(&mut disk), expected);
    let probe = arena.acquire(PoolKind::ReadResponse).unwrap();
    disk.mark_verified(probe.range(LEN).unwrap());
    drop(probe);
    let mut table = CommandTable::new(disk, &arena, 4, &mut EngineBudget::new(usize::MAX))
        .map_err(|(error, _)| error)
        .unwrap();
    case(&mut table, &arena);
}

#[test]
fn the_table_builds_no_written_terminal_before_the_covering_flush() {
    table_case("0000:c2:03.0", |table, arena| {
        let mut submissions = Vec::new();
        for block in 0..2 {
            let buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            let token = table.submit_write(buffer, device(block)).unwrap();
            submissions.push((token, SCRIPT.with_borrow(|script| script.submits.len() - 1)));
        }
        finishing(&[1, 1, 1, 1, 1, 1]);
        let mut written = Vec::new();
        for _ in 0..6 {
            let mut out = Vec::with_capacity(8);
            table.poll(&mut out);
            for terminal in out {
                let Terminal::Written { token, .. } = terminal else {
                    panic!("{terminal:?}");
                };
                let (_, submission) = submissions.iter().find(|(held, _)| *held == token).unwrap();
                behind_a_covering_flush(*submission).unwrap_or_else(|broken| panic!("{broken}"));
                written.push(token);
            }
        }
        assert_eq!(
            written,
            submissions
                .iter()
                .map(|(token, _)| *token)
                .collect::<Vec<_>>()
        );
        assert_eq!(count(Call::Flush), 2);
    });
}

#[test]
fn a_stop_delivers_no_held_write_and_the_table_ends_it_and_those_behind_it_quiesced() {
    for (gone, bdf) in [(false, "0000:c2:03.1"), (true, "0000:c2:03.2")] {
        table_case(bdf, |table, arena| {
            let held = table
                .submit_write(arena.acquire(PoolKind::ReceiveWrite).unwrap(), device(0))
                .unwrap();
            let behind = table
                .submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), device(1))
                .unwrap();
            let failed = table
                .submit_write(arena.acquire(PoolKind::ReceiveWrite).unwrap(), device(2))
                .unwrap();
            SCRIPT.with_borrow_mut(|script| {
                script.status.extend([0, 0, INTERNAL_ERROR]);
                script.finished.extend([3, 0, 0, 0]);
            });
            let mut out = Vec::with_capacity(8);
            table.poll(&mut out);
            assert!(out.is_empty(), "{out:?}");
            if gone {
                SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, false)));
            }
            assert!(matches!(
                table.quiesce(&mut out),
                QuiesceProgress::Draining { outstanding: 3 }
            ));
            assert_eq!(
                table.driver().controller_event(),
                gone.then_some(ControllerEvent::Reset),
                "the gone row's failed poll turned the driver gone"
            );
            assert!(out.is_empty(), "{out:?}");
            let before = count(Call::Flush);
            assert_eq!(
                table.quiesce(&mut out),
                QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
            );
            assert_eq!(
                count(Call::Flush),
                before,
                "a stopping driver submits no Flush"
            );
            let mut ended: Vec<_> = out
                .iter()
                .map(|terminal| match terminal {
                    Terminal::Quiesced { token, .. } => *token,
                    other => panic!("{other:?}"),
                })
                .collect();
            ended.sort_unstable_by_key(|token| token.raw());
            let mut expected = [held, behind, failed];
            expected.sort_unstable_by_key(|token| token.raw());
            assert_eq!(ended, expected);
        });
    }
}

/// `Leave` names the path by which a holding driver leaves `Running` while the table's writes wait for a Flush.
#[derive(Clone, Copy, Debug)]
enum Leave {
    RefusedFlush,
    FailedPoll,
    FlushInsideSubmit,
}

type Table<'a> = CommandTable<'a, SpdkDisk<'a, Scripted>>;
type Arena = super::super::BufferArena<super::super::super::test_platform::TestPlatform>;

fn fill<'a>(table: &mut Table<'a>, arena: &'a Arena) -> Vec<CommandToken> {
    let mut accepted = Vec::new();
    loop {
        let block = device(accepted.len() as u64);
        let submitted = match arena.acquire(PoolKind::ReceiveWrite) {
            Ok(buffer) => table.submit_write(buffer, block),
            Err(_) => table.submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), block),
        };
        match submitted {
            Ok(token) => accepted.push(token),
            Err(rejected) => {
                let refusal = rejected.refusal;
                assert!(matches!(refusal, Refusal::TableFull { .. }), "{refusal:?}");
                return accepted;
            }
        }
    }
}

fn refused_submit<'a>(table: &mut Table<'a>, arena: &'a Arena) -> Refusal {
    match arena.acquire(PoolKind::ReceiveWrite) {
        Ok(buffer) => table.submit_write(buffer, device(0)),
        Err(_) => table.submit_read(arena.acquire(PoolKind::ReadResponse).unwrap(), device(0)),
    }
    .unwrap_err()
    .refusal
}

fn quiesced(table: &mut Table<'_>, held: &[CommandToken]) {
    let mut out = Vec::with_capacity(8);
    assert!(matches!(
        table.quiesce(&mut out),
        QuiesceProgress::Draining { .. }
    ));
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(
        table.quiesce(&mut out),
        QuiesceProgress::Quiesced(Quiesced::DeviceStopped)
    );
    let mut ended: Vec<_> = out
        .iter()
        .map(|terminal| match terminal {
            Terminal::Quiesced { token, .. } => *token,
            other => panic!("{other:?}"),
        })
        .collect();
    ended.sort_unstable_by_key(|token| token.raw());
    let mut held = held.to_vec();
    held.sort_unstable_by_key(|token| token.raw());
    assert_eq!(ended, held);
}

fn a_full_table_of_held_writes_learns_the_loss_at_its_next_poll(leave: Leave, bdf: &str) {
    table_case(bdf, |table, arena| {
        let held = fill(table, arena);
        assert!(!held.is_empty());
        let mut out = Vec::with_capacity(8);
        table.poll(&mut out);
        assert!(out.is_empty(), "each write waits for its Flush: {out:?}");
        SCRIPT.with_borrow_mut(|script| match leave {
            Leave::RefusedFlush => script.submit_rc.push_back(-libc::ENXIO),
            Leave::FailedPoll => script.poll.push_back((-libc::ENXIO, false)),
            Leave::FlushInsideSubmit => script.submit_inline = true,
        });
        table.poll(&mut out);
        SCRIPT.with_borrow_mut(|script| script.submit_inline = false);
        assert!(
            out.is_empty(),
            "{leave:?}: a gone driver delivers no held write: {out:?}"
        );
        assert_eq!(count(Call::Flush), 1, "{leave:?}");
        assert_eq!(
            refused_submit(table, arena),
            Refusal::DeviceLost,
            "{leave:?}: the poll turned the full table lost"
        );
        table.poll(&mut out);
        assert!(out.is_empty(), "{leave:?}: {out:?}");
        quiesced(table, &held);
    });
}

#[test]
fn a_full_table_learns_a_fatally_refused_flush_at_its_poll_and_its_writes_end_quiesced() {
    a_full_table_of_held_writes_learns_the_loss_at_its_next_poll(
        Leave::RefusedFlush,
        "0000:c2:07.0",
    );
}

#[test]
fn a_full_table_learns_a_failed_poll_at_its_poll_and_its_writes_end_quiesced() {
    a_full_table_of_held_writes_learns_the_loss_at_its_next_poll(Leave::FailedPoll, "0000:c2:07.1");
}

#[test]
fn a_full_table_learns_a_flush_staged_inside_its_submit_at_its_poll_and_its_writes_end_quiesced() {
    a_full_table_of_held_writes_learns_the_loss_at_its_next_poll(
        Leave::FlushInsideSubmit,
        "0000:c2:07.2",
    );
}

#[test]
fn a_full_table_learns_a_loss_its_service_call_found_and_its_writes_end_quiesced() {
    table_case("0000:c2:08.2", |table, arena| {
        let held = fill(table, arena);
        let mut out = Vec::with_capacity(8);
        table.poll(&mut out);
        assert!(out.is_empty(), "each write waits for its Flush: {out:?}");
        let handle = table.driver().statistics();
        handle.request();
        table.service_disk();
        assert_eq!(
            refused_submit(table, arena),
            Refusal::TableFull { abandoned: 0 },
            "the log-page submit leaves the driver running"
        );
        SCRIPT.with_borrow_mut(|script| script.admin_rc.push_back(-libc::ENXIO));
        table.service_disk();
        assert_eq!(
            table.driver().controller_event(),
            Some(ControllerEvent::Reset)
        );
        assert_eq!(
            refused_submit(table, arena),
            Refusal::DeviceLost,
            "the service call turned the full table lost"
        );
        quiesced(table, &held);
    });
}

/// Closed admission takes precedence over driver loss: submissions still receive `Refusal::Closed`.
#[test]
fn a_closed_table_stays_closed_when_its_driver_reports_a_loss() {
    table_case("0000:c2:08.3", |table, arena| {
        let held = fill(table, arena);
        let mut out = Vec::with_capacity(8);
        table.poll(&mut out);
        assert!(out.is_empty(), "each write waits for its Flush: {out:?}");
        table.close();
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, false)));
        table.poll(&mut out);
        assert!(out.is_empty(), "{out:?}");
        assert_eq!(
            table.driver().controller_event(),
            Some(ControllerEvent::Reset),
            "the failed poll turned the driver gone with its writes held"
        );
        assert_eq!(
            refused_submit(table, arena),
            Refusal::Closed,
            "the poll leaves a closed table closed"
        );
        table.service_disk();
        assert_eq!(
            refused_submit(table, arena),
            Refusal::Closed,
            "the service call leaves a closed table closed"
        );
        quiesced(table, &held);
    });
}

/// `BASE_LOG` specifies the native calls the bound case expects from its fill through the driver's stop.
const BASE_LOG: &[Call] = &[
    Call::Submit,
    Call::Failed,
    Call::Submit,
    Call::Failed,
    Call::Submit,
    Call::Failed,
    Call::Submit,
    Call::Failed,
    Call::Poll,
    Call::Disconnect,
    Call::Admin,
    Call::Registers,
    Call::Free,
];

#[test]
fn a_full_table_on_a_driver_that_issues_no_flush_learns_a_gone_driver_as_on_the_base_branch() {
    table_on(HDD_8061, "0000:c2:07.3", false, |table, arena| {
        let start = calls().len();
        let held = fill(table, arena);
        assert_eq!(held.len(), 4);
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, false)));
        let mut out = Vec::with_capacity(8);
        for _ in 0..3 {
            table.poll(&mut out);
        }
        assert!(out.is_empty(), "{out:?}");
        let refusal = refused_submit(table, arena);
        assert!(matches!(refusal, Refusal::TableFull { .. }), "{refusal:?}");
        quiesced(table, &held);
        assert_eq!(calls_since(start), BASE_LOG);
    });
}

#[test]
fn a_driver_gone_or_stopping_submits_no_flush_for_its_held_write() {
    for (stopping, bdf) in [(false, "0000:c2:08.0"), (true, "0000:c2:08.1")] {
        let setup = setup(HDD_CD02, bdf, 256);
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let _hold = hold_behind_flush(DeviceKind::Hdd, CD02);
        let _supplies = assume_supplies(DeviceKind::Hdd);
        let mut disk = attach(&setup, &mut registration).unwrap();
        let mut page = Page::new();
        disk.mark_verified(page.slot(0));
        write(&mut disk, &mut page, 1);
        assert_eq!(pick(&mut disk), []);
        assert_eq!(
            count(Call::Flush),
            0,
            "the write staged in the poll after the pick's Flush step"
        );
        SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
        assert_eq!(
            try_read(&mut disk, &mut page, 2).map_err(|refusal| refusal.reason),
            Err(RefusalReason::DeviceGone)
        );
        assert!(
            disk.lost_while_withholding(),
            "the held write waits for a Flush"
        );
        if stopping {
            assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        }
        assert_eq!(pick(&mut disk), [], "stopping {stopping}");
        assert_eq!(count(Call::Flush), 0, "stopping {stopping}");
        if !stopping {
            assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        }
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        registration
            .device_stopped(disk.stop_proof().unwrap())
            .unwrap();
        assert!(disk.detach(&registration_tests::undone(registration)));
    }
}

#[test]
fn the_driver_reports_a_loss_only_while_gone_and_withholding_a_write_behind_a_flush() {
    let setup = setup(HDD_CD02, "0000:c2:07.4", 256);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let _hold = hold_behind_flush(DeviceKind::Hdd, CD02);
    let _supplies = assume_supplies(DeviceKind::Hdd);
    let mut disk = attach(&setup, &mut registration).unwrap();
    let mut page = Page::new();
    disk.mark_verified(page.slot(0));
    assert!(!disk.lost_while_withholding(), "Running, nothing held");
    write(&mut disk, &mut page, 1);
    assert_eq!(pick(&mut disk), []);
    assert!(!disk.lost_while_withholding(), "Running with a write held");
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, false)));
    assert_eq!(pick(&mut disk), []);
    assert!(disk.lost_while_withholding(), "Gone with a write held");
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert!(!disk.lost_while_withholding(), "Stopping with a write held");
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert!(!disk.lost_while_withholding(), "Stopped");
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(disk.detach(&registration_tests::undone(registration)));
    assert!(!disk.lost_while_withholding(), "Detached");
}

#[test]
fn a_gone_driver_that_withholds_nothing_behind_a_flush_reports_no_loss() {
    holding("0000:c2:07.5", |disk, page| {
        read(disk, page, 1);
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, true)));
        assert_eq!(pick(disk), []);
        assert_eq!(
            try_read(disk, page, 2).map_err(|refusal| refusal.reason),
            Err(RefusalReason::DeviceGone)
        );
        assert!(
            !disk.lost_while_withholding(),
            "a staged read waits for no Flush"
        );
    });
    attached(HDD_CD02, "0000:c2:07.6", 256, false, |disk, page| {
        write(disk, page, 1);
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, true)));
        assert_eq!(pick(disk), []);
        assert_eq!(
            try_read(disk, page, 2).map_err(|refusal| refusal.reason),
            Err(RefusalReason::DeviceGone)
        );
        assert!(
            !disk.lost_while_withholding(),
            "a driver that reports a volatile write cache without the hold withholds nothing"
        );
    });
}

#[test]
fn a_successful_write_staged_in_a_failed_poll_is_withheld_and_the_gone_driver_reports_the_loss() {
    holding("0000:c2:08.7", |disk, page| {
        write(disk, page, 1);
        SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, true)));
        assert_eq!(pick(disk), []);
        let staged = SCRIPT.with_borrow(|script| {
            (script.origins.iter())
                .any(|origin| origin.inside == Call::Poll && origin.status == Some(0))
        });
        assert!(staged, "the write's terminal was staged in the failed poll");
        assert_eq!(pick(disk), [], "a gone driver delivers no held write");
        assert_eq!(count(Call::Flush), 0);
        assert!(
            disk.lost_while_withholding(),
            "the write staged in the failed poll waits for a Flush the gone driver never submits"
        );
    });
}

#[test]
fn a_holding_driver_keeps_one_tracker_and_one_request_for_the_flush() {
    let facts = super::disk_tests::facts();
    let off = facts.limits(8, Hold::Off).unwrap();
    let on = facts.limits(8, Hold::BehindFlush).unwrap();
    assert_eq!(
        (off.depth, on.depth),
        (8, 8),
        "ample trackers keep the requested depth"
    );
    assert_eq!(on.io_queue_requests, off.io_queue_requests + 1);
    let eight_trackers = super::limits::NamespaceFacts {
        max_queue_size: 10,
        ..facts
    };
    assert_eq!(eight_trackers.limits(8, Hold::Off).unwrap().depth, 8);
    assert_eq!(
        eight_trackers.limits(8, Hold::BehindFlush).unwrap().depth,
        7
    );
    let split = super::limits::NamespaceFacts {
        max_queue_size: 10,
        boundary: 256,
        ..facts
    };
    let (off, on) = (
        split.limits(8, Hold::Off).unwrap(),
        split.limits(8, Hold::BehindFlush).unwrap(),
    );
    assert_eq!(
        (off.depth, on.depth),
        (4, 3),
        "a split command takes two trackers"
    );
    assert_eq!((off.io_queue_requests, on.io_queue_requests), (12, 10));
    let odd = super::limits::NamespaceFacts {
        max_queue_size: 12,
        boundary: 256,
        ..facts
    };
    let (off, on) = (
        odd.limits(8, Hold::Off).unwrap(),
        odd.limits(8, Hold::BehindFlush).unwrap(),
    );
    assert_eq!(
        (off.depth, on.depth),
        (4, 4),
        "the ninth tracker, which no split command fills, is the Flush's"
    );
    assert_eq!((off.io_queue_requests, on.io_queue_requests), (12, 13));
    let one_tracker = super::limits::NamespaceFacts {
        max_queue_size: 2,
        ..facts
    };
    assert_eq!(one_tracker.limits(8, Hold::Off).unwrap().depth, 1);
    assert_eq!(
        one_tracker.limits(8, Hold::BehindFlush),
        Err(LimitsError::Depth)
    );
}

#[test]
fn a_holding_attach_that_leaves_no_command_is_refused_with_the_depth_refusal() {
    let setup = setup(HDD_CD02, "0000:c2:04.0", 2);
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let _hold = hold_behind_flush(DeviceKind::Hdd, CD02);
    let _supplies = assume_supplies(DeviceKind::Hdd);
    assert_eq!(
        attach(&setup, &mut registration).err(),
        Some(SpdkAttachError::Limits(LimitsError::Depth))
    );
    assert!(!calls().contains(&Call::AllocQpair));
}

#[test]
fn every_record_accepted_at_the_smallest_depth_still_submits_the_flush() {
    attached(HDD_CD02, "0000:c2:04.1", 3, true, |disk, page| {
        assert_eq!(disk.geometry().queue_depth, 1);
        write(disk, page, 1);
        assert_eq!(
            try_read(disk, page, 2).map_err(|refusal| refusal.reason),
            Err(RefusalReason::QueueFull)
        );
        assert_eq!(pick(disk), []);
        assert_eq!(disk.witness().accepted, 1, "every record is accepted");
        assert_eq!(pick(disk), [(1, 0)]);
        assert_eq!(count(Call::Flush), 1);
    });
    attached(HDD_CD02, "0000:c2:04.2", 256, true, |disk, page| {
        let depth = disk.geometry().queue_depth;
        assert_eq!(depth, CONFIG.queue_depth);
        for token in 0..u64::from(depth) {
            write(disk, page, token + 1);
        }
        assert_eq!(pick(disk), []);
        assert_eq!(disk.witness().accepted, depth as usize);
        let out = pick(disk);
        assert_eq!(out.len(), depth as usize);
        assert_eq!(count(Call::Flush), 1);
    });
}

#[test]
fn a_table_built_at_the_depth_before_the_kept_tracker_is_refused() {
    for (holding, bdf, depth) in [(false, "0000:c2:04.3", 8), (true, "0000:c2:04.4", 7)] {
        let setup = setup(HDD_CD02, bdf, 10);
        let env = Environment::detached();
        let arena = arena();
        let mut registration = registration_tests::ready(&env, &arena);
        let _hold = holding.then(|| hold_behind_flush(DeviceKind::Hdd, CD02));
        let _supplies = assume_supplies(DeviceKind::Hdd);
        let disk = attach(&setup, &mut registration).unwrap();
        assert_eq!(disk.geometry().queue_depth, depth);
        let built = CommandTable::new(disk, &arena, 8, &mut EngineBudget::new(usize::MAX));
        match built {
            Ok(_) => assert!(
                !holding,
                "a holding driver of depth 7 takes no table of depth 8"
            ),
            Err((error, _)) => {
                assert!(holding, "{error:?}");
                assert_eq!(
                    error,
                    TableError::DepthExceedsDevice {
                        depth: 8,
                        queue_depth: 7
                    }
                );
            }
        }
    }
}

#[test]
fn with_the_hold_off_no_attach_submits_a_flush() {
    let rows = [
        (EBS, "0000:c2:05.0", false),
        (NVME_CD01, "0000:c2:05.1", false),
        (HDD_8061, "0000:c2:05.2", true),
        (HDD_CD02, "0000:c2:05.3", false),
    ];
    for (row, bdf, holding) in rows {
        attached(row, bdf, 256, holding, |disk, page| {
            write(disk, page, 1);
            read(disk, page, 2);
            assert_eq!(pick(disk), [(1, 0), (2, 0)], "row {row}");
            write(disk, page, 3);
            assert_eq!(pick(disk), [(3, 0)], "row {row}");
            assert_eq!(count(Call::Flush), 0, "row {row}");
        });
    }
}

#[test]
fn a_setter_that_replaces_the_facts_or_the_record_leaves_the_hold_the_attach_fixed() {
    holding("0000:c2:05.4", |disk, _| {
        let record = disk.acceptance().clone();
        disk.set_facts(super::super::identify_fixture::facts(
            super::super::identify_fixture::HDD_8061,
        ));
        assert_eq!(
            hold(disk),
            Hold::BehindFlush,
            "facts with the cache bit clear leave the hold"
        );
        disk.set_acceptance(record);
        assert_eq!(hold(disk), Hold::BehindFlush);
    });
    let mut scripted =
        SpdkDisk::<Scripted>::scripted("scripted:hold-off", super::disk_tests::limits(2));
    assert_eq!(
        hold(&mut scripted),
        Hold::Off,
        "a driver built past the attach holds nothing"
    );
}

#[test]
fn a_failed_flush_fails_only_the_successful_writes_staged_before_its_submit() {
    holding("0000:c2:06.0", |disk, page| {
        write(disk, page, 1);
        read(disk, page, 2);
        write(disk, page, 3);
        SCRIPT.with_borrow_mut(|script| {
            script
                .status
                .extend([0, 0, DATA_TRANSFER_ERROR, 0, INTERNAL_ERROR]);
            script.finished.extend([3, 1, 1, 1]);
        });
        assert_eq!(pick(disk), []);
        write(disk, page, 4);
        assert_eq!(
            pick(disk),
            [],
            "the fourth write completes while the Flush is outstanding"
        );
        assert_eq!(
            pick(disk),
            [(1, INTERNAL_ERROR), (2, 0), (3, DATA_TRANSFER_ERROR)],
            "the read and the failed write keep their own status"
        );
        assert_eq!(
            pick(disk),
            [(4, 0)],
            "the write staged after the submit waits for the next Flush"
        );
        assert_eq!(count(Call::Flush), 2);
    });
}

#[test]
fn the_hold_needs_the_named_kind_the_named_identity_and_a_reported_cache() {
    let cases = [
        (
            HDD_CD02,
            "0000:c2:06.1",
            (DeviceKind::Hdd, CD02),
            false,
            Hold::Off,
        ),
        (
            EBS,
            "0000:c2:06.2",
            (DeviceKind::Hdd, CD02),
            true,
            Hold::Off,
        ),
        (
            HDD_CD02,
            "0000:c2:06.3",
            (DeviceKind::Nvme, CD02),
            true,
            Hold::Off,
        ),
        (
            HDD_8061,
            "0000:c2:06.6",
            (DeviceKind::Hdd, CD02),
            true,
            Hold::Off,
        ),
        (
            HDD_CD02,
            "0000:c2:06.4",
            (DeviceKind::Hdd, CD02),
            true,
            Hold::BehindFlush,
        ),
    ];
    for (row, bdf, (kind, pci), cached, expected) in cases {
        let setup = recorded_attach(
            row,
            if cached {
                Live::VolatileCache
            } else {
                Live::Recorded
            },
            bdf,
        );
        if !cached {
            SCRIPT.with_borrow_mut(|script| {
                script.controller.as_mut().unwrap().vwc.set_present(0);
            });
        }
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let _hold = hold_behind_flush(kind, pci);
        let _supplies = (row != EBS).then(|| assume_supplies(DeviceKind::Hdd));
        let mut disk = attach(&setup, &mut registration).unwrap();
        assert_eq!(hold(&mut disk), expected, "{bdf}");
        let (queue, requests, _) = SCRIPT.with_borrow(|script| script.allocated.unwrap());
        let kept = u32::from(expected == Hold::BehindFlush);
        assert_eq!(
            (queue, requests),
            (256, CONFIG.queue_depth + kept),
            "{bdf}: the qpair asks one request beyond the depth's commands only under the hold"
        );
        stop(&mut disk, registration);
    }
}
