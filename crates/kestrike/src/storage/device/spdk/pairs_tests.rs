use std::ptr::NonNull;

use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, QuiesceStatus, RefusalReason,
};
use super::super::geometry::DeviceRange;
use super::super::identify_tests::SERIAL;
use super::attach_tests::{CONFIG, configure_with, script, stop};
use super::disk::{SCRIPTED_QPAIR, SpdkAttachError, SpdkConfig, SpdkDisk};
use super::disk_tests::{Call, Kind, SCRIPT, Scripted, calls, count, facts, register};
use super::limits::{Limits, NamespaceFacts};
use crate::bind::DeviceKind;
use crate::native::{Environment, registration_tests};
use crate::storage::{ControllerEvent, QueueGrant, ReservationLimits};

const PAGE: usize = 4096;

fn limits_of(entries: u32, requested: u32, pairs: u32) -> Limits {
    let facts = NamespaceFacts {
        max_queue_size: entries,
        ..facts()
    };
    facts.limits(requested).unwrap().over(requested, pairs)
}

fn driver(
    address: &str,
    limits: Limits,
    pairs: u32,
    pages: &mut [u8],
) -> SpdkDisk<'static, Scripted> {
    SCRIPT.take();
    let mut disk = SpdkDisk::<Scripted>::scripted_pairs(address, limits, pairs);
    disk.set_reservation_limits(ReservationLimits::new(3, 2, 10, 20).unwrap());
    let len = u32::try_from(pages.len()).unwrap();
    disk.mark_verified(DmaRange::new(NonNull::from(pages).cast(), 0, len));
    disk
}

fn submit(
    disk: &mut SpdkDisk<'_, Scripted>,
    kind: Kind,
    token: u64,
    pages: &mut [u8],
) -> Result<(), RefusalReason> {
    submit_at(disk, kind, (token, 0), pages)
}

fn submit_at(
    disk: &mut SpdkDisk<'_, Scripted>,
    kind: Kind,
    (token, unit): (u64, u64),
    pages: &mut [u8],
) -> Result<(), RefusalReason> {
    let at = usize::try_from(token).unwrap() * PAGE;
    let page = &mut pages[at..at + PAGE];
    let len = if kind == Kind::Register {
        register().encode(&mut page[..16]);
        16
    } else {
        PAGE as u32
    };
    let memory = DmaRange::new(NonNull::from(page).cast(), at, len);
    let (token, device) = (
        CommandToken::from_raw(token),
        DeviceRange::new(unit * PAGE as u64, PAGE as u32).unwrap(),
    );
    unsafe {
        match kind {
            Kind::Read => disk.submit_read(token, device, memory),
            Kind::Write => disk.submit_write(token, device, memory),
            Kind::Register => disk.submit_reservation(token, register(), memory),
        }
    }
    .map_err(|refusal| refusal.reason)
}

fn placed() -> Vec<usize> {
    SCRIPT.with_borrow(|script| {
        (script.submits.iter())
            .map(|submitted| submitted.qpair - SCRIPTED_QPAIR)
            .collect()
    })
}

fn polled_from(call: usize) -> Vec<usize> {
    named_from(Call::Poll, call)
}

fn named_from(named: Call, call: usize) -> Vec<usize> {
    let made = calls();
    SCRIPT.with_borrow(|script| {
        (made.iter().zip(&script.handles).skip(call))
            .filter(|(made, _)| **made == named)
            .map(|(_, handle)| handle - SCRIPTED_QPAIR)
            .collect()
    })
}

fn pick(disk: &mut SpdkDisk<'_, Scripted>, room: usize) -> Vec<u64> {
    let mut out: Vec<Completion> = Vec::with_capacity(room);
    disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    out.iter()
        .map(|completion| completion.token.raw())
        .collect()
}

