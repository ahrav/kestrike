use std::ptr::NonNull;

use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, QuiesceStatus, RefusalReason,
};
use super::super::geometry::DeviceRange;
use super::super::identify::{IdentifySnapshot, TransferLimits};
use super::super::identify_tests::SERIAL;
use super::attach_tests::{CONFIG, configure_binding, configure_with, local_drive, script, stop};
use super::disk::{SCRIPTED_QPAIR, SpdkAttachError, SpdkConfig, SpdkDisk};
use super::disk_tests::{Call, Kind, SCRIPT, Scripted, calls, count, facts, live_rings, register};
use super::limits::{Limits, NamespaceFacts, Slice, completion_cap};
use super::native::Pointers;
use super::staging::LOOKED;
use crate::bind::DeviceKind;
use crate::native::{Environment, registration_tests};
use crate::storage::volume_fixture::facts_for;
use crate::storage::{AttachFacts, ControllerEvent, QueueGrant, ReservationLimits};

const PAGE: usize = 4096;

pub(super) fn limits_of(entries: u32, requested: u32, pairs: u32) -> Limits {
    let facts = NamespaceFacts {
        max_queue_size: entries,
        ..facts()
    };
    facts.limits(requested).unwrap().over(requested, pairs)
}

pub(super) fn driver(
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

pub(super) fn submit_at(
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
    submit_to(disk, kind, (token, unit), memory)
}

/// Each page of `pages` once, so that a submit makes no reference over a page that an earlier command holds.
fn parted(pages: &mut [u8]) -> Vec<DmaRange> {
    let (parted, _) = pages.as_chunks_mut::<PAGE>();
    let range = |(at, page)| DmaRange::new(NonNull::from(page).cast(), at * PAGE, PAGE as u32);
    parted.iter_mut().enumerate().map(range).collect()
}

/// Stops `disk`, which ends each command that is out, so that its pages can go.
pub(super) fn stopped(disk: &mut SpdkDisk<'_, Scripted>) {
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(disk.witness().accepted, 0);
}

fn submit_to(
    disk: &mut SpdkDisk<'_, Scripted>,
    kind: Kind,
    (token, unit): (u64, u64),
    memory: DmaRange,
) -> Result<(), RefusalReason> {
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

pub(super) fn named_from(named: Call, call: usize) -> Vec<usize> {
    let made = calls();
    SCRIPT.with_borrow(|script| {
        (made.iter().zip(&script.handles).skip(call))
            .filter(|(made, _)| **made == named)
            .map(|(_, handle)| handle - SCRIPTED_QPAIR)
            .collect()
    })
}

pub(super) fn pick(disk: &mut SpdkDisk<'_, Scripted>, room: usize) -> Vec<u64> {
    let mut out: Vec<Completion> = Vec::with_capacity(room);
    disk.pick_completions(&mut CompletionSink::new(&mut out, room));
    out.iter()
        .map(|completion| completion.token.raw())
        .collect()
}

pub(super) fn of_kind(
    mut disk: SpdkDisk<'static, Scripted>,
    kind: DeviceKind,
) -> SpdkDisk<'static, Scripted> {
    let facts = disk.attach_facts().cloned().unwrap();
    disk.set_facts_as(kind, facts);
    disk
}

/// One reaping pick into an output of `room`: its answer, the count of the entries its polls took, and the
/// tokens it delivered.
fn take(disk: &mut SpdkDisk<'_, Scripted>, room: usize) -> (usize, Vec<u64>) {
    let mut out: Vec<Completion> = Vec::with_capacity(room);
    let taken = disk.pick_arrived(&mut CompletionSink::new(&mut out, room));
    let tokens = out.iter().map(|completion| completion.token.raw());
    (taken, tokens.collect())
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
    let sectors = (PAGE / 512) as u64;
    SCRIPT.with_borrow_mut(|script| {
        script.medium = true;
        let stored = (0..32 * sectors).map(|lba| (lba, vec![(lba / sectors) as u8 + 1; 512]));
        script.media = stored.collect();
    });
    let parts = parted(&mut pages);
    for (token, (kind, unit, why)) in turn.into_iter().enumerate() {
        let taken = submit_to(&mut disk, kind, (token as u64, unit), parts[token]);
        assert_eq!(taken, Ok(()), "{why}");
    }
    assert_eq!(
        reached(),
        [(true, 30)],
        "the write goes at its submit, and each read waits for the pick"
    );
    let mut picked: Vec<u64> = (0..3).flat_map(|_| pick(&mut disk, 8)).collect();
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
    for (token, (kind, unit, why)) in turn.into_iter().enumerate() {
        let held = if kind == Read { unit as u8 + 1 } else { 0 };
        let page = &pages[token * PAGE..][..PAGE];
        assert!(page.iter().all(|&byte| byte == held), "{why}: {}", page[0]);
    }

    let mut pages = vec![0u8; 8 * PAGE];
    let mut ebs = driver(
        "scripted:pairs-unturned",
        limits_of(8, 10, 2),
        2,
        &mut pages,
    );
    let parts = parted(&mut pages);
    for (token, unit) in [(0, 0), (1, 1)] {
        let taken = submit_to(&mut ebs, Read, (token, unit), parts[token as usize]);
        assert_eq!(taken, Ok(()));
    }
    assert_eq!(
        reached(),
        [(false, 0), (false, 1)],
        "on ebs each read goes at its submit, in the order of the submits"
    );
    stopped(&mut ebs);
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
        let range = DeviceRange::new(9 * PAGE as u64, PAGE as u32).unwrap();
        let at = 2 * PAGE;
        let memory = DmaRange::new(
            NonNull::from(&mut pages[at..at + PAGE]).cast(),
            at,
            PAGE as u32,
        );
        let refusal =
            unsafe { disk.submit_read(CommandToken::from_raw(2), range, memory) }.unwrap_err();
        assert_eq!(
            (refusal.reason, refusal.code),
            (RefusalReason::DeviceGone, Some(code))
        );
    }
}

#[test]
fn a_held_nvme_read_does_not_start_after_the_shared_translation_was_revoked() {
    use crate::storage::{Fenced, PoolKind};

    SCRIPT.take();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let (mut registration, stale) = registration_tests::ready_until_stale(&env, &arena);
    let leased = SpdkDisk::<Scripted>::scripted_leased(
        "scripted:held-recheck",
        limits_of(8, 6, 1),
        &mut registration,
    );
    let mut disk = of_kind(leased, DeviceKind::Nvme);
    disk.enable_reservations(&registration).unwrap();
    disk.admit_medium(&Fenced::assumed_for(disk.own()));
    let page = arena.acquire(PoolKind::ReadResponse).unwrap();
    let memory = page.range(PAGE as u32).unwrap();
    let range = DeviceRange::new(0, PAGE as u32).unwrap();
    // SAFETY: the page stays live and untouched through the proven stop.
    unsafe { disk.submit_read(CommandToken::from_raw(1), range, memory) }.unwrap();
    assert_eq!(
        count(Call::Submit),
        0,
        "the read has not reached the device"
    );
    stale();
    assert!(registration.recheck().is_err());
    assert!(!registration.is_ready());
    let picked = pick(&mut disk, 1);
    let observation = (count(Call::Submit), picked, disk.lost());
    let spare = arena.acquire(PoolKind::ReadResponse).unwrap();
    let spare_memory = spare.range(PAGE as u32).unwrap();
    // SAFETY: this second page is disjoint and also stays live through the stop.
    let refusal = unsafe { disk.submit_read(CommandToken::from_raw(2), range, spare_memory) }.err();
    let event = disk.controller_event();
    let latched = disk.loss_word().is_some_and(|word| word.is_lost());
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    registration
        .device_stopped(disk.stop_proof().unwrap())
        .unwrap();
    assert!(
        disk.detach(&registration_tests::undone(registration))
            .is_ok()
    );
    assert_eq!(observation, (0, vec![], true));
    assert!(latched, "the loss word is latched for the lane thread");
    assert_eq!(
        refusal.map(|r| (r.reason, r.code)),
        Some((RefusalReason::DeviceGone, Some(libc::ESTALE)))
    );
    assert_eq!(
        event, None,
        "a translation change is not a controller reset"
    );
}