fn of_kind(mut disk: SpdkDisk<'static, Scripted>, kind: DeviceKind) -> SpdkDisk<'static, Scripted> {
    let facts = disk.attach_facts().cloned().unwrap();
    disk.set_facts_as(kind, facts);
    disk
}

fn reached() -> Vec<(bool, u64)> {
    let sectors = (PAGE / 512) as u64;
    SCRIPT.with_borrow(|script| {
        (script.submits.iter())
            .filter(|submitted| submitted.rc == 0)
            .map(|submitted| (submitted.write, submitted.lba / sectors))
            .collect()
    })
}

#[test]
fn on_nvme_a_pick_sends_a_turn_s_reads_in_the_reverse_of_their_submits_with_each_object_on_one_pair()
 {
    use Kind::{Read, Write};
    let mut pages = vec![0u8; 8 * PAGE];
    let disk = driver("scripted:pairs-turned", limits_of(8, 10, 2), 2, &mut pages);
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    let turn = [
        (Read, 0, "the first object's first piece"),
        (Read, 8, "the second object's first piece"),
        (Read, 20, "the third object's first piece"),
        (Read, 1, "the first object's second piece"),
        (Read, 9, "the second object's second piece"),
        (Write, 30, "a write"),
        (Read, 21, "the third object's second piece"),
    ];
    for (token, (kind, unit, why)) in turn.into_iter().enumerate() {
        let taken = submit_at(&mut disk, kind, (token as u64, unit), &mut pages);
        assert_eq!(taken, Ok(()), "{why}");
    }
    assert_eq!(
        reached(),
        [(true, 30)],
        "the write goes at its submit, and each read waits for the pick"
    );
    let mut picked = pick(&mut disk, 8);
    picked.sort_unstable();
    let sent = [
        (true, 30),
        (false, 21),
        (false, 9),
        (false, 1),
        (false, 20),
        (false, 8),
        (false, 0),
    ];
    assert_eq!(
        reached(),
        sent,
        "the pick sends the reads in the reverse of their submits: each second piece ahead of its first"
    );
    assert_eq!(
        placed(),
        [0, 0, 1, 0, 0, 1, 0],
        "each second piece is on the pair of its first, with two other reads submitted between them"
    );
    assert_eq!(
        picked,
        [0, 1, 2, 3, 4, 5, 6],
        "each command is reported once"
    );

    let mut pages = vec![0u8; 8 * PAGE];
    let mut ebs = driver(
        "scripted:pairs-unturned",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    for (token, unit) in [(0, 0), (1, 1)] {
        assert_eq!(submit_at(&mut ebs, Read, (token, unit), &mut pages), Ok(()));
    }
    assert_eq!(
        reached(),
        [(false, 0), (false, 1)],
        "on ebs each read goes at its submit, in the order of the submits"
    );
}

#[test]
fn on_nvme_a_read_that_the_native_layer_refuses_at_the_pick_turns_the_driver_gone() {
    use Kind::Read;
    for code in [libc::ENOMEM, libc::ENXIO, libc::EINVAL] {
        let mut pages = vec![0u8; 8 * PAGE];
        let address = format!("scripted:pairs-late-{code}");
        let disk = driver(&address, limits_of(8, 10, 2), 2, &mut pages);
        let mut disk = of_kind(disk, DeviceKind::Nvme);
        for (token, unit) in [(0, 0), (1, 5)] {
            assert_eq!(
                submit_at(&mut disk, Read, (token, unit), &mut pages),
                Ok(())
            );
        }
        SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-code));
        let picked = pick(&mut disk, 8);
        assert!(disk.lost(), "{code}: the driver had answered the read Ok");
        assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
        assert!(picked.is_empty(), "{code}: a gone driver polls no pair");
        assert!(
            reached().is_empty(),
            "{code}: the read behind the refused one is not sent"
        );
        assert_eq!(
            submit_at(&mut disk, Read, (2, 9), &mut pages),
            Err(RefusalReason::DeviceGone),
            "{code}"
        );
    }
}

#[test]
fn on_nvme_a_read_alone_in_a_turn_leaves_at_the_turn_s_pick_and_ends_in_it_as_on_ebs() {
    for kind in [DeviceKind::Nvme, DeviceKind::Ebs] {
        let mut pages = vec![0u8; 4 * PAGE];
        let address = format!("scripted:pairs-alone-{kind}");
        let disk = driver(&address, limits_of(8, 10, 2), 2, &mut pages);
        let mut disk = of_kind(disk, kind);
        let read = submit_at(&mut disk, Kind::Read, (0, 3), &mut pages);
        assert_eq!(read, Ok(()), "{kind}");
        let sent = usize::from(kind != DeviceKind::Nvme);
        assert_eq!(reached().len(), sent, "{kind}: sent at the submit");
        assert_eq!(
            pick(&mut disk, 8),
            [0],
            "{kind}: the first pick behind the submit reports the read"
        );
        assert_eq!(reached(), [(false, 3)], "{kind}");
        assert_eq!(count(Call::Poll), 1, "{kind}: one poll, of the read's pair");
    }
}

#[test]
fn a_read_goes_to_the_pair_with_the_fewest_commands_out_and_a_write_or_a_register_to_the_first() {
    use Kind::{Read, Register, Write};
    let mut pages = vec![0u8; 10 * PAGE];
    let limits = limits_of(8, 10, 2);
    assert_eq!(
        (limits.commands, limits.depth),
        (6, 10),
        "premise: 8 entries keep 2 of headroom, and two pairs of 6 hold the 10 asked"
    );
    let mut disk = driver("scripted:pairs-placed", limits, 2, &mut pages);
    let order = [
        (Read, 0, "both pairs hold none: the lower index"),
        (Read, 1, "the first holds 1 and the second none"),
        (Read, 0, "1 and 1: the lower index"),
        (Write, 0, "a write, with 2 of 6 on the first"),
        (Read, 1, "3 and 1"),
        (Write, 0, "a write, with 3 of 6 on the first"),
        (
            Register,
            0,
            "a reservation command, with 4 of 6 on the first",
        ),
        (Read, 1, "5 and 2"),
        (Read, 1, "5 and 3"),
    ];
    for (token, (kind, _, why)) in order.iter().enumerate() {
        assert_eq!(
            submit(&mut disk, *kind, token as u64, &mut pages),
            Ok(()),
            "{why}"
        );
    }
    let expected: Vec<usize> = order.iter().map(|(_, pair, _)| *pair).collect();
    assert_eq!(placed(), expected, "{order:?}");
}

#[test]
fn a_read_beside_a_read_that_is_out_stays_on_its_pair_while_the_pair_has_room() {
    let mut pages = vec![0u8; 12 * PAGE];
    let mut disk = driver("scripted:pairs-pieces", limits_of(8, 12, 2), 2, &mut pages);
    let order = [
        (0, 0, "both pairs hold none: the lower index"),
        (9, 1, "beside no read: 1 and none"),
        (
            8,
            1,
            "it ends where a read of the second pair began: 1 and 1",
        ),
        (
            7,
            1,
            "it ends where a read of the second pair began: 1 and 2",
        ),
        (
            1,
            0,
            "it begins where the first pair's read ended, three reads on",
        ),
        (20, 0, "beside no read: 2 and 3"),
        (
            21,
            0,
            "it begins where a read of the first pair ended: 3 and 3",
        ),
        (22, 0, "the same: 4 and 3"),
        (23, 0, "the same, the sixth command of the first pair"),
        (24, 1, "the same, with the first pair full at its 6"),
    ];
    for (token, (unit, _, why)) in order.iter().enumerate() {
        let read = submit_at(&mut disk, Kind::Read, (token as u64, *unit), &mut pages);
        assert_eq!(read, Ok(()), "{why}");
    }
    let expected: Vec<usize> = order.iter().map(|(_, pair, _)| *pair).collect();
    assert_eq!(placed(), expected, "{order:?}");
}