#[test]
fn two_held_reads_on_the_two_pairs_stay_unsent_behind_a_withdrawn_registration() {
    for withdrawn in [false, true] {
        SCRIPT.take();
        let bdf = format!("scripted:held-two-pairs-{withdrawn}");
        script(&bdf, SERIAL, 9);
        SCRIPT.with_borrow_mut(|script| {
            script.facts = Some(NamespaceFacts {
                max_queue_size: 8,
                ..facts()
            });
        });
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let (mut registration, stale) = registration_tests::ready_until_stale(&env, &arena);
        let config = SpdkConfig {
            queue_depth: 10,
            queue_pairs: 2,
            ..CONFIG
        };
        let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
        let attached = configure_with(&bdf, &mut registration, config, limits).unwrap();
        let mut disk = of_kind(attached, DeviceKind::Nvme);
        let mut pages = vec![0u8; 4 * PAGE];
        let len = u32::try_from(pages.len()).unwrap();
        disk.mark_verified(DmaRange::new(NonNull::from(&mut pages[..]).cast(), 0, len));
        for (token, unit) in [(0, 0), (1, 8)] {
            let taken = submit_at(&mut disk, Kind::Read, (token, unit), &mut pages);
            assert_eq!(taken, Ok(()), "withdrawn {withdrawn}: read {token}");
        }
        assert_eq!(
            count(Call::Submit),
            0,
            "premise, withdrawn {withdrawn}: both reads are held"
        );
        if withdrawn {
            stale();
            assert!(registration.recheck().is_err());
            assert!(!registration.is_ready());
        }
        let mut picked = pick(&mut disk, 2);
        picked.sort_unstable();
        let sent: Vec<usize> = SCRIPT.with_borrow(|script| {
            (script.submits.iter())
                .map(|submitted| submitted.qpair)
                .collect()
        });
        let pairs = SCRIPT.with_borrow(|script| script.live_pairs.clone());
        let accepted = disk.witness().accepted;
        if withdrawn {
            assert!(
                sent.is_empty(),
                "neither held read reaches a pair: {sent:?}"
            );
            assert!(picked.is_empty());
            assert!(disk.lost());
            assert!(disk.loss_word().is_some_and(|word| word.is_lost()));
            assert_eq!(disk.controller_event(), None);
            assert_eq!(accepted, 2, "both reads stay accepted until the stop");
            assert_eq!(
                submit_at(&mut disk, Kind::Read, (2, 20), &mut pages),
                Err(RefusalReason::DeviceGone)
            );
        } else {
            assert_eq!(
                sent,
                [pairs[1], pairs[0]],
                "premise: one read stands on each pair, and the pick sends the last submitted first"
            );
            assert_eq!(picked, [0, 1]);
            assert!(!disk.lost());
            assert_eq!(accepted, 0);
        }
        stop(disk, registration);
    }
}