#[test]
fn a_read_the_native_layer_refused_is_no_neighbour_and_its_retry_goes_beside_the_read_it_touches() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = driver("scripted:pairs-refused", limits_of(8, 10, 2), 2, &mut pages);
    assert_eq!(submit_at(&mut disk, Kind::Read, (0, 0), &mut pages), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    assert_eq!(
        submit_at(&mut disk, Kind::Read, (1, 1), &mut pages),
        Err(RefusalReason::QueueFull)
    );
    assert_eq!(submit_at(&mut disk, Kind::Read, (1, 1), &mut pages), Ok(()));
    assert_eq!(
        placed(),
        [0, 0, 0],
        "the retry begins where the first pair's accepted read ended, as the refused submit did"
    );
}

#[test]
fn a_read_that_has_ended_is_no_neighbour() {
    use Kind::{Read, Write};
    let mut pages = vec![0u8; 6 * PAGE];
    let mut disk = driver("scripted:pairs-ended", limits_of(8, 10, 2), 2, &mut pages);
    assert_eq!(submit_at(&mut disk, Read, (0, 0), &mut pages), Ok(()));
    assert_eq!(submit_at(&mut disk, Read, (1, 20), &mut pages), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.finished.extend([1, 0]));
    assert_eq!(
        pick(&mut disk, 8),
        [0],
        "the first pair's read ends, and the second pair's stays out"
    );
    for (token, unit) in [(2, 30), (3, 31)] {
        assert_eq!(
            submit_at(&mut disk, Write, (token, unit), &mut pages),
            Ok(())
        );
    }
    assert_eq!(submit_at(&mut disk, Read, (4, 1), &mut pages), Ok(()));
    assert_eq!(
        placed(),
        [0, 1, 0, 0, 1],
        "the last read begins where the ended read ended: it goes by the count, 2 beside 1"
    );
}

#[test]
fn a_write_leaves_the_first_pair_only_once_it_is_full_and_the_depth_is_both_pairs_commands() {
    let mut pages = vec![0u8; 13 * PAGE];
    let limits = limits_of(8, 100, 2);
    let mut disk = driver("scripted:pairs-full", limits, 2, &mut pages);
    assert_eq!(disk.geometry().queue_depth, 12, "two pairs of 6 commands");
    for token in 0..7 {
        assert_eq!(submit(&mut disk, Kind::Write, token, &mut pages), Ok(()));
    }
    for token in 7..12 {
        assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
    }
    assert_eq!(
        placed(),
        [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1],
        "six writes fill the first pair, the seventh and the five reads take the second"
    );
    for kind in [Kind::Read, Kind::Write] {
        assert_eq!(
            submit(&mut disk, kind, 12, &mut pages),
            Err(RefusalReason::QueueFull),
            "{kind:?}: the thirteenth command"
        );
    }
    assert_eq!(
        count(Call::Submit),
        12,
        "a full driver makes no native submit"
    );
    let mut picked = pick(&mut disk, 12);
    picked.sort_unstable();
    assert_eq!(picked, (0..12).collect::<Vec<_>>());
    for token in 0..6 {
        assert_eq!(submit(&mut disk, Kind::Write, token, &mut pages), Ok(()));
    }
    assert_eq!(
        placed()[12..],
        [0; 6],
        "each delivered command gave its place on its pair back"
    );
}

#[test]
fn a_pick_polls_each_pair_that_has_a_command_out_from_a_start_that_turns_and_no_other_pair() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = driver("scripted:pairs-polled", limits_of(8, 10, 2), 2, &mut pages);
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 5]));
    assert!(pick(&mut disk, 8).is_empty(), "no command is out");
    assert_eq!(
        count(Call::Poll),
        0,
        "a pick with no command out polls no pair"
    );
    assert_eq!(submit(&mut disk, Kind::Read, 0, &mut pages), Ok(()));
    let mark = calls().len();
    assert!(pick(&mut disk, 8).is_empty());
    assert_eq!(polled_from(mark), [0], "the second pair holds no command");
    assert_eq!(submit(&mut disk, Kind::Read, 1, &mut pages), Ok(()));
    assert_eq!(placed(), [0, 1]);
    let mark = calls().len();
    assert!(pick(&mut disk, 8).is_empty());
    assert!(pick(&mut disk, 8).is_empty());
    let turned = polled_from(mark);
    assert_eq!(turned.len(), 4, "two picks poll both pairs");
    assert_ne!(
        turned[0], turned[2],
        "the next pick starts at the other pair"
    );
    assert_ne!(turned[0], turned[1]);
    assert_ne!(turned[2], turned[3]);
    assert!(disk.drained(), "each polled pair reaped nothing");
    let mut picked = pick(&mut disk, 8);
    picked.sort_unstable();
    assert_eq!(picked, [0, 1], "the device finished both");
    let limits = SCRIPT.with_borrow(|script| script.poll_limits.clone());
    assert!(limits.iter().all(|&limit| limit > 0), "{limits:?}");
}

#[test]
fn a_pick_with_room_for_one_polls_one_pair_and_the_next_pick_starts_at_the_other() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = driver("scripted:pairs-room", limits_of(8, 10, 2), 2, &mut pages);
    for token in 0..2 {
        assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
    }
    assert_eq!(placed(), [0, 1]);
    let mark = calls().len();
    let first = pick(&mut disk, 1);
    assert_eq!(first.len(), 1);
    assert_eq!(
        polled_from(mark).len(),
        1,
        "the sink took one, so the other pair waits"
    );
    assert!(!disk.drained(), "a pair with a command out went unpolled");
    let second = pick(&mut disk, 1);
    assert_eq!(second.len(), 1);
    let polled = polled_from(mark);
    assert_eq!(polled.len(), 2);
    assert_ne!(polled[0], polled[1], "each pair was polled once");
    assert_ne!(first, second, "each token is reported once");
    let limits = SCRIPT.with_borrow(|script| script.poll_limits.clone());
    assert_eq!(limits, [1, 1], "a poll's limit is the sink's room");
    assert!(pick(&mut disk, 1).is_empty(), "nothing is left");
}

#[test]
fn a_failed_poll_of_the_second_pair_turns_the_driver_gone_behind_the_first_pair_s_delivery() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = driver("scripted:pairs-failed", limits_of(8, 10, 2), 2, &mut pages);
    for token in 0..2 {
        assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
    }
    assert_eq!(placed(), [0, 1]);
    SCRIPT.with_borrow_mut(|script| script.poll.extend([(1, true), (-libc::ENXIO, true)]));
    let mark = calls().len();
    assert_eq!(
        pick(&mut disk, 8),
        [0],
        "the healthy poll's terminal is delivered, and the failed poll's is held"
    );
    assert_eq!(polled_from(mark), [0, 1]);
    assert!(disk.lost());
    assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
    assert!(!disk.drained());
    let mark = calls().len();
    assert!(
        pick(&mut disk, 8).is_empty(),
        "the held terminal stays with the driver"
    );
    assert!(polled_from(mark).is_empty(), "a gone driver polls no pair");
    assert_eq!(
        submit(&mut disk, Kind::Read, 2, &mut pages),
        Err(RefusalReason::DeviceGone)
    );
}

#[test]
fn a_failed_poll_of_the_pair_polled_first_leaves_the_other_pair_unpolled() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = driver(
        "scripted:pairs-failed-first",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    for token in 0..2 {
        assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
    }
    assert_eq!(placed(), [0, 1]);
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, true)));
    let mark = calls().len();
    assert!(
        pick(&mut disk, 8).is_empty(),
        "the failed poll's terminal is held, and the other pair's command stays out"
    );
    assert_eq!(
        polled_from(mark).len(),
        1,
        "the pick ends at its first failed poll"
    );
    assert!(disk.lost());
    assert!(!disk.drained(), "a pair with a command out went unpolled");
}

#[test]
fn a_proven_stop_frees_every_pair_and_ends_the_commands_of_each() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = driver("scripted:pairs-stopped", limits_of(8, 10, 2), 2, &mut pages);
    for token in 0..3 {
        assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
    }
    assert_eq!(placed(), [0, 1, 0]);
    let mark = calls().len();
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    let freed = named_from(Call::Free, mark);
    assert!(freed.is_empty(), "no pair is freed ahead of the proof");
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(named_from(Call::Free, mark), [0, 1]);
    let aborted = SCRIPT.with_borrow(|script| script.origins.len());
    assert_eq!(
        aborted, 3,
        "the frees ran the callback of each command once"
    );
    assert!(
        pick(&mut disk, 8).is_empty(),
        "a proven stop reports no command"
    );
    assert_eq!(
        submit(&mut disk, Kind::Read, 3, &mut pages),
        Err(RefusalReason::DeviceGone)
    );
}