/// Every place of both pairs of a local drive's attach holds a kept read of the largest transfer, and the scripted layer refuses a submit that finds no request left of those its own pair was allocated with. It would split a longer command and take a request for each part, which no kept read makes it do.
///
/// A third turn takes one request from one pair alone, so the two counts differ by one: that pair refuses its last read, and the other finds a request for each. A refusal ends the turn's sends, and the read kept first is sent last, so that one stands on the short pair. Where that is the second pair, a read of the first has left ahead of it and is still out. The refusal is the controller's loss, and the driver keeps all twelve reads, the refused one among them, up to its stop.
#[test]
fn on_nvme_a_kept_read_in_each_place_of_each_pair_finds_its_request() {
    for short in [0, 1] {
        SCRIPT.take();
        let entry = local_drive(&format!("scripted:held-every-place-{short}"));
        let largest = SCRIPT.with_borrow_mut(|script| {
            script.bounded = true;
            let facts = script.facts.as_mut().unwrap();
            facts.max_queue_size = 8;
            facts.max_transfer
        });
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let config = SpdkConfig {
            queue_depth: 100,
            queue_pairs: 2,
            ..CONFIG
        };
        let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
        let mut disk = configure_binding(&entry, &mut registration, config, limits).unwrap();
        let (depth, len) = (disk.geometry().queue_depth, disk.geometry().max_transfer);
        assert_eq!((depth, len), (12, largest), "premise");
        let mut pages = vec![0u8; (depth * len) as usize];
        let whole = NonNull::from(&mut pages[..]).cast::<u8>();
        disk.mark_verified(DmaRange::new(whole, 0, depth * len));
        let live = SCRIPT.with_borrow(|script| [script.live_pairs[0], script.live_pairs[1]]);
        for turn in 1..=3 {
            let (mut taken, mut refuses) = ([6, 6], Vec::new());
            if turn == 3 {
                taken[short] -= 1;
                refuses.push((live[short], -libc::ENOMEM));
                SCRIPT.with_borrow_mut(|script| {
                    *script.requests.get_mut(&live[short]).unwrap() -= 1;
                });
            }
            let sent = count(Call::Submit);
            for read in 0..depth {
                let at = (read * len) as usize;
                // SAFETY: each token's range lies inside `pages`, apart from every other's.
                let memory = DmaRange::new(unsafe { whole.add(at) }, at, len);
                let device = DeviceRange::new(u64::from(3 * read * len), len).unwrap();
                let token = CommandToken::from_raw(read.into());
                // SAFETY: no reference into `pages` is made while a read is out.
                let kept = unsafe { disk.submit_read(token, device, memory) };
                assert_eq!(kept, Ok(()), "turn {turn}, read {read}");
                if (turn, short, read) == (3, 1, 0) {
                    SCRIPT.with_borrow_mut(|script| script.finished.push_back(0));
                    assert!(pick(&mut disk, 1).is_empty(), "premise: it left and is out");
                }
            }
            let mut picked = Vec::new();
            while picked.len() < depth as usize && !disk.lost() {
                let more = pick(&mut disk, depth as usize);
                assert!(disk.lost() || !more.is_empty(), "turn {turn}: {picked:?}");
                picked.extend(more);
            }
            let of = |refused: bool| {
                SCRIPT.with_borrow(|script| {
                    (script.submits[sent..].iter())
                        .filter(|submitted| (submitted.rc != 0) == refused)
                        .map(|submitted| (submitted.qpair, submitted.rc))
                        .collect::<Vec<_>>()
                })
            };
            let (found, refused) = (of(false), of(true));
            let found = live.map(|pair| found.iter().filter(|sent| sent.0 == pair).count());
            assert_eq!(
                (found, refused),
                (taken, refuses),
                "short {short}, turn {turn}: the reads that found a request on each pair, and a refused one"
            );
            let (loss, out) = match turn {
                3 => (Some(ControllerEvent::Reset), depth as usize),
                _ => (None, 0),
            };
            assert_eq!(
                (disk.controller_event(), disk.witness().accepted),
                (loss, out),
                "short {short}, turn {turn}: the loss, and the reads that are still out"
            );
        }
        stop(disk, registration);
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
    let parts = parted(&mut pages);
    let mut read = |at: u64| submit_to(&mut disk, Kind::Read, (at, at), parts[at as usize]);
    assert_eq!(read(0), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    assert_eq!(read(1), Err(RefusalReason::QueueFull));
    assert_eq!(read(2), Ok(()));
    assert_eq!(read(1), Ok(()));
    assert_eq!(
        placed(),
        [0, 0, 1, 0],
        "the unit behind the refused read alone goes by the count, none beside 1, and the retry begins where the first pair's accepted read ended, as the refused submit did"
    );
    stopped(&mut disk);
}

#[test]
fn a_refused_read_that_is_retried_at_once_goes_beside_the_read_it_touches() {
    let mut pages = vec![0u8; 2 * PAGE];
    let address = "scripted:pairs-refused-at-once";
    let mut disk = driver(address, limits_of(8, 10, 2), 2, &mut pages);
    let parts = parted(&mut pages);
    let mut read = |at: u64| submit_to(&mut disk, Kind::Read, (at, at), parts[at as usize]);
    assert_eq!(read(0), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    assert_eq!(read(1), Err(RefusalReason::QueueFull));
    assert_eq!(read(1), Ok(()));
    assert_eq!(
        placed(),
        [0, 0, 0],
        "the refusal keeps what the driver holds of the accepted read, so the retry goes beside it and not by the count"
    );
    stopped(&mut disk);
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
fn a_read_that_no_read_out_touches_is_placed_with_no_look_at_the_reads_that_are_out() {
    let mut pages = vec![0u8; 7 * PAGE];
    let mut disk = driver("scripted:pairs-apart", limits_of(8, 10, 2), 2, &mut pages);
    let before = LOOKED.get();
    for (token, unit) in [(0, 0), (1, 8), (2, 16), (3, 24)] {
        let read = submit_at(&mut disk, Kind::Read, (token, unit), &mut pages);
        assert_eq!(read, Ok(()), "read {token}");
    }
    SCRIPT.with_borrow_mut(|script| script.finished.extend([1, 0]));
    assert_eq!(pick(&mut disk, 8), [0], "the read of unit 0 ends");
    assert_eq!(submit_at(&mut disk, Kind::Read, (4, 1), &mut pages), Ok(()));
    assert_eq!(
        LOOKED.get(),
        before,
        "four reads eight units apart, and one that begins where an ended read ended"
    );
    SCRIPT.with_borrow_mut(|script| script.finished.extend([0, 1]));
    assert_eq!(pick(&mut disk, 8), [2], "the read of unit 16 ends");
    assert_eq!(
        submit_at(&mut disk, Kind::Read, (5, 15), &mut pages),
        Ok(())
    );
    assert_eq!(
        LOOKED.get(),
        before,
        "unit 15 ends where an ended read began"
    );
    assert_eq!(submit_at(&mut disk, Kind::Read, (6, 9), &mut pages), Ok(()));
    assert!(
        LOOKED.get() > before,
        "unit 9 begins where the read of unit 8 ends"
    );
    assert_eq!(
        placed(),
        [0, 1, 0, 1, 0, 0, 1],
        "the first six go by the count, and the last beside the read of unit 8 with 2 out on each pair"
    );
}

#[test]
fn a_driver_of_one_pair_places_a_read_with_no_look_at_the_reads_that_are_out() {
    for (kind, pairs) in [
        (DeviceKind::Ebs, 1),
        (DeviceKind::Nvme, 1),
        (DeviceKind::Ebs, 2),
        (DeviceKind::Nvme, 2),
    ] {
        let row = format!("{kind} with {pairs} pairs");
        let mut pages = vec![0u8; 8 * PAGE];
        let address = format!("scripted:pairs-looks-{kind}-{pairs}");
        let disk = driver(&address, limits_of(8, 6, pairs), pairs, &mut pages);
        let mut disk = of_kind(disk, kind);
        let before = LOOKED.get();
        for (token, unit) in [(0, 0), (1, 1), (2, 8), (3, 16), (4, 7), (5, 24)] {
            let taken = submit_at(&mut disk, Kind::Read, (token, unit), &mut pages);
            assert_eq!(taken, Ok(()), "{row}: read {token}");
        }
        assert_eq!(
            LOOKED.get() == before,
            pairs == 1,
            "{row}: a read is compared with the reads that are out only where the driver has a choice of pair"
        );
        assert_eq!(
            submit_at(&mut disk, Kind::Read, (6, 32), &mut pages),
            Err(RefusalReason::QueueFull),
            "{row}: the depth of 6 is taken"
        );
        let mut picked: Vec<u64> = (0..3).flat_map(|_| pick(&mut disk, 8)).collect();
        picked.sort_unstable();
        assert_eq!(picked, [0, 1, 2, 3, 4, 5], "{row}");
        let mut used = placed();
        used.sort_unstable();
        used.dedup();
        assert_eq!(used.len(), pairs as usize, "{row}: the reads use each pair");
    }
}

#[test]
fn a_write_leaves_the_first_pair_only_once_it_is_full_and_the_depth_is_both_pairs_commands() {
    let mut pages = vec![0u8; 13 * PAGE];
    let limits = limits_of(8, 100, 2);
    let mut disk = driver("scripted:pairs-full", limits, 2, &mut pages);
    assert_eq!(disk.geometry().queue_depth, 12, "two pairs of 6 commands");
    let parts = parted(&mut pages);
    let submit =
        |disk: &mut _, kind, token| submit_to(disk, kind, (token, 0), parts[token as usize]);
    for token in 0..7 {
        assert_eq!(submit(&mut disk, Kind::Write, token), Ok(()));
    }
    for token in 7..12 {
        assert_eq!(submit(&mut disk, Kind::Read, token), Ok(()));
    }
    assert_eq!(
        placed(),
        [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1],
        "six writes fill the first pair, the seventh and the five reads take the second"
    );
    for kind in [Kind::Read, Kind::Write] {
        assert_eq!(
            submit(&mut disk, kind, 12),
            Err(RefusalReason::QueueFull),
            "{kind:?}: the thirteenth command"
        );
    }
    assert_eq!(
        count(Call::Submit),
        12,
        "a full driver makes no native submit"
    );
    assert_eq!(completion_cap(limits.io_queue_size), 2, "premise");
    let mut picked = Vec::new();
    for ends in [4, 8, 12] {
        picked.extend(pick(&mut disk, 12));
        assert_eq!(picked.len(), ends, "a pick's poll of each pair takes two");
    }
    picked.sort_unstable();
    assert_eq!(picked, (0..12).collect::<Vec<_>>());
    for token in 0..6 {
        assert_eq!(submit(&mut disk, Kind::Write, token), Ok(()));
    }
    assert_eq!(
        placed()[12..],
        [0; 6],
        "each delivered command gave its place on its pair back"
    );
    stopped(&mut disk);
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

/// A ring behind a reaping pick polls each pair that holds an entry written since its last ordinary poll and
/// counts those entries. Three writes go to the first pair and a read to the second, and an ordinary pick that
/// takes nothing rings all four. Three more writes go to the first pair and wait for their doorbell. A reaping
/// pick then polls the second pair and then the first, and the three writes keep waiting. The second pair's
/// poll takes one entry while its read stays out, so the read still counts as rung. The first pair's poll takes
/// two of its rung commands, so that pair holds four commands: one rung, three unrung. The pick counts three
/// entries and delivers the two writes. The ring polls the first pair alone and answers 3, the writes behind
/// the ordinary pick: a pair's count of rung entries falls by the commands a reaping poll ended, so the second
/// pair's count stays at 1 behind the entry its poll took.
/// A reaping poll that counted every command it left on the pair as rung would make the ring answer 0 with no
/// poll, and one that left the pair's count of rung entries alone would make it answer 1, the three less the
/// two terminals the reaping pick took.
#[test]
fn a_ring_behind_a_reaping_pick_polls_the_pair_it_left_entries_unrung_on_and_counts_them() {
    for kind in [DeviceKind::Nvme, DeviceKind::Ebs] {
        let mut pages = vec![0u8; 8 * PAGE];
        let case = format!("scripted:pairs-ring-behind-take-{kind}");
        let disk = driver(&case, limits_of(8, 10, 2), 2, &mut pages);
        let mut disk = of_kind(disk, kind);
        for token in 0..3 {
            assert_eq!(submit(&mut disk, Kind::Write, token, &mut pages), Ok(()));
        }
        assert_eq!(submit(&mut disk, Kind::Read, 3, &mut pages), Ok(()));
        SCRIPT.with_borrow_mut(|script| script.finished.extend([0, 0]));
        let mark = calls().len();
        assert!(
            pick(&mut disk, 8).is_empty(),
            "{kind}: nothing has finished"
        );
        assert_eq!(
            (placed(), polled_from(mark)),
            (vec![0, 0, 0, 1], vec![0, 1]),
            "{kind}: the ordinary pick rings the three writes of the first pair and the read of the second"
        );
        for token in 4..7 {
            assert_eq!(submit(&mut disk, Kind::Write, token, &mut pages), Ok(()));
        }
        assert_eq!(
            placed()[4..],
            [0; 3],
            "{kind}: three writes more wait unrung"
        );
        // The reaping pick polls the second pair first: that poll takes one entry while the pair's read stays out.
        SCRIPT.with_borrow_mut(|script| {
            script.finished.extend([0, 2]);
            script.children = 1;
        });
        let mark = calls().len();
        assert_eq!(
            (take(&mut disk, 8), named_from(Call::Reap, mark)),
            ((3, vec![0, 1]), vec![1, 0]),
            "{kind}: the reaping pick takes the second pair's entry, with its read still out, and the two oldest writes, which the ordinary pick rang"
        );
        assert!(
            polled_from(mark).is_empty(),
            "{kind}: it makes no ordinary poll"
        );
        SCRIPT.with_borrow_mut(|script| script.finished.push_back(0));
        let mark = calls().len();
        assert_eq!(
            (disk.ring(), polled_from(mark)),
            (3, vec![0]),
            "{kind}: the ring polls the first pair once, for the three writes behind the ordinary pick, and the second pair's read stays rung behind the entry its reap took"
        );
        let mark = calls().len();
        assert_eq!(
            (disk.ring(), calls().len()),
            (0, mark),
            "{kind}: a second ring makes no native call"
        );
        let mut left: Vec<u64> = (0..2).flat_map(|_| pick(&mut disk, 8)).collect();
        left.sort_unstable();
        assert_eq!(
            left,
            [2, 3, 4, 5, 6],
            "{kind}: each command is reported once"
        );
    }
}

/// An ordinary poll rings the submission doorbell only for the polled queue pair.
#[test]
fn a_poll_of_the_first_pair_leaves_the_second_pair_s_retried_read_unrung() {
    let mut pages = vec![0u8; 4 * PAGE];
    let mut disk = driver("scripted:pairs-retried", limits_of(8, 10, 2), 2, &mut pages);
    for token in 0..3 {
        assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
    }
    assert_eq!(placed(), [0, 1, 0]);
    SCRIPT.with_borrow_mut(|script| {
        script.finished.extend([1, 1, 0, 0]);
        script.retries.extend([1, 1]);
    });
    assert_eq!(
        [take(&mut disk, 8), take(&mut disk, 8)],
        [(2, vec![]), (0, vec![])],
        "premise: the library retries the oldest read of each pair, and the next pick starts at the first pair"
    );
    let unrung = || {
        SCRIPT.with_borrow(|script| {
            (script.unrung.iter())
                .map(|&at| script.submits[at].qpair - SCRIPTED_QPAIR)
                .collect::<Vec<_>>()
        })
    };
    assert_eq!(unrung(), [0, 1], "premise: one retried read a pair");
    let mark = calls().len();
    let first = pick(&mut disk, 1);
    assert_eq!(
        (first, polled_from(mark), unrung()),
        (vec![2], vec![0], vec![1]),
        "(the read handed over, the pairs polled, the pairs of the retried reads still unrung)"
    );
    let mark = calls().len();
    let second = pick(&mut disk, 1);
    assert_eq!(
        (second, polled_from(mark), unrung()),
        (vec![0], vec![1, 0], vec![]),
        "the second pair's poll rings its own read and finds nothing finished ahead of that ring"
    );
    assert_eq!(pick(&mut disk, 1), [1], "the second pair's read comes last");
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
fn a_held_read_is_not_sent_behind_an_observed_loss_or_the_start_of_a_stop() {
    for lost in [false, true] {
        let mut pages = vec![0u8; 4 * PAGE];
        let address = format!("scripted:held-before-event-{lost}");
        let disk = driver(&address, limits_of(8, 10, 2), 2, &mut pages);
        let mut disk = of_kind(disk, DeviceKind::Nvme);
        disk.set_authority(crate::bind::authority_tests::prepared());
        assert_eq!(
            submit(&mut disk, Kind::Read, 0, &mut pages),
            Err(RefusalReason::NotVerified)
        );
        assert!(pick(&mut disk, 2).is_empty());
        assert_eq!(count(Call::Submit), 0);
        disk.admit_medium(&crate::storage::Fenced::assumed_for(disk.own()));
        assert_eq!(submit(&mut disk, Kind::Read, 0, &mut pages), Ok(()));
        assert_eq!(count(Call::Submit), 0);
        if lost {
            SCRIPT.with_borrow_mut(|s| s.submit_rc.push_back(-libc::ENXIO));
            assert_eq!(
                submit(&mut disk, Kind::Write, 1, &mut pages),
                Err(RefusalReason::DeviceGone)
            );
            assert!(disk.lost());
            assert!(pick(&mut disk, 2).is_empty());
        }
        assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        assert!(pick(&mut disk, 2).is_empty());
        assert_eq!(disk.witness().accepted, 1);
        assert_eq!(count(Call::Free), 0);
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        assert!(pick(&mut disk, 2).is_empty());
        assert_eq!(disk.witness().accepted, 0);
        assert_eq!(count(Call::Free), 2);
        assert_eq!(count(Call::Submit), usize::from(lost));
    }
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

/// If a poll runs another qpair's callback, the driver enters the lost state and retains both terminals. The
/// case runs over both picks, which expand one body: the ordinary pick, and the reaping pick, whose answer
/// counts the one entry its poll took from the polled pair's queue and nothing for the other pair's callback.
#[test]
fn a_completion_inside_another_pair_s_poll_turns_the_driver_gone_and_delivers_nothing() {
    for reaping in [false, true] {
        let mut pages = vec![0u8; 4 * PAGE];
        let address = format!("scripted:pairs-crossed-{reaping}");
        let mut disk = driver(&address, limits_of(8, 10, 2), 2, &mut pages);
        // One pick of the kind under test: the reaping pick's answer, `None` for the ordinary pick, and the
        // tokens delivered.
        let picked = |disk: &mut SpdkDisk<'_, Scripted>| match reaping {
            true => {
                let (taken, tokens) = take(disk, 8);
                (Some(taken), tokens)
            }
            false => (None, pick(disk, 8)),
        };
        let poll = if reaping { Call::Reap } else { Call::Poll };
        for token in 0..2 {
            assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
        }
        assert_eq!(placed(), [0, 1]);
        SCRIPT.with_borrow_mut(|script| script.finished.extend([0, 0]));
        let mark = calls().len();
        assert_eq!(
            picked(&mut disk),
            (reaping.then_some(0), vec![]),
            "reaping {reaping}: the device finished neither"
        );
        assert_eq!(
            named_from(poll, mark),
            [0, 1],
            "reaping {reaping}: the next pick starts at the second pair"
        );
        SCRIPT.with_borrow_mut(|script| {
            script.queued.retain(|&submission| submission != 0);
            script.replay.push_back((0, Some(0)));
        });
        let mark = calls().len();
        assert_eq!(
            picked(&mut disk),
            (reaping.then_some(1), vec![]),
            "reaping {reaping}: the second pair's poll ran the first pair's callback, so neither terminal is \
             delivered"
        );
        assert_eq!(
            named_from(poll, mark),
            [1],
            "reaping {reaping}: the first pair's command has ended, so its pair is not polled"
        );
        assert!(disk.lost(), "reaping {reaping}");
        assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
        assert!(!disk.drained(), "reaping {reaping}");
        let mark = calls().len();
        assert_eq!(
            picked(&mut disk),
            (reaping.then_some(0), vec![]),
            "reaping {reaping}: the held terminals stay with the driver"
        );
        assert!(
            named_from(poll, mark).is_empty(),
            "reaping {reaping}: a gone driver polls no pair"
        );
        assert_eq!(
            submit(&mut disk, Kind::Read, 2, &mut pages),
            Err(RefusalReason::DeviceGone)
        );
    }
}

#[test]
fn a_proven_stop_frees_every_pair_and_ends_the_commands_of_each() {
    for nvme in [false, true] {
        let mut pages = vec![0u8; 4 * PAGE];
        let address = format!("scripted:pairs-stopped-{nvme}");
        let mut disk = driver(&address, limits_of(8, 10, 2), 2, &mut pages);
        if nvme {
            disk = of_kind(disk, DeviceKind::Nvme);
        }
        for token in 0..3 {
            assert_eq!(submit(&mut disk, Kind::Read, token, &mut pages), Ok(()));
        }
        let sent = if nvme { 0 } else { 3 };
        assert_eq!(
            count(Call::Submit),
            sent,
            "nvme {nvme}: on nvme each read waits for a pick, and this stop has none ahead of its proof"
        );
        assert_eq!(disk.witness().accepted, 3);
        if !nvme {
            assert_eq!(placed(), [0, 1, 0]);
        }
        let mark = calls().len();
        assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
        let freed = named_from(Call::Free, mark);
        assert!(freed.is_empty(), "no pair is freed ahead of the proof");
        assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
        assert_eq!(named_from(Call::Free, mark), [0, 1]);
        let aborted = SCRIPT.with_borrow(|script| script.origins.len());
        assert_eq!(
            aborted, sent,
            "nvme {nvme}: the frees ran the callback of each command the native layer held, once"
        );
        assert_eq!(
            disk.witness().accepted,
            0,
            "nvme {nvme}: the proven stop ends every command, a held read among them"
        );
        assert!(
            pick(&mut disk, 8).is_empty(),
            "a proven stop reports no command"
        );
        assert_eq!(
            count(Call::Submit),
            sent,
            "nvme {nvme}: no read reaches a freed pair"
        );
        assert_eq!(
            submit(&mut disk, Kind::Read, 3, &mut pages),
            Err(RefusalReason::DeviceGone)
        );
    }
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
            assert_eq!(live_rings(), 0, "{why}: the rollback freed the ring");
            continue;
        };
        let disk = attached.unwrap_or_else(|error| panic!("{why}: {error}"));
        let granted = QueueGrant {
            entries: 8,
            commands: 6,
            pairs,
            part: 131_072,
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
        assert_eq!(
            live_rings(),
            allocations,
            "{why}: each allocation took a ring"
        );
        stop(disk, registration);
        let left = SCRIPT.with_borrow(|script| script.live_pairs.clone());
        assert!(left.is_empty(), "{why}: the stop freed each pair");
        assert_eq!(live_rings(), 0, "{why}: the detach freed each ring");
    }
}

#[test]
fn a_write_list_is_one_native_command_that_names_its_pieces_in_order_and_a_seam_off_a_page_is_refused_ahead_of_it()
 {
    let mut memory = vec![0u8; 12 * PAGE];
    let skew = memory.as_ptr().align_offset(PAGE);
    let pages = &mut memory[skew..skew + 10 * PAGE];
    for (page, bytes) in pages.chunks_mut(PAGE).enumerate() {
        bytes.fill(page as u8 + 1);
    }
    let mut disk = driver("scripted:pairs-list", limits_of(8, 10, 1), 1, pages);
    let base = NonNull::new(pages.as_mut_ptr()).unwrap();
    // SAFETY: each row's `at + len` lies inside the ten pages.
    let piece = |at: usize, len: usize| DmaRange::new(unsafe { base.add(at) }, at, len as u32);
    let device = |pages: usize| DeviceRange::new(3 * PAGE as u64, (pages * PAGE) as u32).unwrap();
    let listed = [
        piece(6 * PAGE, 2 * PAGE),
        piece(2 * PAGE, PAGE),
        piece(4 * PAGE, PAGE),
    ];
    // SAFETY: The pages stay mapped and unchanged, and the scripted layer reads them inside the call.
    let taken = unsafe { disk.submit_write_list(CommandToken::from_raw(1), device(4), &listed) };
    assert_eq!(taken.map_err(|refusal| refusal.reason), Ok(()));
    let sectors = (PAGE / 512) as u64;
    SCRIPT.with_borrow(|script| {
        let commands: Vec<_> = (script.submits.iter())
            .map(|submitted| (submitted.write, submitted.lba, submitted.count))
            .collect();
        assert_eq!(commands, [(true, 3 * sectors, 4 * sectors as u32)]);
        let expected: Vec<u8> = [7, 8, 3, 5].iter().flat_map(|&byte| [byte; PAGE]).collect();
        assert!(
            script.gathered == [expected],
            "the callbacks name the pieces in the list's order"
        );
    });
    let rows = [
        (
            "a later piece that starts off a page",
            vec![piece(0, PAGE), piece(2 * PAGE + 512, PAGE)],
            2,
        ),
        (
            "an earlier piece that ends off a page",
            vec![piece(4, PAGE), piece(2 * PAGE, PAGE)],
            2,
        ),
        (
            "a first piece off a multiple of 4",
            vec![piece(2, PAGE - 2), piece(PAGE, PAGE + 2)],
            2,
        ),
        (
            "lengths that sum to another length than the device range's",
            vec![piece(0, PAGE), piece(PAGE, PAGE)],
            3,
        ),
        ("an empty list", Vec::new(), 1),
    ];
    for (name, pieces, pages) in rows {
        // SAFETY: The pages stay mapped and unchanged during validation. `submit_write_list` rejects these ranges before native submission.
        let refused =
            unsafe { disk.submit_write_list(CommandToken::from_raw(2), device(pages), &pieces) };
        assert_eq!(
            refused.map_err(|refusal| refusal.reason),
            Err(RefusalReason::InvalidRange),
            "{name}"
        );
    }
    let inside = [piece(8, PAGE - 8), piece(PAGE, PAGE + 8)];
    // SAFETY: The pages stay mapped and unchanged, and the scripted layer reads them inside the call.
    let taken = unsafe { disk.submit_write_list(CommandToken::from_raw(3), device(2), &inside) };
    assert_eq!(
        taken.map_err(|refusal| refusal.reason),
        Ok(()),
        "a first piece may start at any multiple of 4 and a last piece may end anywhere"
    );
    assert_eq!(
        SCRIPT.with_borrow(|script| script.submits.len()),
        2,
        "the native layer saw the two accepted lists and no refused one"
    );
    let mut picked = pick(&mut disk, 4);
    picked.sort_unstable();
    assert_eq!(picked, [1, 3], "each list is one command with one terminal");
}

#[test]
fn a_write_list_of_a_driver_whose_range_begins_above_zero_leaves_at_the_range_s_base_plus_its_start()
 {
    use super::limits::Slice;
    use crate::storage::volume_fixture::facts_for;
    let mut memory = vec![0u8; 6 * PAGE];
    let skew = memory.as_ptr().align_offset(PAGE);
    let pages = &mut memory[skew..skew + 4 * PAGE];
    let limits = limits_of(8, 10, 1);
    let (capacity, transfer) = (limits.capacity, limits.transfer);
    let mut disk = driver("scripted:pairs-list-range", limits, 1, pages);
    let (base, length) = (16 * PAGE as u64, 8 * PAGE as u64);
    assert!(
        base + length <= capacity,
        "premise: the range lies in {capacity} bytes"
    );
    disk.set_facts(facts_for(capacity, transfer));
    disk.serve(Slice { base, length }).unwrap();
    let first = NonNull::new(pages.as_mut_ptr()).unwrap();
    // SAFETY: `at + len` lies inside the four pages for each piece the test builds.
    let piece = |at: usize, len: usize| DmaRange::new(unsafe { first.add(at) }, at, len as u32);
    let device = |unit: usize, units: usize| {
        DeviceRange::new((unit * PAGE) as u64, (units * PAGE) as u32).unwrap()
    };
    let listed = [piece(0, PAGE), piece(2 * PAGE, PAGE)];
    // SAFETY: `memory` keeps the pages mapped, and the test leaves them unchanged through completion.
    let taken = unsafe { disk.submit_write_list(CommandToken::from_raw(1), device(3, 2), &listed) };
    assert_eq!(taken.map_err(|refusal| refusal.reason), Ok(()));
    // SAFETY: `memory` keeps the pages mapped, and `submit_write_list` refuses this range before a native call.
    let past = unsafe { disk.submit_write_list(CommandToken::from_raw(2), device(7, 2), &listed) };
    assert_eq!(
        past.map_err(|refusal| refusal.reason),
        Err(RefusalReason::InvalidRange),
        "a list that ends one unit past the range's end"
    );
    let sectors = (PAGE / 512) as u64;
    SCRIPT.with_borrow(|script| {
        let commands: Vec<_> = (script.submits.iter())
            .map(|submitted| (submitted.write, submitted.lba, submitted.count))
            .collect();
        assert_eq!(
            commands,
            [(true, (16 + 3) * sectors, 2 * sectors as u32)],
            "the list's native command names the range's base plus the list's start, and the refused list \
             reaches no native call. The wrong form sends the list at its start alone, inside the range \
             below"
        );
    });
    assert_eq!(pick(&mut disk, 4), [1]);
}

#[test]
fn a_write_list_that_crosses_the_namespace_s_optimal_boundary_is_refused_ahead_of_the_native_call()
{
    let mut memory = vec![0u8; 6 * PAGE];
    let skew = memory.as_ptr().align_offset(PAGE);
    let pages = &mut memory[skew..skew + 4 * PAGE];
    let limits = limits_of(8, 10, 1);
    let mut disk = driver("scripted:pairs-list-boundary", limits, 1, pages);
    let facts = crate::storage::volume_fixture::facts_for(limits.capacity, limits.transfer);
    let transfer = TransferLimits {
        boundary: 256,
        ..facts.identify.transfer()
    };
    let identify = IdentifySnapshot::new(facts.identify.raw().clone(), transfer);
    disk.set_facts(AttachFacts { identify, ..facts });
    let first = NonNull::new(pages.as_mut_ptr()).unwrap();
    // SAFETY: `at + len` lies inside the four pages for each piece the test builds.
    let piece = |at: usize, len: usize| DmaRange::new(unsafe { first.add(at) }, at, len as u32);
    let device = |unit: usize, units: usize| {
        DeviceRange::new((unit * PAGE) as u64, (units * PAGE) as u32).unwrap()
    };
    let listed = [piece(0, PAGE), piece(2 * PAGE, PAGE)];
    // SAFETY: `memory` keeps the pages mapped, and `submit_write_list` refuses this range before a native call.
    let across =
        unsafe { disk.submit_write_list(CommandToken::from_raw(1), device(31, 2), &listed) };
    assert_eq!(
        across.map_err(|refusal| refusal.reason),
        Err(RefusalReason::Unsupported),
        "a list of units 31 and 32 lies on both sides of the boundary at unit 32"
    );
    // SAFETY: `memory` keeps the pages mapped, and the test leaves them unchanged through completion.
    let inside =
        unsafe { disk.submit_write_list(CommandToken::from_raw(2), device(30, 2), &listed) };
    assert_eq!(inside.map_err(|refusal| refusal.reason), Ok(()));
    let sectors = (PAGE / 512) as u64;
    SCRIPT.with_borrow(|script| {
        let commands: Vec<_> = (script.submits.iter())
            .map(|submitted| (submitted.write, submitted.lba, submitted.count))
            .collect();
        assert_eq!(
            commands,
            [(true, 30 * sectors, 2 * sectors as u32)],
            "the native layer saw the list that ends at the boundary and not the one that crosses it, \
             which the library would send as two child commands"
        );
    });
    assert_eq!(pick(&mut disk, 4), [2]);
}

#[test]
fn a_write_list_of_the_greatest_transfer_is_taken_and_one_a_page_longer_reaches_no_native_call() {
    let mut memory = vec![0u8; 6 * PAGE];
    let skew = memory.as_ptr().align_offset(PAGE);
    let pages = &mut memory[skew..skew + 4 * PAGE];
    let stated = NamespaceFacts {
        max_transfer: 2 * PAGE as u32,
        ..facts()
    };
    let limits = stated.limits(8).unwrap();
    let mut disk = driver("scripted:pairs-list-transfer", limits, 1, pages);
    let base = NonNull::new(pages.as_mut_ptr()).unwrap();
    // SAFETY: each page lies inside the four.
    let page = |at: usize| DmaRange::new(unsafe { base.add(at * PAGE) }, at * PAGE, PAGE as u32);
    let answers = [2, 3].map(|count| {
        let pieces: Vec<DmaRange> = (0..count).map(page).collect();
        let device = DeviceRange::new(0, (count * PAGE) as u32).unwrap();
        // SAFETY: The pages stay mapped and unchanged, and the scripted layer reads them inside the call.
        unsafe { disk.submit_write_list(CommandToken::from_raw(count as u64), device, &pieces) }
            .map_err(|refusal| refusal.reason)
    });
    assert_eq!(answers, [Ok(()), Err(RefusalReason::InvalidRange)]);
    assert_eq!(SCRIPT.with_borrow(|script| script.submits.len()), 1);
    assert_eq!(pick(&mut disk, 4), [2]);
}

#[test]
fn a_write_list_is_refused_where_the_controller_s_page_is_larger_or_its_sgl_takes_no_more_segments_than_the_list_holds()
 {
    for ((sgl, sges, page), taken) in [
        ((false, 0_u16, 8192), [false, false]),
        ((false, 0, 4096), [true, true]),
        ((true, 2, 4096), [true, false]),
        ((true, 3, 8192), [true, true]),
    ] {
        let mut memory = vec![0u8; 6 * PAGE];
        let skew = memory.as_ptr().align_offset(PAGE);
        let pages = &mut memory[skew..skew + 4 * PAGE];
        SCRIPT.take();
        SCRIPT.with_borrow_mut(|script| {
            script.pointers = Some(Pointers { sgl, sges, page });
        });
        let address = format!("scripted:pairs-list-{sgl}-{sges}-{page}");
        let mut disk = SpdkDisk::<Scripted>::scripted_pairs(&address, limits_of(8, 10, 1), 1);
        let len = u32::try_from(pages.len()).unwrap();
        disk.mark_verified(DmaRange::new(NonNull::from(&mut *pages).cast(), 0, len));
        let first = NonNull::new(pages.as_mut_ptr()).unwrap();
        // SAFETY: `at + len` lies inside the four pages for each piece the test builds.
        let piece = |at: usize, len: usize| DmaRange::new(unsafe { first.add(at) }, at, len as u32);
        let device = |unit: usize, units: usize| {
            DeviceRange::new((unit * PAGE) as u64, (units * PAGE) as u32).unwrap()
        };
        let lists = [
            vec![piece(0, PAGE)],
            vec![piece(0, PAGE), piece(2 * PAGE, PAGE)],
        ];
        for (at, (list, taken)) in lists.iter().zip(taken).enumerate() {
            let token = CommandToken::from_raw(at as u64 + 1);
            // SAFETY: `memory` keeps the pages mapped, and the test leaves them unchanged through completion.
            let answer = unsafe { disk.submit_write_list(token, device(4 * at, list.len()), list) };
            let expected = match taken {
                true => Ok(()),
                false => Err(RefusalReason::Unsupported),
            };
            assert_eq!(
                answer.map_err(|refusal| refusal.reason),
                expected,
                "a controller of {sges} segments and pages of {page} bytes, lists {sgl}, and a list of {}",
                list.len()
            );
        }
        let sent = taken.iter().filter(|taken| **taken).count();
        assert_eq!(
            SCRIPT.with_borrow(|script| script.submits.len()),
            sent,
            "lists {sgl}, {sges} segments, pages of {page} bytes: a refused list reaches no native call"
        );
        assert_eq!(
            pick(&mut disk, 4).len(),
            sent,
            "lists {sgl}, {sges} segments"
        );
    }
}

#[test]
fn a_named_fill_s_commands_take_one_pair_and_a_full_pair_refuses_them() {
    let mut pages = vec![0u8; 16 * PAGE];
    let mut disk = driver("scripted:pairs-named", limits_of(8, 100, 2), 2, &mut pages);
    let (first, second) = (Some((3, 7)), Some((4, 1)));
    disk.write_lane(first);
    assert_eq!(submit(&mut disk, Kind::Write, 0, &mut pages), Ok(()));
    disk.write_lane(second);
    assert_eq!(submit(&mut disk, Kind::Write, 1, &mut pages), Ok(()));
    assert_eq!(submit(&mut disk, Kind::Write, 2, &mut pages), Ok(()));
    disk.write_lane(first);
    assert_eq!(submit(&mut disk, Kind::Write, 3, &mut pages), Ok(()));
    assert_eq!(submit(&mut disk, Kind::Write, 4, &mut pages), Ok(()));
    assert_eq!(
        placed(),
        [0, 1, 1, 0, 0],
        "each fill's first command takes the pair with the fewest out, and its later ones that pair"
    );
    for token in 5..8 {
        assert_eq!(submit(&mut disk, Kind::Write, token, &mut pages), Ok(()));
    }
    assert_eq!(
        (
            submit(&mut disk, Kind::Write, 8, &mut pages),
            placed()[5..].to_vec(),
        ),
        (Err(RefusalReason::QueueFull), vec![0, 0, 0]),
        "the first fill's pair holds its 6 commands: a seventh is refused while the other pair holds 2"
    );
    disk.write_lane(Some((3, 8)));
    assert_eq!(submit(&mut disk, Kind::Write, 8, &mut pages), Ok(()));
    disk.write_lane(None);
    assert_eq!(submit(&mut disk, Kind::Write, 9, &mut pages), Ok(()));
    assert_eq!(submit(&mut disk, Kind::Write, 10, &mut pages), Ok(()));
    assert_eq!(
        placed()[8..],
        [1, 1, 1],
        "a later fill in the first one's slot picks anew, and a write of no fill takes its place as before"
    );
}

#[test]
fn an_attach_whose_deadline_is_due_behind_its_first_pair_s_allocation_parks_ahead_of_the_second() {
    use std::cell::RefCell;
    use std::io::Write;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;

    use super::attach_tests::configure_within;
    use super::connect::SCRIPTED_PARK;
    use super::disk_tests::pause;

    struct Notice(Rc<RefCell<Vec<u8>>>);
    impl Write for Notice {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.borrow_mut().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let bdf = "scripted:pairs-deadline";
    let supervisor = Arc::new(registration_tests::Recorder::new());
    let (watchdog, clock) = crate::native::watchdog_tests::scripted(supervisor);
    assert!(!watchdog.due(), "premise: the deadline has time left");
    let (inside, paused) = pause();
    let (parking, parked) = std::sync::mpsc::channel();
    let attaching = std::thread::spawn(move || {
        SCRIPT.take();
        script(bdf, SERIAL, 9);
        Scripted::entering(Call::AllocQpair, paused);
        let notice = Rc::new(RefCell::new(Vec::new()));
        let written = notice.clone();
        SCRIPTED_PARK.set(Some((
            None,
            Box::new(move || Some(Box::new(Notice(written.clone())) as Box<dyn Write>)),
            Box::new(move |_| {
                let lines = String::from_utf8(notice.borrow().clone()).unwrap();
                parking.send((lines, calls())).unwrap();
                panic!("the case ends the park");
            }),
        )));
        let (env, arena) = (Environment::detached(), registration_tests::new_arena());
        let mut registration = registration_tests::ready(&env, &arena);
        let config = SpdkConfig {
            queue_pairs: 2,
            ..CONFIG
        };
        let limits = ReservationLimits::new(2, 2, 10, 10).unwrap();
        configure_within(bdf, &mut registration, config, limits, &watchdog).map(drop)
    });
    inside.entered();
    assert!(
        clock.pass(),
        "premise: the deadline passes while the first allocation runs"
    );
    inside.resume();
    let (lines, log) = parked
        .recv_timeout(Duration::from_secs(30))
        .expect("the attach parks");
    assert!(
        lines.starts_with("kestrike: the attach outlived its deadline ahead of its queue pair; "),
        "the park names the gate ahead of the second pair: {lines}"
    );
    let allocations = log.iter().filter(|call| **call == Call::AllocQpair);
    assert_eq!(allocations.count(), 1, "one native allocation: {log:?}");
    assert!(!log.contains(&Call::RegisterTimeout), "{log:?}");
    assert!(
        attaching.join().is_err(),
        "the park's wait stand-in unwound the attach's thread"
    );
}

/// `submits_within` returns the start offset in `extent` and the length of each command of `operation` that the
/// simulated driver accepted inside `extent` since its capture was cleared, in submission order.
fn submits_within(
    control: &crate::storage::device::sim::SimControl,
    operation: crate::storage::Operation,
    extent: &std::ops::Range<u64>,
) -> Vec<(u64, u32)> {
    use crate::storage::device::sim::Captured;
    let capture = control.capture();
    assert!(!capture.overflow, "the capture holds every submit");
    let within = |event: &Captured| match *event {
        Captured::Submitted {
            operation: of,
            device,
            ..
        } if of == operation && extent.contains(&device.start()) => {
            Some((device.start() - extent.start, device.byte_len()))
        }
        _ => None,
    };
    capture.events.iter().filter_map(within).collect()
}

/// `filled_and_read` fills an object of `body` bytes under the key `name` through `device`'s volume, publishes
/// it and reads it back whole, with one grant in the turn of the read's first command. It returns what
/// [`submits_within`] gives for the object's extent: the fill's writes, then the read's commands.
fn filled_and_read<'s>(
    storage: &'s crate::storage::Storage<crate::storage::test_platform::TestPlatform>,
    device: &mut crate::storage::volume_fixture::Device<'s, '_>,
    (name, body): (u8, usize),
) -> [Vec<(u64, u32)>; 2] {
    use crate::storage::publish_tests::{TRIES, budget, key};
    use crate::storage::volume_fixture::{device_byte, drive};
    use crate::storage::{Grant, IO_UNIT, Operation, ReadStatus};
    let payload = crate::storage::writable_tests::bytes(body, u64::from(name));
    let mut fill = crate::storage::writable_tests::reserve(storage, &key(name), 0, body)
        .expect("premise: the storage admits the object");
    let locator = storage.live_pool().unwrap().records()[fill.id().slot_index()].locator();
    let start = device_byte(storage, locator) as u64;
    let extent = start..start + u64::from(locator.len_units()) * IO_UNIT as u64;
    device.control.clear_capture();
    device.fill(&mut fill, &payload);
    let written = submits_within(&device.control, Operation::Write, &extent);
    let lease = fill
        .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
        .expect("premise: the filled object publishes");
    device.control.clear_capture();
    let op = (device.volume)
        .read(lease.duplicate(), u64::MAX)
        .expect("premise: the volume admits the read");
    assert!(
        matches!(device.volume.grant_read(op), Ok(Grant::Added)),
        "{body} bytes: premise: the grant in the read's first turn is taken"
    );
    let asked = submits_within(&device.control, Operation::Read, &extent);
    let delivered = drive(&mut device.volume, &device.control, op);
    assert_eq!(
        (delivered.status, delivered.bytes == payload),
        (ReadStatus::Complete, true),
        "{body} bytes: the read returns the object the fill took"
    );
    assert_eq!(
        submits_within(&device.control, Operation::Read, &extent),
        asked,
        "{body} bytes: the read asks every command of the object in its first turn"
    );
    [written, asked]
}

/// `sent_on_nvme` submits `written` and then `asked`, each a list of (start offset, length) pairs, to a driver
/// of kind `nvme` over two scripted queue pairs, with one pick per list. It returns the start offset
/// of each write and of each read in native call order, and the queue pair of each read.
fn sent_on_nvme(
    address: &str,
    written: &[(u64, u32)],
    asked: &[(u64, u32)],
) -> (Vec<u64>, Vec<u64>, Vec<usize>) {
    let lengths = written.iter().chain(asked).map(|&(_, len)| len as usize);
    let mut pages = vec![0u8; lengths.sum()];
    let disk = driver(address, limits_of(8, 10, 2), 2, &mut pages);
    let mut disk = of_kind(disk, DeviceKind::Nvme);
    let turns = [(Kind::Write, written), (Kind::Read, asked)];
    let (mut token, mut at) = (0, 0);
    for (kind, turn) in turns {
        for &(start, len) in turn {
            let memory = &mut pages[at..at + len as usize];
            let memory = DmaRange::new(NonNull::from(memory).cast(), at, len);
            let device = DeviceRange::new(start, len).unwrap();
            // SAFETY: the scripted native layer, whose medium is unset, touches no payload, and `pages` outlives
            // the driver's commands.
            let taken = unsafe {
                match kind {
                    Kind::Write => disk.submit_write(CommandToken::from_raw(token), device, memory),
                    _ => disk.submit_read(CommandToken::from_raw(token), device, memory),
                }
            };
            assert_eq!(
                taken.map_err(|refusal| refusal.reason),
                Ok(()),
                "premise: the driver accepts the {kind:?} at byte {start}"
            );
            (token, at) = (token + 1, at + len as usize);
        }
        assert_eq!(
            pick(&mut disk, 8).len(),
            turn.len(),
            "premise: the pick behind the turn's submits ends each of them"
        );
    }
    SCRIPT.with_borrow(|script| {
        let sent = |write: bool| {
            (script.submits.iter())
                .filter(move |submitted| submitted.rc == 0 && submitted.write == write)
        };
        (
            sent(true).map(|submitted| submitted.lba * 512).collect(),
            sent(false).map(|submitted| submitted.lba * 512).collect(),
            sent(false)
                .map(|submitted| submitted.qpair - SCRIPTED_QPAIR)
                .collect(),
        )
    })
}

#[test]
fn on_nvme_the_drive_is_asked_for_a_two_piece_object_in_the_order_its_fill_wrote_the_pieces() {
    use crate::storage::owner_fixture::storage_of_extents;
    use crate::storage::test_platform::TestPlatform;
    use crate::storage::volume_fixture::{Device, OfKind, maintenance_len, pools_on};
    use crate::storage::{AttachFacts, AttachShape};
    let shape = AttachShape::expected(DeviceKind::Nvme, crate::storage::owner_fixture::CHUNK_LEN);
    assert_eq!(
        (shape.buffer_bytes, shape.read_ahead),
        (131_072, 1),
        "premise: a command of the kind nvme moves 131,072 bytes and a read holds one command ahead"
    );
    let storage = storage_of_extents(shape);
    let buffer = shape.buffer_bytes;
    let arena = pools_on(
        TestPlatform::heap(4096),
        (16, buffer),
        (16, buffer),
        maintenance_len(),
    );
    let nvme: fn(&mut AttachFacts) = |facts| facts.kind = DeviceKind::Nvme;
    let kind = OfKind::hold(nvme);
    let mut device = Device::shaped(&storage, &arena, shape);
    drop(kind);
    for (name, body) in [(1, 253_888usize), (2, 200_000)] {
        let [written, asked] = filled_and_read(&storage, &mut device, (name, body));
        assert!(
            written.len() > 1 && asked.len() > 1,
            "{body} bytes: premise: the object is longer than one command: {written:?} {asked:?}"
        );
        let address = format!("scripted:pairs-piece-order-{body}");
        let (writes, reads, pairs) = sent_on_nvme(&address, &written, &asked);
        assert_eq!(
            reads, writes,
            "{body} bytes: the drive is asked for the object's pieces at the places and in the order in which the fill wrote them"
        );
        assert!(
            pairs.iter().all(|pair| *pair == pairs[0]),
            "{body} bytes: every piece is asked on one queue pair: {pairs:?}"
        );
    }
}

#[test]
fn a_tenure_on_the_simulated_hdd_in_parts_of_65_536_bytes_reads_each_body_back_whatever_order_the_parts_end_in()
 {
    use crate::storage::Operation;
    use crate::storage::owner_fixture::storage_of_extents;
    use crate::storage::publish_tests::{TRIES, budget, key};
    use crate::storage::test_platform::TestPlatform;
    use crate::storage::volume_fixture::{Device, OfKind, maintenance_len, pools_on};
    use crate::storage::{AttachFacts, AttachShape, ReadEvent, ReadStatus};
    let shape = AttachShape::expected(DeviceKind::Hdd, crate::storage::owner_fixture::CHUNK_LEN);
    let buffer = shape.buffer_bytes;
    assert_eq!(buffer, 262_144, "premise: a command of the kind hdd");
    let part = AttachShape::part_bytes(DeviceKind::Hdd).unwrap();
    assert_eq!(part, 65_536);
    let mut parts = 0;
    for bodies in [[241_011usize, 200_000], [69_000, 61_000], [131_072, 4_000]] {
        let storage = storage_of_extents(shape);
        let arena = pools_on(
            TestPlatform::heap(4096),
            (16, buffer),
            (16, buffer),
            maintenance_len(),
        );
        let hdd: fn(&mut AttachFacts) = |facts| facts.kind = DeviceKind::Hdd;
        let kind = OfKind::hold(hdd);
        let mut device = Device::shaped(&storage, &arena, shape);
        drop(kind);
        device.control.set_part(part);
        device.control.clear_capture();
        for (name, body) in [(1u8, bodies[0]), (2, bodies[1])] {
            let payload = crate::storage::writable_tests::bytes(body, u64::from(name));
            let mut fill = crate::storage::writable_tests::reserve(&storage, &key(name), 0, body)
                .expect("premise: the storage admits the object");
            device.fill(&mut fill, &payload);
            let lease = fill
                .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
                .expect("premise: the filled object publishes");
            for again in 0..3 {
                let op = (device.volume)
                    .read(lease.duplicate(), u64::MAX)
                    .expect("premise: the volume admits the read");
                let (mut read, mut ended, mut out) = (Vec::new(), None, Vec::with_capacity(8));
                for _ in 0..4096 {
                    device.control.tick(1);
                    let _ = device.volume.poll_storage(0, &mut out);
                    for event in out.drain(..) {
                        match event {
                            ReadEvent::Chunk { chunk, .. } => {
                                let _ = device.volume.grant_read(op);
                                read.extend_from_slice(chunk.bytes());
                            }
                            ReadEvent::Done { status, .. } => ended = Some(status),
                        }
                    }
                    if ended.is_some() {
                        break;
                    }
                }
                let whole = ended == Some(ReadStatus::Complete) && read == payload;
                assert!(whole, "read {again}: {body} bytes read back: {ended:?}");
            }
        }
        let reads = submits_within(&device.control, Operation::Read, &(0..u64::MAX));
        assert!(
            reads.iter().all(|&(_, len)| len <= part),
            "premise: no read above one part reaches the device: {reads:?}"
        );
        parts += reads.iter().filter(|&&(_, len)| len > part / 2).count();
    }
    assert!(parts >= 24, "premise: the reads left in parts: {parts}");
}

#[test]
fn a_hit_in_eight_parts_ends_as_one_in_four_at_every_fault_of_a_part_and_hands_out_no_byte_of_that_part()
 {
    use crate::storage::device::sim::{Fault, Omission};
    use crate::storage::owner_fixture::storage_of_extents;
    use crate::storage::publish_tests::{TRIES, budget, key};
    use crate::storage::test_platform::TestPlatform;
    use crate::storage::volume_fixture::{Device, OfKind, maintenance_len, pools_on};
    use crate::storage::{AttachFacts, AttachShape, DeviceStatus, ReadEvent, ReadStatus};
    use crate::storage::{RefusalReason, SubmitRefusal};
    const BODY: usize = 241_011;
    const HEADER: usize = 232;
    let shape = AttachShape::expected(DeviceKind::Hdd, crate::storage::owner_fixture::CHUNK_LEN);
    let buffer = shape.buffer_bytes;
    let part = AttachShape::part_bytes(DeviceKind::Hdd).unwrap();
    let fine = AttachShape::read_part_bytes(DeviceKind::Hdd).unwrap();
    assert_eq!((part, fine), (65_536, 32_768));
    let hit = |word: u32, place: usize, fault: Option<Fault>| {
        let storage = storage_of_extents(shape);
        let arena = pools_on(
            TestPlatform::heap(4096),
            (16, buffer),
            (16, buffer),
            maintenance_len(),
        );
        let hdd: fn(&mut AttachFacts) = |facts| facts.kind = DeviceKind::Hdd;
        let kind = OfKind::hold(hdd);
        let mut device = Device::shaped(&storage, &arena, shape);
        drop(kind);
        device.control.set_part(part);
        device.control.set_fine((word, part));
        let payload = crate::storage::writable_tests::bytes(BODY, 1);
        let mut fill = crate::storage::writable_tests::reserve(&storage, &key(1), 0, BODY)
            .expect("premise: the storage admits the object");
        device.fill(&mut fill, &payload);
        let lease = fill
            .publish(&mut device.volume, u64::MAX, TRIES, &mut budget())
            .expect("premise: the filled object publishes");
        let mut ends = Vec::new();
        for faulty in [true, false] {
            if faulty && fault.is_none() {
                let full = SubmitRefusal {
                    reason: RefusalReason::QueueFull,
                    code: None,
                };
                device.control.refuse_part(place as u32 - 1, full);
            }
            let op = (device.volume)
                .read(lease.duplicate(), u64::MAX)
                .expect("premise: the volume admits the read");
            let (mut read, mut ended, mut out) = (Vec::new(), None, Vec::with_capacity(8));
            let mut waits = fault.filter(|_| faulty);
            for _ in 0..256 {
                let _ = device.volume.poll_storage(0, &mut out);
                if let Some(parts) = device.control.long_parts().first()
                    && let Some(fault) = waits.take()
                {
                    assert_eq!(parts.len(), if word == fine { 8 } else { 4 });
                    device.control.fault(parts[place - 1], fault);
                }
                device.control.tick(1);
                for event in out.drain(..) {
                    match event {
                        ReadEvent::Chunk { chunk, .. } => {
                            let _ = device.volume.grant_read(op);
                            read.extend_from_slice(chunk.bytes());
                        }
                        ReadEvent::Done { status, .. } => ended = Some(status),
                    }
                }
            }
            assert!(waits.is_none(), "premise: the read left in parts");
            assert!(payload.starts_with(&read), "{word}: {fault:?} at {place}");
            ends.push((ended, read.len()));
        }
        assert_eq!(ends[1], (Some(ReadStatus::Complete), BODY), "read again");
        ends[0]
    };
    let places = [(1, 0), (4, 98_304), (8, 212_992)];
    let rows = (places
        .map(|(place, start)| (fine, place, start))
        .into_iter())
    .chain([(part, 1, 0), (part, 4, 184_320)]);
    for (word, place, start) in rows {
        let row = format!("{word} bytes a part, part {place}");
        let failed = Fault::Status(DeviceStatus::Kernel(-5));
        let ended = hit(word, place, Some(failed));
        assert_eq!(ended, (Some(ReadStatus::DeviceError), 0), "{row}");
        let ended = hit(word, place, Some(Fault::Short { units: 1 }));
        assert_eq!(ended, (Some(ReadStatus::Short), 0), "{row}");
        let silent = Fault::Omit(Omission::Episode);
        assert_eq!(hit(word, place, Some(silent)), (None, 0), "{row}");
        let (ended, read) = hit(word, place, None);
        let refused = match place {
            1 => (Some(ReadStatus::Complete), BODY),
            _ => (Some(ReadStatus::DeviceError), 0),
        };
        assert_eq!((ended, read), refused, "{row}: refused by the device");
        let (ended, read) = hit(word, place, Some(Fault::CorruptSuccess));
        let mismatch = match place {
            1 => matches!(ended, Some(ReadStatus::HeaderMismatch(_))),
            _ => matches!(ended, Some(ReadStatus::ChunkMismatch { .. })),
        };
        assert!(mismatch, "{row}: {ended:?}");
        let ahead = usize::saturating_sub(start - start % 8_192, HEADER);
        assert_eq!(read, ahead, "{row}: the bytes ahead of the bad part");
    }
}