#[test]
fn an_attach_takes_the_pairs_it_asks_while_the_controller_grants_them_and_states_them() {
    let rows = [
        (
            1,
            None,
            10,
            Some((1, 6)),
            1,
            "one pair of 6 commands, as an attach that asks none more",
        ),
        (2, None, 10, Some((2, 10)), 2, "two pairs hold the 10 asked"),
        (
            2,
            None,
            100,
            Some((2, 12)),
            2,
            "two pairs of 6 bound the depth",
        ),
        (
            4,
            Some(2),
            100,
            Some((2, 12)),
            3,
            "the controller grants two of the four",
        ),
        (
            2,
            Some(1),
            10,
            Some((1, 6)),
            2,
            "the controller grants one of the two",
        ),
        (2, Some(0), 10, None, 1, "the controller grants none"),
    ];
    let first = NonNull::<spdk_sys::spdk_nvme_qpair>::dangling()
        .as_ptr()
        .addr();
    for (row, (asked, granted, depth, taken, allocations, why)) in rows.into_iter().enumerate() {
        SCRIPT.take();
        let bdf = format!("scripted:pairs-asked-{row}");
        script(&bdf, SERIAL, 9);
        SCRIPT.with_borrow_mut(|script| {
            script.facts = Some(NamespaceFacts {
                max_queue_size: 8,
                ..facts()
            });
            script.granted_pairs = granted;
        });
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let config = SpdkConfig {
            queue_depth: depth,
            queue_pairs: asked,
            ..CONFIG
        };
        let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
        let attached = configure_with(&bdf, &mut registration, config, limits);
        assert_eq!(count(Call::AllocQpair), allocations, "{why}");
        let Some((pairs, depth)) = taken else {
            assert!(matches!(attached, Err(SpdkAttachError::Qpair(_))), "{why}");
            continue;
        };
        let disk = attached.unwrap_or_else(|error| panic!("{why}: {error}"));
        let granted = QueueGrant {
            entries: 8,
            commands: 6,
            pairs,
        };
        let stated = disk.attach_facts().unwrap().identify.queue();
        assert_eq!(stated, Some(granted), "{why}");
        assert_eq!(disk.geometry().queue_depth, depth, "{why}");
        let held = SCRIPT.with_borrow(|script| script.live_pairs.clone());
        let lowest: Vec<usize> = (first..).take(pairs as usize).collect();
        assert_eq!(
            held, lowest,
            "{why}: the controller's lowest free queues, in order"
        );
        stop(disk, registration);
        let left = SCRIPT.with_borrow(|script| script.live_pairs.clone());
        assert!(left.is_empty(), "{why}: the stop freed each pair");
    }
}

#[test]
fn on_nvme_a_kick_sends_the_held_reads_in_the_reverse_of_their_submits_and_polls_each_pair_with_an_entry_unrung()
 {
    use Kind::{Read, Write};
    let mut pages = vec![0u8; 8 * PAGE];
    let disk = driver("scripted:pairs-kicked", limits_of(8, 10, 2), 2, &mut pages);
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    let turn = [
        (Read, 0, "the first object's first piece"),
        (Read, 8, "the second object"),
        (Read, 1, "the first object's second piece"),
        (Write, 30, "a write"),
    ];
    for (token, (kind, unit, why)) in turn.into_iter().enumerate() {
        let taken = submit_at(&mut disk, kind, (token as u64, unit), &mut pages);
        assert_eq!(taken, Ok(()), "{why}");
    }
    assert_eq!(reached(), [(true, 30)], "each read waits");
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0; 2]));
    let mark = calls().len();
    disk.kick();
    let sent = [(true, 30), (false, 1), (false, 8), (false, 0)];
    assert_eq!(
        reached(),
        sent,
        "the kick sends the reads, the last submitted first"
    );
    assert_eq!(placed(), [0, 0, 1, 0], "the write, then the reads as sent");
    assert_eq!(
        polled_from(mark),
        [0, 1],
        "one poll of each pair, which rings the entries written to it"
    );
    let limits = SCRIPT.with_borrow(|script| script.poll_limits.clone());
    assert_eq!(
        limits,
        [1, 1],
        "a kick's poll takes one completion at the most"
    );
    let mark = calls().len();
    disk.kick();
    assert_eq!(
        calls().len(),
        mark,
        "a second kick finds nothing held and no entry unrung"
    );
    let mut picked = pick(&mut disk, 8);
    picked.sort_unstable();
    assert_eq!(picked, [0, 1, 2, 3], "each command is reported once");
    assert_eq!(reached(), sent, "the pick sends no read again");
}

#[test]
fn a_completion_that_a_kick_s_poll_takes_is_reported_once_by_the_next_pick() {
    let mut pages = vec![0u8; 4 * PAGE];
    let disk = driver(
        "scripted:pairs-kick-took",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    assert_eq!(submit(&mut disk, Kind::Write, 0, &mut pages), Ok(()));
    disk.kick();
    assert_eq!(count(Call::Poll), 1, "the kick polls the write's pair");
    assert_eq!(
        pick(&mut disk, 8),
        [0],
        "the pick delivers what the kick's poll took"
    );
    assert_eq!(
        count(Call::Poll),
        1,
        "no command is out, so the pick polls no pair"
    );
    assert!(pick(&mut disk, 8).is_empty(), "the write is reported once");
}

#[test]
fn a_kick_polls_no_pair_that_a_pick_polled_behind_its_last_entry_and_none_on_ebs_or_hdd() {
    use Kind::{Read, Write};
    let mut pages = vec![0u8; 4 * PAGE];
    let disk = driver(
        "scripted:pairs-kick-rung",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    assert_eq!(submit(&mut disk, Write, 0, &mut pages), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(0));
    assert!(pick(&mut disk, 8).is_empty(), "the device has not finished");
    assert_eq!(
        count(Call::Poll),
        1,
        "the pick's poll rang the write's entry"
    );
    let mark = calls().len();
    disk.kick();
    assert_eq!(calls().len(), mark, "no entry is unrung behind the pick");
    assert_eq!(pick(&mut disk, 8), [0]);
    for kind in [DeviceKind::Ebs, DeviceKind::Hdd] {
        let mut pages = vec![0u8; 4 * PAGE];
        let address = format!("scripted:pairs-kick-{kind}");
        let disk = driver(&address, limits_of(8, 10, 2), 2, &mut pages);
        let mut disk = of_kind(disk, kind);
        assert_eq!(submit(&mut disk, Read, 0, &mut pages), Ok(()), "{kind}");
        assert_eq!(submit(&mut disk, Write, 1, &mut pages), Ok(()), "{kind}");
        let mark = calls().len();
        disk.kick();
        assert_eq!(calls().len(), mark, "{kind}: the next pick rings");
        let mut picked = pick(&mut disk, 8);
        picked.sort_unstable();
        assert_eq!(picked, [0, 1], "{kind}");
    }
}

#[test]
fn a_kick_whose_poll_fails_turns_the_driver_gone_and_a_gone_driver_s_kick_sends_no_held_read() {
    use Kind::{Read, Write};
    let mut pages = vec![0u8; 4 * PAGE];
    let disk = driver(
        "scripted:pairs-kick-failed",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    assert_eq!(submit(&mut disk, Write, 0, &mut pages), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.poll.push_back((-libc::ENXIO, true)));
    disk.kick();
    assert!(disk.lost(), "a failed poll is a failed poll in a kick too");
    assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
    assert!(
        pick(&mut disk, 8).is_empty(),
        "the failed poll certified nothing"
    );

    let mut pages = vec![0u8; 4 * PAGE];
    let disk = driver(
        "scripted:pairs-kick-gone",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    assert_eq!(submit_at(&mut disk, Read, (0, 0), &mut pages), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
    assert_eq!(
        submit_at(&mut disk, Write, (1, 30), &mut pages),
        Err(RefusalReason::DeviceGone),
        "the native layer refuses the write and the driver turns gone"
    );
    let mark = calls().len();
    disk.kick();
    assert_eq!(
        calls().len(),
        mark,
        "a gone driver's kick makes no native call"
    );
    assert!(reached().is_empty(), "the held read is not sent");
}

#[test]
fn a_stop_with_a_read_held_and_an_entry_unrung_sends_no_read_and_polls_no_pair() {
    use Kind::{Read, Write};
    let mut pages = vec![0u8; 4 * PAGE];
    let disk = driver(
        "scripted:pairs-stopped-unrung",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    assert_eq!(submit_at(&mut disk, Write, (0, 30), &mut pages), Ok(()));
    assert_eq!(submit_at(&mut disk, Read, (1, 0), &mut pages), Ok(()));
    assert_eq!(
        reached(),
        [(true, 30)],
        "premise: the read is held, and no poll has rung the write's entry"
    );
    assert_eq!(count(Call::Poll), 0);
    let mark = calls().len();
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    let stopping = calls().len();
    disk.kick();
    assert_eq!(
        calls().len(),
        stopping,
        "a kick behind the disable's start makes no native call"
    );
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(named_from(Call::Free, mark), [0, 1]);
    let stopped = calls().len();
    disk.kick();
    assert_eq!(
        calls().len(),
        stopped,
        "a stopped driver's kick names no freed pair"
    );
    assert!(polled_from(mark).is_empty(), "the stop polls no pair");
    assert_eq!(
        reached(),
        [(true, 30)],
        "the held read never reaches the native layer"
    );
    assert!(
        pick(&mut disk, 8).is_empty(),
        "a proven stop reports no command"
    );
}

#[test]
fn a_completion_inside_the_poll_of_another_pair_than_its_command_s_turns_the_driver_gone_and_certifies_nothing()
 {
    for crossed in [false, true] {
        let mut pages = vec![0u8; 4 * PAGE];
        let address = format!("scripted:pairs-crossed-{crossed}");
        let mut disk = driver(&address, limits_of(8, 10, 2), 2, &mut pages);
        for token in 0..2 {
            assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
        }
        assert_eq!(placed(), [0, 1], "premise: one command on each pair");
        if crossed {
            SCRIPT.with_borrow_mut(|script| {
                let second = script.queued.pop_back().unwrap();
                assert_eq!(script.submits[second].qpair, SCRIPTED_QPAIR + 1);
                script.replay.push_back((second, Some(0)));
            });
        }
        let mark = calls().len();
        let mut picked = pick(&mut disk, 8);
        picked.sort_unstable();
        let ran = SCRIPT.with_borrow(|script| script.origins.len());
        assert_eq!(ran, 2, "crossed {crossed}: each command's one callback ran");
        let witness = disk.witness();
        let held = (witness.accepted, witness.staged, witness.certified);
        assert_eq!(
            (witness.crossed, witness.strays),
            (u64::from(crossed), 0),
            "crossed {crossed}: the driver counts the one crossed terminal, and no stray"
        );
        if crossed {
            assert_eq!(
                polled_from(mark),
                [0],
                "premise: both callbacks ran inside the first pair's poll"
            );
            assert!(picked.is_empty(), "the poll certifies neither terminal");
            assert_eq!(held, (2, 2, 0), "both terminals stay held");
            assert!(disk.lost());
            assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
            assert_eq!(
                submit(&mut disk, Kind::Read, 2, &mut pages),
                Err(RefusalReason::DeviceGone)
            );
        } else {
            assert_eq!(polled_from(mark), [0, 1]);
            assert_eq!(picked, [0, 1], "each pair's own poll delivers its command");
            assert_eq!(held, (0, 0, 0));
            assert!(!disk.lost());
        }
    }
}
