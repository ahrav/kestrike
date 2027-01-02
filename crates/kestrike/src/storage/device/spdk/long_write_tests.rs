use std::collections::VecDeque;
use std::ptr::NonNull;

use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, FOLLOWING, RefusalReason,
    SubmitRefusal,
};
use super::super::geometry::DeviceRange;
use super::super::identify::QueueGrant;
use super::super::shape::{AttachShape, DriverGrant, HostGrant};
use super::super::status::{Classification, ControllerEvent, DeviceStatus};
use super::disk::SpdkDisk;
use super::disk_tests::{Call, SCRIPT, Scripted, count, facts};
use super::limits::{Limits, NamespaceFacts};
use crate::bind::DeviceKind;

const TRANSFER: u32 = 262_144;
const PART: u32 = 65_536;
const SECTORS: u32 = 128;
const BODY: u32 = 241_664;
const WRITE_FAULT: u16 = (2 << 9) | (0x80 << 1);
const READ_ERROR: u16 = (2 << 9) | (0x81 << 1);
const CONFLICT: u16 = 0x83 << 1;
const PREEMPTED: u16 = 0x1b << 1;
const TOKEN: CommandToken = CommandToken::from_raw(7);
const ENTRIES: u32 = 256;

fn backing() -> Vec<u8> {
    vec![0; 5 * TRANSFER as usize]
}

fn memory(bytes: &mut [u8], len: u32) -> DmaRange {
    DmaRange::new(NonNull::from(bytes).cast::<u8>(), 0, len)
}

fn limits(depth: u32, entries: u32) -> Limits {
    granting(TRANSFER, depth, entries)
}

fn granting(transfer: u32, depth: u32, entries: u32) -> Limits {
    let facts = NamespaceFacts {
        max_transfer: transfer,
        max_queue_size: entries,
        ..facts()
    };
    facts.limits(depth).unwrap()
}

fn hdd_over(name: &str, limits: Limits, bytes: &mut [u8]) -> SpdkDisk<'static, Scripted> {
    SCRIPT.take();
    let address = format!("scripted:long-{name}");
    let mut disk = SpdkDisk::<Scripted>::scripted_hdd(&address, limits, 1, 0);
    disk.mark_verified(memory(bytes, 4096));
    disk
}

fn hdd(name: &str, depth: u32, bytes: &mut [u8]) -> SpdkDisk<'static, Scripted> {
    hdd_over(name, limits(depth, ENTRIES), bytes)
}

fn pick(disk: &mut SpdkDisk<'_, Scripted>, ends: usize) -> Vec<Completion> {
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(ends));
    let mut out = Vec::with_capacity(64);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 64));
    out
}

/// One reaping pick, with `ends` as the cap on the commands the next completion poll finds finished: the count
/// of the entries its polls took, and the completions it delivered.
fn reap(disk: &mut SpdkDisk<'_, Scripted>, ends: usize) -> (usize, Vec<Completion>) {
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(ends));
    let mut out = Vec::with_capacity(64);
    let taken = disk.pick_arrived(&mut CompletionSink::new(&mut out, 64));
    (taken, out)
}

fn sent(from: usize) -> Vec<(bool, u64, u32, usize, i32)> {
    SCRIPT.with_borrow(|script| {
        (script.submits[from..].iter())
            .map(|sent| {
                let first = script.submits[0].qpair;
                assert_eq!(sent.qpair, first, "one qpair takes every part");
                (sent.write, sent.lba, sent.count, sent.payload, sent.rc)
            })
            .collect()
    })
}

fn range(start: u64, len: u32, bytes: &mut [u8]) -> (DeviceRange, DmaRange) {
    (DeviceRange::new(start, len).unwrap(), memory(bytes, len))
}

fn write(
    disk: &mut SpdkDisk<'_, Scripted>,
    (device, memory): (DeviceRange, DmaRange),
) -> Result<(), SubmitRefusal> {
    // SAFETY: `memory` lies in the test's allocation, which outlives the driver, and the scripted native layer
    // keeps its address without touching its bytes.
    unsafe { disk.submit_write(TOKEN, device, memory) }
}

fn read(
    disk: &mut SpdkDisk<'_, Scripted>,
    (device, memory): (DeviceRange, DmaRange),
) -> Result<(), SubmitRefusal> {
    // SAFETY: `memory` lies in the test's allocation, which outlives the driver, and the scripted native layer
    // keeps its address without touching its bytes.
    unsafe { disk.submit_read(TOKEN, device, memory) }
}

fn reason(answer: Result<(), SubmitRefusal>) -> Result<(), RefusalReason> {
    answer.map_err(|refusal| refusal.reason)
}

fn ended(status: DeviceStatus) -> [Completion; 1] {
    [Completion {
        token: TOKEN,
        status,
    }]
}

/// An `st1` volume counts a write under 32 KiB as an operation of its own, beside the run that it adjoins.
#[test]
fn an_hdd_write_has_one_part_under_32_kib_at_the_most_and_none_beside_another_and_a_read_of_any_length_none_under_28_kib()
 {
    let mut bytes = backing();
    let mut disk = hdd("shares", 48, &mut bytes);
    for len in (512..=TRANSFER).step_by(512) {
        for others in [None, Some(0), Some(1)] {
            if others.is_some() && len % 4096 != 0 {
                continue;
            }
            let beside = others.unwrap_or(0);
            if beside == 1 {
                put(&mut disk, 1, 4096, &mut bytes);
            }
            let (before, command) = (sent(0).len(), range(0, len, &mut bytes));
            let taken = match others {
                Some(_) => write(&mut disk, command),
                None => read(&mut disk, command),
            };
            assert_eq!(taken, Ok(()), "{len}");
            let parts = sent(before);
            let mut next = 0;
            for &(_, lba, sectors, ..) in &parts {
                assert_eq!(lba, next, "{len}: {parts:?}");
                next += u64::from(sectors);
            }
            assert_eq!(next, u64::from(len / 512), "{len}: the parts hold it");
            let lengths = parts.iter().map(|part| part.2);
            let (least, most) = (lengths.clone().min().unwrap(), lengths.max().unwrap());
            if others.is_some() {
                let most = if beside == 1 || len <= PART {
                    PART
                } else {
                    32_768
                };
                assert_eq!(parts.len() as u32, len.div_ceil(most), "{len}: {parts:?}");
                let mut ahead = parts[..parts.len() - 1].iter();
                assert!(ahead.all(|part| part.2 >= 64), "{len}: {parts:?}");
            } else {
                let ahead = parts[..parts.len() - 1].iter();
                assert!(ahead.clone().all(|part| part.2 % 8 == 0), "{len}: pages");
                assert!(most - least < 16, "{len}: {parts:?}");
            }
            let floor = match others {
                None => 56,
                Some(0) => 8,
                Some(_) => 64,
            };
            assert!(parts.len() == 1 || least >= floor, "{len}: {parts:?}");
            let ends = pick(&mut disk, beside + parts.len());
            assert_eq!(ends.len(), beside + 1, "{len}");
        }
    }
}

fn reverse_ends() {
    SCRIPT.with_borrow_mut(|script| script.queued.make_contiguous().reverse());
}

#[test]
fn every_split_read_opens_with_32_768_bytes_or_more_and_no_part_stands_ahead_of_a_longer_one() {
    let mut bytes = backing();
    let mut disk = hdd("run-head", 48, &mut bytes);
    let mut cut = |len: u32| -> Vec<u32> {
        let (before, command) = (sent(0).len(), range(0, len, &mut bytes));
        assert_eq!(read(&mut disk, command), Ok(()), "{len}");
        let parts: Vec<u32> = sent(before).iter().map(|part| part.2).collect();
        assert_eq!(pick(&mut disk, parts.len()).len(), 1, "{len}");
        parts
    };
    for len in (512..=TRANSFER).step_by(512) {
        let parts = cut(len);
        assert!(parts.len() == 1 || parts[0] >= 64, "{len}: {parts:?}");
        let pages = parts.iter().map(|sectors| sectors / 8);
        assert!(pages.rev().is_sorted(), "{len}: {parts:?}");
    }
    let rows: [(u32, &[u32]); 7] = [
        (57_344, &[112]),
        (61_440, &[64, 56]),
        (86_016, &[88, 80]),
        (114_688, &[80, 72, 72]),
        (143_360, &[72, 72, 72, 64]),
        (172_032, &[72, 72, 64, 64, 64]),
        (200_704, &[72, 64, 64, 64, 64, 64]),
    ];
    for (len, parts) in rows {
        for tail in 0..8 {
            let mut owed = parts.to_vec();
            *owed.last_mut().unwrap() += tail;
            assert_eq!(cut(len + tail * 512), owed, "{len} and {tail} blocks");
        }
    }
}

#[test]
fn a_read_of_241_664_bytes_goes_out_as_eight_reads_and_ends_once_behind_the_last_whatever_the_order_of_ends()
 {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd("read", 48, &mut bytes);
    let command = range(8 * u64::from(TRANSFER), BODY, &mut bytes);
    assert_eq!(read(&mut disk, command), Ok(()));
    let lengths = [64, 64, 64, 56, 56, 56, 56, 56];
    let mut at = 0;
    let expected = lengths.map(|sectors| {
        let part = (false, 4096 + at, sectors, base + at as usize * 512, 0);
        at += u64::from(sectors);
        part
    });
    assert_eq!(sent(0), expected, "one native read a part, on one qpair");
    reverse_ends();
    for ended in 1..8 {
        assert_eq!(pick(&mut disk, 1), [], "{ended} of eight parts ended");
    }
    let done = pick(&mut disk, 1);
    assert_eq!(done.len(), 1, "one completion behind the part sent first");
    assert_eq!(done[0].token, TOKEN);
    assert_eq!(done[0].status.classify(BODY), Classification::Success);
    assert_eq!(pick(&mut disk, 1), [], "the command ended once");
    assert_eq!(read(&mut disk, command), Ok(()), "the token is free again");
}

/// The first write ends through the ordinary pick and the second through the reaping pick, one part at a time.
/// An ordinary pick that finds no part finished rings the second write's four parts, and a write of one page
/// under another token then waits unrung on the same pair. Each of four reaping picks takes the one entry of
/// the oldest part and answers 1, the entries taken, where the completions delivered read 0, 0, 0 and 1: the
/// command ends once, behind its fourth part. Each part's end lowers the pair's count of rung entries by one,
/// four times for the one command, so the ring behind them polls the pair once and answers 1, the page's write.
#[test]
fn a_write_of_four_transfers_goes_out_as_four_parts_of_one_transfer_in_address_order_and_ends_once_behind_the_last()
 {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd("whole", 8, &mut bytes);
    assert_eq!(disk.long_write(), 4 * TRANSFER);
    let at = 4 * TRANSFER as usize;
    let (parts, behind) = bytes.split_at_mut(at);
    let command = range(8 * u64::from(TRANSFER), 4 * TRANSFER, parts);
    let held = DmaRange::new(NonNull::from(behind).cast::<u8>(), at, 4096);
    assert_eq!(write(&mut disk, command), Ok(()));
    let expected = [
        (true, 4096, 512, base, 0),
        (true, 4608, 512, base + 262_144, 0),
        (true, 5120, 512, base + 524_288, 0),
        (true, 5632, 512, base + 786_432, 0),
    ];
    assert_eq!(
        sent(0),
        expected,
        "one native write a transfer, on one qpair"
    );
    for ended in 1..4 {
        assert_eq!(pick(&mut disk, 1), [], "{ended} of four parts ended");
    }
    let done = pick(&mut disk, 1);
    assert_eq!(done.len(), 1, "one completion behind the fourth part");
    assert_eq!(done[0].token, TOKEN);
    let whole = done[0].status.classify(4 * TRANSFER);
    assert_eq!(whole, Classification::Success);
    assert_eq!(pick(&mut disk, 1), [], "the command ended once");
    assert_eq!(write(&mut disk, command), Ok(()), "the token is free again");

    let unread = SCRIPT.with_borrow_mut(|script| std::mem::take(&mut script.finished));
    assert_eq!(
        unread,
        [1],
        "premise: the pick that found no command out made no poll, so its scripted count stood unread"
    );
    assert_eq!(
        pick(&mut disk, 0),
        [],
        "an ordinary pick rings the four parts"
    );
    let other = CommandToken::from_raw(1);
    let page = DeviceRange::new(0, 4096).unwrap();
    // SAFETY: `held` and the four parts' range were formed ahead of the first submit from disjoint halves of
    // the test's allocation, so no reference to the parts' bytes was formed while the driver held them. The
    // allocation outlives the driver, and the scripted native layer keeps the address without touching its
    // bytes.
    let unrung = unsafe { disk.submit_write(other, page, held) };
    assert_eq!(unrung, Ok(()), "a write of one page waits for its doorbell");
    assert_eq!(
        sent(8).len(),
        1,
        "the page is one native write on the qpair"
    );
    for ended in 1..4 {
        assert_eq!(
            reap(&mut disk, 1),
            (1, vec![]),
            "{ended} of four parts ended: the reaping pick took the part's entry"
        );
    }
    let (taken, done) = reap(&mut disk, 1);
    assert_eq!(
        (taken, done.len()),
        (1, 1),
        "the fourth part's entry, and the command's one completion behind it"
    );
    assert_eq!(done[0].token, TOKEN);
    let whole = done[0].status.classify(4 * TRANSFER);
    assert_eq!(whole, Classification::Success);
    let polls = count(Call::Poll);
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(0));
    assert_eq!(
        (disk.ring(), count(Call::Poll) - polls),
        (1, 1),
        "the ring counts the page's write alone, since each part's end took one from the rung entries"
    );
    let last = pick(&mut disk, 1);
    assert_eq!(last.len(), 1, "the page's write ends behind its ring");
    assert_eq!(last[0].token, other);
}

#[test]
fn a_read_of_four_transfers_goes_out_as_four_parts_in_address_order_and_one_part_in_error_fails_it_behind_the_last()
 {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd("long-read", 8, &mut bytes);
    assert_eq!(disk.long_read(), 4 * TRANSFER);
    let command = range(8 * u64::from(TRANSFER), 4 * TRANSFER, &mut bytes);
    assert_eq!(read(&mut disk, command), Ok(()));
    let expected = [
        (false, 4096, 512, base, 0),
        (false, 4608, 512, base + 262_144, 0),
        (false, 5120, 512, base + 524_288, 0),
        (false, 5632, 512, base + 786_432, 0),
    ];
    assert_eq!(
        sent(0),
        expected,
        "one native read a transfer, on one qpair"
    );
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, READ_ERROR]));
    assert_eq!(pick(&mut disk, 3), [], "the failed part ended, one is out");
    let failed = ended(DeviceStatus::Nvme(READ_ERROR));
    assert_eq!(pick(&mut disk, 1), failed, "the failed part's own status");
    assert_eq!(read(&mut disk, command), Ok(()), "the same read again");
    let done = pick(&mut disk, 4);
    assert_eq!(done.len(), 1, "one completion behind the fourth part");
    let whole = done[0].status.classify(4 * TRANSFER);
    assert_eq!(whole, Classification::Success);
}

#[test]
fn a_part_that_posts_an_error_fails_its_command_once_behind_the_last_part_and_only_a_write_notes_a_failed_write()
 {
    let mut bytes = backing();
    let mut disk = hdd("posted-read", 8, &mut bytes);
    let command = range(0, BODY, &mut bytes);
    assert_eq!(read(&mut disk, command), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, READ_ERROR]));
    assert_eq!(pick(&mut disk, 2), [], "the failed part ended, six are out");
    assert_eq!(pick(&mut disk, 5), [], "one part is out");
    let failed = ended(DeviceStatus::Nvme(READ_ERROR));
    assert_eq!(pick(&mut disk, 1), failed, "the failed part's own status");
    assert!(!disk.staging().failed_write, "a read's part is no write");
    drop(disk);

    let mut disk = hdd("posted-write", 8, &mut bytes);
    assert_eq!(write(&mut disk, command), Ok(()));
    assert_eq!(sent(0).len(), 8, "no other write is open");
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, WRITE_FAULT]));
    assert_eq!(pick(&mut disk, 2), [], "the failed part ended, six are out");
    assert_eq!(pick(&mut disk, 5), [], "one part is out");
    let failed = ended(DeviceStatus::Nvme(WRITE_FAULT));
    assert_eq!(pick(&mut disk, 1), failed, "the failed part's own status");
    assert!(
        disk.staging().failed_write,
        "premise: a write's part is one"
    );
}

#[test]
fn a_part_s_status_that_deposes_the_owner_ends_the_command_whichever_error_or_unsent_part_stands_beside_it()
 {
    let plain = [READ_ERROR, WRITE_FAULT];
    for deposing in [CONFLICT, PREEMPTED] {
        assert!(DeviceStatus::Nvme(deposing).deposes(), "premise");
        for (at, statuses) in [
            (0, [deposing, plain[1]]),
            (1, [plain[1], deposing]),
            (2, [plain[0], plain[1]]),
        ] {
            let mut bytes = backing();
            let mut disk = hdd(&format!("deposed-{deposing}-{at}"), 8, &mut bytes);
            let command = range(0, BODY, &mut bytes);
            assert_eq!(write(&mut disk, command), Ok(()));
            SCRIPT.with_borrow_mut(|script| script.status.extend(statuses));
            assert_eq!(pick(&mut disk, 2), [], "both errors stand, six are out");
            let wanted = if at == 2 { plain[0] } else { deposing };
            assert_eq!(pick(&mut disk, 6), ended(DeviceStatus::Nvme(wanted)));
        }
        let mut bytes = backing();
        let mut disk = hdd(&format!("deposed-unsent-{deposing}"), 8, &mut bytes);
        let command = range(0, BODY, &mut bytes);
        SCRIPT.with_borrow_mut(|script| {
            script.submit_rc.extend([0, 0, -libc::ENOMEM]);
            script.status.push_back(deposing);
        });
        assert_eq!(write(&mut disk, command), Ok(()), "two parts are taken");
        let done: Vec<Completion> = (0..2).flat_map(|_| pick(&mut disk, 1)).collect();
        assert_eq!(
            done,
            ended(DeviceStatus::Nvme(deposing)),
            "a part stayed unsent"
        );
    }
}

/// A part that the device refuses behind one that posts an error leaves the error as the command's end, so the caller
/// keeps the place as it does behind any error that the device posted.
#[test]
fn an_error_that_a_part_posts_is_the_command_s_end_also_where_a_later_part_was_refused() {
    let mut bytes = backing();
    let mut disk = hdd("posted-unsent", 8, &mut bytes);
    let command = range(0, BODY, &mut bytes);
    SCRIPT.with_borrow_mut(|script| {
        script.submit_rc.extend([0, 0, -libc::ENOMEM]);
        script.status.push_back(WRITE_FAULT);
    });
    assert_eq!(write(&mut disk, command), Ok(()), "two parts are taken");
    let done: Vec<Completion> = (0..2).flat_map(|_| pick(&mut disk, 1)).collect();
    assert_eq!(done, ended(DeviceStatus::Nvme(WRITE_FAULT)));
    assert!(!disk.lost(), "the refusal leaves the driver running");
}

#[test]
fn a_read_whose_third_part_the_device_refuses_ends_unsent_behind_the_first_two_and_is_taken_whole_again()
 {
    let mut bytes = backing();
    let mut disk = hdd("unsent", 8, &mut bytes);
    let command = range(0, BODY, &mut bytes);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.extend([0, 0, -libc::ENOMEM]));
    assert_eq!(read(&mut disk, command), Ok(()), "two parts are taken");
    let results: Vec<i32> = sent(0).iter().map(|sent| sent.4).collect();
    assert_eq!(results, [0, 0, -libc::ENOMEM], "three native reads in all");
    assert!(
        !disk.lost(),
        "premise: the refusal leaves the driver running"
    );
    assert_eq!(pick(&mut disk, 1), [], "one taken part is out");
    let done = pick(&mut disk, 1);
    assert_eq!(done, ended(DeviceStatus::Unsent));
    assert_eq!(done[0].status.classify(BODY), Classification::Failed);
    assert_eq!(read(&mut disk, command), Ok(()), "the same read again");
    assert_eq!(sent(3).len(), 8, "every part is taken");
    let done = pick(&mut disk, 8);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].status.classify(BODY), Classification::Success);
}

#[test]
fn a_refused_first_part_refuses_the_command_and_one_past_the_table_s_parts_is_refused_with_no_native_write()
 {
    let mut bytes = backing();
    let mut disk = hdd("first", 8, &mut bytes);
    let command = range(0, 4 * TRANSFER, &mut bytes);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    let full = Err(RefusalReason::QueueFull);
    assert_eq!(reason(write(&mut disk, command)), full);
    assert_eq!(sent(0).len(), 1, "one native write, the refused first");
    assert_eq!(
        pick(&mut disk, 8),
        [],
        "a refused command has no completion"
    );
    drop(disk);

    let mut disk = hdd("full", 1, &mut bytes);
    let page = range(0, 4096, &mut bytes);
    // SAFETY: `memory` lies in the test's allocation, which outlives the driver, and the scripted native layer
    // keeps its address without touching its bytes.
    let single = (1..=5)
        .map(|raw| unsafe { disk.submit_write(CommandToken::from_raw(raw), page.0, page.1) });
    assert_eq!(single.collect::<Result<(), _>>(), Ok(()));
    let before = sent(0).len();
    let second = reason(write(&mut disk, command));
    assert_eq!(second, full, "three of the eight records are free");
    assert_eq!(sent(before), [], "a command with no room sends no part");
    assert_eq!(
        pick(&mut disk, 1).len(),
        1,
        "premise: one of the five ended"
    );
    assert_eq!(write(&mut disk, command), Ok(()));
}

#[test]
fn a_controller_that_fails_between_two_parts_never_ends_the_command_whole() {
    for (name, refused) in [("reset-refused", true), ("reset-flag", false)] {
        let mut bytes = backing();
        let mut disk = hdd(name, 8, &mut bytes);
        let command = range(0, BODY, &mut bytes);
        SCRIPT.with_borrow_mut(|script| match refused {
            true => script.submit_rc.extend([0, -libc::ENXIO]),
            false => script.failed.push_back(true),
        });
        let taken = write(&mut disk, command);
        assert_eq!(taken, Ok(()), "{name}: the first part is taken");
        let natives = if refused { 2 } else { 1 };
        assert_eq!(sent(0).len(), natives, "{name}: no part behind the failure");
        assert!(disk.lost(), "{name}");
        let event = disk.controller_event();
        assert_eq!(event, Some(ControllerEvent::Reset), "{name}");
        let delivered: Vec<Completion> = (0..3).flat_map(|_| pick(&mut disk, 8)).collect();
        assert_eq!(delivered, [], "{name}: a gone driver certifies no terminal");
        let gone = Err(RefusalReason::DeviceGone);
        assert_eq!(reason(write(&mut disk, command)), gone, "{name}");
    }
}

/// The limits are worked by hand: 40 MiB a second for each TiB, 500 MiB at the most, and three quarters of that.
#[test]
fn an_st1_volume_is_near_its_full_rate_at_three_quarters_of_40_mib_a_tib_and_of_500_mib_and_no_other_kind_is()
 {
    for (gib, limit) in [
        (125, 3_840_000),
        (5_120, 157_286_400),
        (12_800, 393_216_000),
        (16_384, 393_216_000),
    ] {
        let row = |kind| AttachShape::near_full_rate(kind, gib << 30);
        assert_eq!(row(DeviceKind::Hdd), Some(limit), "{gib} GiB");
        assert_eq!((row(DeviceKind::Nvme), row(DeviceKind::Ebs)), (None, None));
    }
}

#[test]
fn on_hdd_65_536_bytes_are_one_write_or_two_reads_and_69_632_two_or_three_and_on_ebs_and_nvme_241_664_bytes_are_one()
 {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd("sizes", 8, &mut bytes);
    let one = range(0, PART, &mut bytes);
    assert_eq!(read(&mut disk, one), Ok(()));
    assert_eq!(pick(&mut disk, 2).len(), 1);
    assert_eq!(write(&mut disk, one), Ok(()));
    assert_eq!(pick(&mut disk, 1).len(), 1);
    let whole = [
        (false, 0, 64, base, 0),
        (false, 64, 64, base + 32_768, 0),
        (true, 0, 128, base, 0),
    ];
    assert_eq!(sent(0), whole, "65,536 bytes are two reads or one write");
    let two = range(0, PART + 4096, &mut bytes);
    assert_eq!(read(&mut disk, two), Ok(()));
    assert_eq!(pick(&mut disk, 2).len(), 1);
    assert_eq!(write(&mut disk, two), Ok(()));
    let halves = [
        (false, 0, 72, base, 0),
        (false, 72, 64, base + 36_864, 0),
        (true, 0, 64, base, 0),
        (true, 64, 64, base + 32_768, 0),
        (true, 128, 8, base + 65_536, 0),
    ];
    assert_eq!(
        sent(3),
        halves,
        "69,632 bytes are two reads or three writes"
    );
    drop(disk);

    for kind in [DeviceKind::Ebs, DeviceKind::Nvme] {
        SCRIPT.take();
        let address = format!("scripted:long-one-{kind}");
        let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits(8, ENTRIES));
        let facts = disk.attach_facts().unwrap().clone();
        disk.set_facts_as(kind, facts);
        disk.mark_verified(memory(&mut bytes, 4096));
        let body = range(0, BODY, &mut bytes);
        assert_eq!(write(&mut disk, body), Ok(()), "{kind}");
        assert_eq!(pick(&mut disk, 1).len(), 1, "{kind}");
        assert_eq!(read(&mut disk, body), Ok(()), "{kind}");
        let ends = (0..2).flat_map(|_| pick(&mut disk, 1)).count();
        assert_eq!(ends, 1, "{kind}");
        let whole = [(true, 0, 472, base, 0), (false, 0, 472, base, 0)];
        assert_eq!(sent(0), whole, "{kind}: 241,664 bytes are one command");
    }
}

#[test]
fn an_hdd_whose_queue_is_short_of_the_table_s_parts_cuts_reads_and_fills_and_a_long_write_in_transfers()
 {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd_over("short", limits(48, 248), &mut bytes);
    let mut facts = disk.attach_facts().unwrap().clone();
    facts.identify.grant(QueueGrant {
        entries: 248,
        commands: 186,
        pairs: 1,
        part: PART,
    });
    assert_eq!(facts.part_grant(), Some(((PART, PART), 186)));
    let body = range(0, BODY, &mut bytes);
    assert_eq!(write(&mut disk, body), Ok(()));
    let whole = [(true, 0, 472, base, 0)];
    assert_eq!(sent(0), whole, "a write that no fill names is one command");
    assert_eq!(pick(&mut disk, 1).len(), 1);
    assert_eq!(read(&mut disk, body), Ok(()));
    disk.write_lane(Some((3, 1)));
    assert_eq!(pick(&mut disk, 4).len(), 1);
    assert_eq!(write(&mut disk, body), Ok(()));
    disk.write_lane(None);
    let sectors: Vec<u32> = sent(1).iter().map(|sent| sent.2).collect();
    let cut = [120, 120, 120, 112];
    assert_eq!(sectors, [cut, cut].concat(), "a read and a fill's write");
    assert_eq!(pick(&mut disk, 4).len(), 1);
    assert_eq!(disk.long_write(), 4 * TRANSFER);
    let long = range(0, 4 * TRANSFER, &mut bytes);
    assert_eq!(write(&mut disk, long), Ok(()));
    let sectors: Vec<u32> = sent(9).iter().map(|sent| sent.2).collect();
    assert_eq!(sectors, [512; 4], "four parts of one transfer");
}

/// A driver behind a queue of `entries`, and memory of its own for each of `most` tokens. Every place is named ahead of
/// the first command, since no reference to the bytes of a command that is out may be formed.
fn placed(
    name: &str,
    entries: u32,
    most: usize,
) -> (Vec<u8>, SpdkDisk<'static, Scripted>, Vec<DmaRange>) {
    const LONGEST: usize = 4 * TRANSFER as usize;
    let mut bytes = vec![0u8; most * LONGEST];
    let disk = hdd_over(name, limits(48, entries), &mut bytes);
    let places = (bytes.as_chunks_mut::<LONGEST>().0.iter_mut().enumerate())
        .map(|(nth, place)| {
            DmaRange::new(NonNull::from(place).cast(), nth * LONGEST, LONGEST as u32)
        })
        .collect();
    (bytes, disk, places)
}

/// `laid` returns each command's part sizes or refusal reason in submission order.
fn laid(name: &str, entries: u32, commands: &str) -> Vec<Result<Vec<u32>, RefusalReason>> {
    let (_bytes, mut disk, places) = placed(name, entries, commands.len());
    let first = lay(&mut disk, commands, &places);
    all_end(&mut disk, &first, 1);
    let second = lay(&mut disk, commands, &places);
    assert_eq!(second, first, "{name}: every place came back");
    last_parts_behind(&second);
    // One poll takes no more ends than its queue pair's completion cap.
    let cap = super::limits::completion_cap(entries) as usize;
    all_end(&mut disk, &second, cap.min(48));
    first
}

/// `all_end` polls up to `burst` ends at a time and requires one successful end for each accepted command of `taken`.
fn all_end(
    disk: &mut SpdkDisk<'_, Scripted>,
    taken: &[Result<Vec<u32>, RefusalReason>],
    burst: usize,
) {
    let mut left = taken.iter().flatten().map(Vec::len).sum::<usize>();
    assert_eq!(disk.staging().accepted(), left, "premise: they are out");
    let mut ends = Vec::new();
    while left > 0 {
        let next = (left - 1) % burst + 1;
        ends.extend(pick(disk, next));
        left -= next;
    }
    ends.sort_by_key(|end| end.token.raw());
    let mut ended = ends.into_iter();
    for (raw, parts) in (0..).zip(taken) {
        let Ok(parts) = parts else { continue };
        let end = ended.next().expect("an end for each accepted command");
        assert_eq!(end.token.raw(), raw, "one end for each accepted command");
        let whole = end.status.classify(parts.iter().sum::<u32>() * 512);
        assert_eq!(whole, Classification::Success, "command {raw}");
    }
    assert_eq!(ended.next(), None, "a refused command has no end");
    assert_eq!(disk.staging().accepted(), 0, "every place is free");
}

fn last_parts_behind(taken: &[Result<Vec<u32>, RefusalReason>]) {
    let left = (taken.iter().flatten()).flat_map(|parts| (0..parts.len()).rev());
    SCRIPT.with_borrow_mut(|script| {
        let (last, ahead): (Vec<_>, Vec<_>) =
            (script.queued.drain(..).zip(left)).partition(|&(_, left)| left == 0);
        let queued = ahead.into_iter().chain(last);
        script.queued = queued.map(|(submit, _)| submit).collect();
    });
}

fn lay(
    disk: &mut SpdkDisk<'_, Scripted>,
    commands: &str,
    places: &[DmaRange],
) -> Vec<Result<Vec<u32>, RefusalReason>> {
    (0..)
        .zip(commands.chars())
        .map(|(raw, command)| one(disk, raw, command, places))
        .collect()
}

fn one(
    disk: &mut SpdkDisk<'_, Scripted>,
    raw: u64,
    command: char,
    places: &[DmaRange],
) -> Result<Vec<u32>, RefusalReason> {
    enum Sends {
        Read,
        Fill,
        Maintenance,
    }
    let (sends, len) = match command {
        'r' => (Sends::Read, TRANSFER),
        't' => (Sends::Read, PART + 4096),
        'p' => (Sends::Read, 4096),
        'b' => (Sends::Read, 4 * TRANSFER),
        'w' => (Sends::Fill, TRANSFER),
        's' => (Sends::Fill, 4096),
        'm' => (Sends::Maintenance, TRANSFER),
        'j' | 'u' => (Sends::Maintenance, 4 * TRANSFER),
        other => panic!("no command is named {other}"),
    };
    let (device, place) = (DeviceRange::new(0, len).unwrap(), places[raw as usize]);
    let memory = DmaRange::new(place.addr(), place.offset(), len);
    let token = CommandToken::from_raw(raw);
    let before = SCRIPT.with_borrow(|script| script.submits.len());
    disk.write_lane(matches!(sends, Sends::Fill).then_some((raw as u32, 0)));
    // SAFETY: No other token has this place. Its allocation outlives the driver, nothing refers to its bytes while the
    // command is out, and the scripted native layer records only an address.
    let taken = unsafe {
        match sends {
            Sends::Read => disk.submit_read(token, device, memory),
            Sends::Fill | Sends::Maintenance => disk.submit_write(token, device, memory),
        }
    };
    disk.write_lane(None);
    reason(taken).map(|()| sent(before).iter().map(|part| part.2).collect())
}

fn parts(sectors: &[u32]) -> Result<Vec<u32>, RefusalReason> {
    Ok(sectors.to_vec())
}

#[test]
fn a_queue_of_64_entries_holds_the_journal_s_longest_write_and_both_commands_of_a_pass_behind_any_reads_and_fills()
 {
    let count = |parts: &Result<Vec<u32>, RefusalReason>| parts.as_ref().map(Vec::len).ok();
    let (four, one, waits) = (Some(4), Some(1), None);
    let rows = [
        (
            "p".repeat(8) + &"w".repeat(8),
            [vec![one; 8], vec![four; 7], vec![waits]].concat(),
        ),
        ("r".repeat(8) + "ww", [vec![four; 9], vec![waits]].concat()),
        (
            "w".repeat(11) + &"r".repeat(8),
            [vec![four; 6], vec![one; 4], vec![waits], vec![one; 8]].concat(),
        ),
        (
            "rrrrwwwwwrrrr".to_owned(),
            [
                vec![four; 5],
                vec![one; 4],
                vec![four; 2],
                vec![Some(3), one],
            ]
            .concat(),
        ),
        (
            "w".repeat(6) + "sssss",
            [vec![four; 6], vec![one; 4], vec![waits]].concat(),
        ),
    ];
    for (nth, (order, cut)) in rows.into_iter().enumerate() {
        for (last, behind) in ["bujm", "jbum", "mjbu"].into_iter().enumerate() {
            let name = format!("shares-{nth}-{last}");
            let taken = laid(&name, 64, &format!("{order}{behind}"));
            let (shared, kept) = taken.split_at(order.len());
            let shared: Vec<Option<usize>> = shared.iter().map(count).collect();
            assert_eq!(shared, cut, "{order}");
            let kept: Vec<Option<usize>> = kept.iter().map(count).collect();
            let free = 48 - cut.iter().flatten().sum::<usize>();
            let owed = match (free, last) {
                (12, 2) => [one, four, four, waits],
                (12, _) => [four, four, four, waits],
                (_, 2) => [one, four, four, four],
                _ => [four, four, four, one],
            };
            assert_eq!(kept, owed, "{order}, then {behind}, {free} free");
        }
    }
}

#[test]
fn beside_a_write_of_the_journal_a_queue_of_64_entries_takes_nine_fills_and_the_next_behind_one_end()
 {
    let (_bytes, mut disk, places) = placed("fills-beside-the-journal", 64, 11);
    let taken = lay(&mut disk, "jwwwwwwwwww", &places);
    let count = |parts: &Result<Vec<u32>, RefusalReason>| parts.as_ref().map_or(0, Vec::len);
    let counts: Vec<usize> = taken.iter().map(count).collect();
    assert_eq!(counts, [4, 4, 4, 4, 4, 4, 1, 1, 1, 1, 0]);
    assert_eq!(taken[10], Err(RefusalReason::QueueFull));
    assert_eq!(tokens(&mut disk, 1), [0; 0], "one part of the journal's");
    assert_eq!(
        one(&mut disk, 10, 'w', &places).as_ref().map(Vec::len),
        Ok(1),
        "the place of the part that ended goes to the fill that waited"
    );
    let ended = [16, 12].map(|ends| tokens(&mut disk, ends).len());
    assert_eq!(ended.iter().sum::<usize>(), 11, "every command ends");
}

#[test]
fn eight_reads_leave_in_the_parts_that_a_queue_of_each_length_holds_beside_the_plan_s_writes() {
    let rows: [(u32, [usize; 8], Option<u32>); 5] = [
        (64, [4; 8], Some(16)),
        (58, [4; 8], Some(16)),
        (57, [4, 4, 4, 4, 4, 4, 4, 3], Some(16)),
        (47, [4, 4, 4, 4, 4, 2, 1, 1], Some(16)),
        (46, [1; 8], None),
    ];
    for (entries, cut, writes) in rows {
        let commands = entries - super::limits::completion_cap(entries);
        let taken = laid(&format!("length-{entries}"), entries, &"r".repeat(8));
        let taken = taken
            .into_iter()
            .map(|parts| parts.map_or(0, |parts| parts.len()));
        assert_eq!(taken.collect::<Vec<_>>(), cut, "{entries} entries");
        let shares = AttachShape::shares(DeviceKind::Hdd, commands);
        assert_eq!(shares.map(|shares| shares.writes), writes, "{entries}");
        let held = shares.map_or(commands, |shares| shares.shared + 12);
        assert_eq!(held, commands, "{entries}: the shares are the queue");
    }
}

#[test]
fn a_get_of_one_command_or_two_counts_once_at_a_short_queue_so_no_place_is_kept_for_it_again() {
    let counts = |parts: &Result<Vec<u32>, RefusalReason>| parts.as_ref().map(Vec::len).ok();
    let of = |count: usize, parts: usize| vec![Some(parts); count];
    let waits = vec![None];
    let rows = [
        (
            64,
            "p".repeat(8) + &"w".repeat(8),
            [of(8, 1), of(7, 4), waits.clone()].concat(),
        ),
        (
            47,
            "p".repeat(8) + "wwwww",
            [of(8, 1), of(4, 4), waits.clone()].concat(),
        ),
        (
            64,
            "t".repeat(8) + "wwwwww",
            [of(8, 2), of(5, 4), waits.clone()].concat(),
        ),
        (
            64,
            "p".repeat(7) + &"m".repeat(25) + "r",
            [of(32, 1), of(1, 4)].concat(),
        ),
        (
            64,
            "b".to_owned() + &"p".repeat(7) + &"w".repeat(8) + "ruj",
            [
                of(1, 4),
                of(7, 1),
                of(6, 4),
                of(1, 1),
                waits.clone(),
                of(1, 1),
                of(2, 4),
            ]
            .concat(),
        ),
        (
            64,
            "ttt".to_owned() + &"w".repeat(17) + "rrrrrbuj",
            [of(3, 2), of(3, 4), of(13, 1), waits, of(5, 1), of(3, 4)].concat(),
        ),
    ];
    for (nth, (entries, order, owed)) in rows.into_iter().enumerate() {
        let taken = laid(&format!("counts-{nth}"), entries, &order);
        let taken: Vec<_> = taken.iter().map(counts).collect();
        assert_eq!(taken, owed, "{order} at {entries} entries");
    }
}

#[test]
fn a_get_with_one_part_left_at_a_short_queue_counts_once_until_that_part_ends() {
    let (_bytes, mut disk, places) = placed("last-part", 64, 17);
    let gets = lay(&mut disk, "rrrrrrrr", &places);
    assert_eq!(gets, vec![parts(&[128; 4]); 8]);
    last_parts_behind(&gets);
    for ends in [16, 8] {
        assert_eq!(pick(&mut disk, ends), [], "one part of each get is out");
    }
    for raw in 8..15 {
        let fill = one(&mut disk, raw, 'w', &places);
        assert_eq!(fill, parts(&[128; 4]), "fill {raw}");
    }
    let full = Err(RefusalReason::QueueFull);
    let eighth = one(&mut disk, 15, 'w', &places);
    assert_eq!(eighth, full, "12 places are the journal's and a pass's");
    assert_eq!(tokens(&mut disk, 1), [0], "the first get ended");
    let eighth = one(&mut disk, 15, 'w', &places);
    assert_eq!(eighth, full, "that place is the next get's");
    let next = one(&mut disk, 16, 'r', &places);
    assert_eq!(next, parts(&[512]), "the next get");
}

#[test]
fn a_read_goes_in_the_parts_that_stand_free_and_with_none_free_it_is_refused() {
    for (writes, last) in [
        (26, parts(&[176, 176, 160])),
        (27, parts(&[256; 2])),
        (28, parts(&[512])),
        (47, parts(&[512])),
        (48, Err(RefusalReason::QueueFull)),
    ] {
        let order = format!("{}r", "m".repeat(writes));
        let taken = laid(&format!("free-{writes}"), 64, &order);
        assert_eq!(taken.last(), Some(&last), "{writes} writes out");
    }
}

#[test]
fn nine_reads_beside_29_writes_and_the_journal_s_fit_the_192_commands_of_256_entries_and_none_is_refused()
 {
    let table = format!("{}{}j", "r".repeat(9), "w".repeat(29));
    let eight = AttachShape::whole_beside(DeviceKind::Hdd).unwrap() as usize;
    let mut whole = vec![parts(&[64; 8]); eight];
    whole.extend(vec![parts(&[512]); 9 - eight]);
    whole.push(parts(&[64; 8]));
    whole.extend(vec![parts(&[128; 4]); 28]);
    whole.push(parts(&[512; 4]));
    let of =
        |order: &str, entries| laid(&format!("whole-{}-{entries}", order.len()), entries, order);
    for entries in [256, 1024] {
        assert_eq!(of(&table, entries), whole, "{entries} entries");
        let commands = entries - super::limits::completion_cap(entries);
        assert_eq!(AttachShape::shares(DeviceKind::Hdd, commands), None);
    }
    let natives = whole.iter().flatten().map(Vec::len).sum::<usize>();
    let sum = 8 * eight + (9 - eight) + 8 + 28 * 4 + 4;
    assert_eq!(
        natives, sum,
        "{eight} reads and the first write in eight parts"
    );
    let more = (192 - sum) / 4;
    let past = of(&format!("{table}{}", "w".repeat(more + 1)), 256);
    whole.extend(vec![parts(&[128; 4]); more]);
    whole.push(Err(RefusalReason::QueueFull));
    assert_eq!(past, whole, "{more} further writes fit");
    let shape = AttachShape::expected(DeviceKind::Hdd, 4096);
    let grant = DriverGrant::expected(DeviceKind::Hdd, None);
    let host = HostGrant::planned(DeviceKind::Hdd);
    let plan = AttachShape::derive(Some(DeviceKind::Hdd), &grant, 4096, &host).unwrap();
    assert_eq!((shape.read_commands, plan.open_writes), (8, 29), "the plan");
}

#[test]
fn each_of_the_four_sizes_of_a_read_or_of_a_lone_write_leaves_in_its_count_of_commands() {
    let mut bytes = backing();
    let mut disk = hdd("four-sizes", 48, &mut bytes);
    for (len, reads, writes) in [
        (12_288, 1, 1),
        (16_384, 1, 1),
        (32_768, 1, 1),
        (53_248, 1, 1),
        (57_344, 1, 1),
        (61_440, 2, 1),
        (BODY, 8, 8),
        (245_760, 8, 8),
        (TRANSFER, 8, 8),
    ] {
        let command = range(0, len, &mut bytes);
        for (count, write_too) in [(reads, false), (writes, true)] {
            let before = sent(0).len();
            let taken = match write_too {
                true => write(&mut disk, command),
                false => read(&mut disk, command),
            };
            assert_eq!(taken, Ok(()), "{len}");
            assert_eq!(sent(before).len(), count, "{len}, a write: {write_too}");
            assert_eq!(pick(&mut disk, count).len(), 1, "{len}: one end");
        }
    }
}

#[test]
fn a_read_that_a_start_names_leaves_in_the_parts_of_a_write_and_a_hit_beside_it_in_eight() {
    let mut bytes = backing();
    let mut disk = hdd("start", 48, &mut bytes);
    let command = range(0, TRANSFER, &mut bytes);
    for (lane, cut) in [(Some((2, 0)), vec![128; 4]), (None, vec![64; 8])] {
        let before = sent(0).len();
        disk.write_lane(lane);
        assert_eq!(read(&mut disk, command), Ok(()), "{lane:?}");
        disk.write_lane(None);
        let sectors: Vec<u32> = sent(before).iter().map(|part| part.2).collect();
        assert_eq!(sectors, cut, "{lane:?}");
        assert_eq!(pick(&mut disk, cut.len()).len(), 1, "{lane:?}");
    }
}

/// A following read holds 196,608 to 262,144 bytes.
#[test]
fn a_following_read_leaves_as_one_command_beside_any_reads_and_a_get_s_read_of_its_length_in_eight()
{
    let mut bytes = backing();
    for (name, other) in [("bodies", BODY), ("pages", 4096)] {
        for (len, whole) in [(TRANSFER, 512), (196_608, 384)] {
            let mut disk = hdd(&format!("following-{name}-{len}"), 48, &mut bytes);
            for others in 0..8 {
                disk.write_lane(Some(FOLLOWING));
                let cut = body(&mut disk, 100 + others, len, &mut bytes);
                disk.write_lane(None);
                assert_eq!(cut, [whole], "beside {others} {name}");
                SCRIPT.with_borrow_mut(|script| script.queued.rotate_right(1));
                let ended: Vec<_> = pick(&mut disk, 1).iter().map(|end| end.token).collect();
                assert_eq!(ended, [CommandToken::from_raw(100 + others)], "{name}");
                body(&mut disk, others, other, &mut bytes);
            }
        }
    }
    for refused in [false, true] {
        let mut disk = hdd(&format!("following-get-{refused}"), 48, &mut bytes);
        let rc = if refused { -libc::ENOMEM } else { 0 };
        SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(rc));
        disk.write_lane(Some(FOLLOWING));
        let taken = read(&mut disk, range(0, TRANSFER, &mut bytes));
        disk.write_lane(None);
        assert_eq!(taken.is_err(), refused);
        if !refused {
            assert_eq!(pick(&mut disk, 1).len(), 1);
        }
        let get = body(&mut disk, 1, TRANSFER, &mut bytes);
        assert_eq!(get, [64; 8], "a get, the following read refused: {refused}");
    }
}

#[test]
fn a_read_in_eight_parts_fails_once_behind_its_last_end_whichever_part_failed_or_ended_first() {
    let failed = ended(DeviceStatus::Nvme(READ_ERROR));
    for place in [1, 4, 8] {
        for first in [false, true] {
            let mut bytes = backing();
            let mut disk = hdd(&format!("place-{place}-{first}"), 48, &mut bytes);
            let command = range(0, BODY, &mut bytes);
            assert_eq!(read(&mut disk, command), Ok(()));
            SCRIPT.with_borrow_mut(|script| {
                let nth = if first { 0 } else { place - 1 };
                if first {
                    let part = script.queued.remove(place - 1).expect("eight are out");
                    script.queued.push_front(part);
                }
                script.status.extend(vec![0; nth]);
                script.status.push_back(READ_ERROR);
            });
            for out in (1..8).rev() {
                assert_eq!(pick(&mut disk, 1), [], "part {place}: {out} are out");
            }
            assert_eq!(pick(&mut disk, 1), failed, "part {place}, first: {first}");
            assert_eq!(read(&mut disk, command), Ok(()), "the same read again");
            let whole = pick(&mut disk, 8);
            assert_eq!(whole.len(), 1);
            assert_eq!(whole[0].status.classify(BODY), Classification::Success);
        }
    }
}

#[test]
fn a_read_whose_fourth_part_of_eight_never_ends_has_no_end_and_the_reads_beside_it_do() {
    let mut bytes = backing();
    let mut disk = hdd("silent", 48, &mut bytes);
    let command = range(0, BODY, &mut bytes);
    assert_eq!(read(&mut disk, command), Ok(()));
    let silent = SCRIPT.with_borrow_mut(|script| script.queued.remove(3).unwrap());
    assert_eq!(pick(&mut disk, 7), [], "seven ended, one is out");
    for turn in 0..64 {
        let page = range(0, 4096, &mut bytes);
        let token = CommandToken::from_raw(100 + turn);
        // SAFETY: `memory` lies in the test's allocation, which outlives the driver, and the scripted native layer
        // keeps its address without touching its bytes.
        let taken = unsafe { disk.submit_read(token, page.0, page.1) };
        assert_eq!(taken, Ok(()), "turn {turn}");
        let done: Vec<_> = pick(&mut disk, 1).iter().map(|end| end.token).collect();
        assert_eq!(done, [token], "turn {turn}: the read in parts has no end");
    }
    SCRIPT.with_borrow_mut(|script| script.queued.push_back(silent));
    let done = pick(&mut disk, 1);
    assert_eq!(done.len(), 1, "its one end comes behind the eighth part");
    assert_eq!(done[0].token, TOKEN);
}
fn body(disk: &mut SpdkDisk<'_, Scripted>, raw: u64, len: u32, bytes: &mut [u8]) -> Vec<u32> {
    let (device, memory) = range(0, len, bytes);
    let before = sent(0).len();
    // SAFETY: `memory` lies in the test's allocation, which outlives the driver, and the scripted native layer keeps
    // its address without touching its bytes.
    let taken = unsafe { disk.submit_read(CommandToken::from_raw(raw), device, memory) };
    assert_eq!(taken, Ok(()), "read {raw}");
    sent(before).iter().map(|part| part.2).collect()
}

const EIGHT: [u32; 8] = [64, 64, 64, 56, 56, 56, 56, 56];

#[test]
fn a_large_read_beside_seven_others_leaves_in_eight_parts_and_beside_eight_or_more_as_one_command()
{
    assert_eq!(AttachShape::whole_beside(DeviceKind::Hdd), Some(8));
    for (name, other) in [("bodies", BODY), ("pages", 4096), ("two-parts", 61_440)] {
        let mut bytes = backing();
        let mut disk = hdd(&format!("crowd-{name}"), 48, &mut bytes);
        for others in 0..10 {
            let cut = body(&mut disk, 100 + others, BODY, &mut bytes);
            let owed = if others < 8 {
                EIGHT.to_vec()
            } else {
                vec![472]
            };
            assert_eq!(cut, owed, "beside {others} {name}");
            let standing = disk.staging().standing(true, 8);
            assert_eq!(standing, (others as u32 + 1).min(8), "no count past 8");
            SCRIPT.with_borrow_mut(|script| {
                let all = script.queued.len();
                script.queued.rotate_right(cut.len() % all);
            });
            let ended: Vec<_> = pick(&mut disk, cut.len())
                .iter()
                .map(|end| end.token)
                .collect();
            assert_eq!(ended, [CommandToken::from_raw(100 + others)], "{name}");
            body(&mut disk, others, other, &mut bytes);
        }
    }
}

/// Gets of four sizes come at drawn instants and end in the order in which they came, and at most eight are out. Each
/// large one leaves in parts, whatever stands beside it, and some find five, six and seven others.
#[test]
fn a_large_get_beside_up_to_seven_others_that_came_at_drawn_instants_leaves_in_eight_parts() {
    let mut bytes = backing();
    let mut disk = hdd("drawn-instants", 48, &mut bytes);
    let mut seed = 20_270_102_u64;
    let mut draw = move |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let (mut out, mut beside) = (VecDeque::new(), [0; 8]);
    for raw in 0..4_000 {
        while out.len() == 8 || (!out.is_empty() && draw(100) < 47) {
            let (first, commands) = out.pop_front().unwrap();
            let ended: Vec<_> = (pick(&mut disk, commands).iter())
                .map(|end| end.token.raw())
                .collect();
            assert_eq!(ended, [first], "its parts end as one read");
        }
        let len = [8_192, 8_704, 15_872, BODY][draw(4) as usize];
        let cut = body(&mut disk, raw, len, &mut bytes);
        if len == BODY {
            assert_eq!(cut, EIGHT, "get {raw} beside {} others", out.len());
            beside[out.len()] += 1;
        }
        out.push_back((raw, cut.len()));
    }
    assert!(beside.iter().all(|&large| large > 20), "{beside:?}");
}

/// Each row lists the reads ahead of a large one: `f` a following read, `g` a get of 241,664 bytes, `p` a page's read, and `.` the end of the one command out.
#[test]
fn a_following_read_is_none_of_the_eight_others_beside_which_a_large_read_leaves_as_one_command() {
    for (ahead, cut) in [
        ("fff", &EIGHT[..]),
        ("fffppppp", &EIGHT),
        ("fffggggg", &EIGHT),
        ("fppppppp", &EIGHT),
        ("fpppppppp", &[472]),
        ("f.pppppppp", &[472]),
        ("fgggggggg", &[472]),
    ] {
        let mut bytes = backing();
        let mut disk = hdd(&format!("crowd-{ahead}"), 48, &mut bytes);
        for (raw, word) in (0..).zip(ahead.chars()) {
            let len = match word {
                'f' => TRANSFER,
                'g' => BODY,
                'p' => 4096,
                _ => {
                    assert_eq!(pick(&mut disk, 1).len(), 1, "{ahead}");
                    continue;
                }
            };
            disk.write_lane((word == 'f').then_some(FOLLOWING));
            body(&mut disk, raw, len, &mut bytes);
            disk.write_lane(None);
        }
        let large = body(&mut disk, 99, BODY, &mut bytes);
        assert_eq!(large, cut, "behind {ahead}");
    }
}

#[test]
fn a_read_counts_once_among_the_others_until_its_last_part_ends_and_a_write_never_does() {
    let mut bytes = backing();
    let mut disk = hdd("counts-once", 48, &mut bytes);
    for raw in 10..18 {
        assert_eq!(body(&mut disk, raw, BODY, &mut bytes), EIGHT, "read {raw}");
    }
    let pages = range(0, BODY, &mut bytes);
    assert_eq!(write(&mut disk, pages), Ok(()));
    assert_eq!(disk.staging().standing(false, 8), 1, "the one write");
    assert_eq!(pick(&mut disk, 7), [], "one part of the first read is out");
    assert_eq!(
        body(&mut disk, 18, BODY, &mut bytes),
        [472],
        "it counts still"
    );
    let ended: Vec<_> = pick(&mut disk, 1)
        .iter()
        .map(|end| end.token.raw())
        .collect();
    assert_eq!(ended, [10], "the first read ended");
    assert_eq!(body(&mut disk, 19, BODY, &mut bytes), [472], "eight others");
    assert_eq!(pick(&mut disk, 8).len(), 1, "the second read ended");
    assert_eq!(pick(&mut disk, 8).len(), 1, "the third read ended");
    assert_eq!(body(&mut disk, 20, BODY, &mut bytes), EIGHT, "seven others");
}

#[test]
fn a_full_house_of_nine_reads_takes_65_commands_and_each_read_that_is_out_keeps_the_cut_it_left_in()
{
    let mut bytes = backing();
    let mut disk = hdd("full-house", 48, &mut bytes);
    let cuts: Vec<usize> = (0..9)
        .map(|raw| body(&mut disk, raw, BODY, &mut bytes).len())
        .collect();
    assert_eq!(cuts, [8, 8, 8, 8, 8, 8, 8, 8, 1]);
    assert_eq!(sent(0).len(), 65);
    assert_eq!(pick(&mut disk, 8).len(), 1, "the first read ended");
    assert_eq!(body(&mut disk, 9, BODY, &mut bytes), [472], "eight others");
    let ends: Vec<_> = (0..7).flat_map(|_| pick(&mut disk, 8)).collect();
    let ended: Vec<u64> = ends.iter().map(|end| end.token.raw()).collect();
    assert_eq!(ended, [1, 2, 3, 4, 5, 6, 7], "eight ends each");
    let ends = pick(&mut disk, 2);
    let ended: Vec<u64> = ends.iter().map(|end| end.token.raw()).collect();
    assert_eq!(ended, [8, 9], "one end each");
    let whole = |end: &Completion| end.status.classify(BODY) == Classification::Success;
    assert!(ends.iter().all(whole));
    assert_eq!(
        body(&mut disk, 10, BODY, &mut bytes),
        EIGHT,
        "an idle device"
    );
}

#[test]
fn a_fault_of_a_read_that_left_as_one_command_ends_that_read_alone_with_its_status_beside_a_failed_part()
 {
    let mut bytes = backing();
    let mut disk = hdd("crowd-fault", 48, &mut bytes);
    for raw in 0..9 {
        body(&mut disk, raw, BODY, &mut bytes);
    }
    SCRIPT.with_borrow_mut(|script| {
        script.status.extend([0, READ_ERROR]);
        script.status.extend([0; 62]);
        script.status.push_back(READ_ERROR);
    });
    let ends: Vec<_> = (0..9).flat_map(|_| pick(&mut disk, 8)).collect();
    let failed = DeviceStatus::Nvme(READ_ERROR);
    let ended: Vec<_> = (ends
        .iter()
        .map(|end| (end.token.raw(), end.status == failed)))
    .collect();
    let owed: Vec<_> = (0..9).map(|raw| (raw, raw == 0 || raw == 8)).collect();
    assert_eq!(
        ended, owed,
        "the first read by its part, the ninth by itself"
    );
    assert_eq!(
        body(&mut disk, 9, BODY, &mut bytes),
        EIGHT,
        "the same read again"
    );
}

fn put(disk: &mut SpdkDisk<'_, Scripted>, raw: u64, len: u32, bytes: &mut [u8]) -> Vec<u32> {
    put_from(disk, raw, memory(bytes, len))
}

fn put_from(disk: &mut SpdkDisk<'_, Scripted>, raw: u64, memory: DmaRange) -> Vec<u32> {
    let device = DeviceRange::new(0, memory.byte_len()).unwrap();
    let before = sent(0).len();
    // SAFETY: The caller's allocation outlives the driver, and the scripted native layer records only an address.
    let taken = unsafe { disk.submit_write(CommandToken::from_raw(raw), device, memory) };
    assert_eq!(taken, Ok(()), "write {raw}");
    sent(before).iter().map(|part| part.2).collect()
}

fn tokens(disk: &mut SpdkDisk<'_, Scripted>, ends: usize) -> Vec<u64> {
    let ends = pick(disk, ends);
    ends.iter().map(|end| end.token.raw()).collect()
}

const LONE: [u32; 8] = [64, 64, 64, 64, 64, 64, 64, 24];
const BESIDE: [u32; 4] = [120, 120, 120, 112];

#[test]
fn a_large_write_leaves_in_eight_with_no_other_open_and_in_four_beside_one_of_any_length() {
    for (name, other, natives) in [
        ("page", 4096, 1),
        ("run", PART, 1),
        ("body", BODY, 8),
        ("journal", 4 * TRANSFER, 4),
    ] {
        let mut bytes = backing();
        let mut disk = hdd(&format!("few-{name}"), 48, &mut bytes);
        assert_eq!(put(&mut disk, 1, BODY, &mut bytes), LONE, "{name}");
        assert_eq!(tokens(&mut disk, 8), [1], "{name}");
        assert_eq!(put(&mut disk, 2, other, &mut bytes).len(), natives);
        assert_eq!(put(&mut disk, 3, BODY, &mut bytes), BESIDE, "{name}");
        assert_eq!(tokens(&mut disk, natives), [2], "{name}");
        assert_eq!(put(&mut disk, 4, BODY, &mut bytes), BESIDE, "{name}");
        assert_eq!(tokens(&mut disk, 8), [3, 4], "{name}");
        assert_eq!(put(&mut disk, 5, BODY, &mut bytes), LONE, "{name}");
    }
}

#[test]
fn a_lone_write_leaves_in_parts_of_32_768_bytes_with_the_short_one_last() {
    let mut bytes = backing();
    let mut disk = hdd("lone-lengths", 48, &mut bytes);
    let rows: [(u32, &[u32]); 5] = [
        (PART, &[128]),
        (69_632, &[64, 64, 8]),
        (102_400, &[64, 64, 64, 8]),
        (131_072, &[64; 4]),
        (BODY, &LONE),
    ];
    for (len, parts) in rows {
        assert_eq!(put(&mut disk, 1, len, &mut bytes), parts, "{len}");
        assert_eq!(tokens(&mut disk, parts.len()), [1], "{len}");
    }
}

/// In the first row the following read ended and a page's write holds its record; in the second it is at the device.
#[test]
fn a_following_read_is_no_other_write_and_marks_no_write_that_takes_its_record() {
    for (ended, cut) in [(true, &BESIDE[..]), (false, &LONE)] {
        let mut bytes = backing();
        let mut disk = hdd(&format!("few-following-{ended}"), 48, &mut bytes);
        disk.write_lane(Some(FOLLOWING));
        assert_eq!(body(&mut disk, 1, TRANSFER, &mut bytes), [512]);
        disk.write_lane(None);
        if ended {
            assert_eq!(tokens(&mut disk, 1), [1]);
            assert_eq!(put(&mut disk, 2, 4096, &mut bytes), [8]);
        }
        assert_eq!(put(&mut disk, 3, BODY, &mut bytes), cut, "ended: {ended}");
    }
}

/// A driver behind 41 entries cuts no read, so a following read goes by the road of one command.
#[test]
fn a_following_read_on_a_queue_that_cuts_no_read_counts_as_no_other_read() {
    let mut bytes = backing();
    let mut disk = hdd_over("uncut-following", limits(48, 41), &mut bytes);
    disk.write_lane(Some(FOLLOWING));
    assert_eq!(body(&mut disk, 1, TRANSFER, &mut bytes), [512]);
    disk.write_lane(None);
    assert_eq!(disk.staging().standing(true, 1), 0, "the following read");
    assert_eq!(body(&mut disk, 2, TRANSFER, &mut bytes), [512]);
    assert_eq!(disk.staging().standing(true, 2), 1, "the get alone");
}

/// A queue of 64 entries is short of the table's parts.
#[test]
fn a_following_read_on_a_queue_of_64_entries_leaves_in_four_parts_as_any_other_read() {
    for (name, lane) in [("short-following", Some(FOLLOWING)), ("short-get", None)] {
        let mut bytes = backing();
        let mut disk = hdd_over(name, limits(48, 64), &mut bytes);
        disk.write_lane(lane);
        let cut = body(&mut disk, 1, TRANSFER, &mut bytes);
        assert_eq!(cut, [128; 4], "{name}");
        assert_eq!(disk.staging().reading(8).0, 1, "{name}: a read's place");
    }
}

#[test]
fn a_lone_write_leaves_in_parts_of_32_768_bytes_whatever_transfer_the_controller_grants() {
    let rows: [(u32, u32, &[u32], &[u32]); 7] = [
        (69_632, 69_632, &[64, 64, 8], &[72, 64]),
        (98_304, 98_304, &[64; 3], &[96, 96]),
        (131_072, 69_632, &[64, 64, 8], &[72, 64]),
        (131_072, 126_976, &[64, 64, 64, 56], &[128, 120]),
        (131_072, 131_072, &[64; 4], &[128; 2]),
        (196_608, 196_608, &[64; 6], &[128; 3]),
        (262_144, 262_144, &[64; 8], &[128; 4]),
    ];
    for (nth, (transfer, len, lone, beside)) in rows.into_iter().enumerate() {
        let mut bytes = backing();
        let limits = granting(transfer, 48, ENTRIES);
        assert_eq!(limits.transfer, transfer, "premise: the grant");
        let mut disk = hdd_over(&format!("grant-{nth}"), limits, &mut bytes);
        let (first, second) = bytes.split_at_mut(TRANSFER as usize);
        let first = memory(first, len);
        let second = DmaRange::new(NonNull::from(second).cast(), TRANSFER as usize, len);
        assert_eq!(put_from(&mut disk, 1, first), lone, "{len}/{transfer}");
        assert_eq!(put_from(&mut disk, 2, second), beside, "{transfer}");
        assert_eq!(tokens(&mut disk, lone.len()), [1], "{transfer}");
        assert_eq!(tokens(&mut disk, beside.len()), [2], "{transfer}");
    }
}

#[test]
fn a_write_in_eight_is_open_until_its_last_part_ends_and_reads_leave_the_count_alone() {
    let mut bytes = backing();
    let mut disk = hdd("few-reads", 48, &mut bytes);
    assert_eq!(put(&mut disk, 1, BODY, &mut bytes), LONE);
    let reads = |disk: &mut SpdkDisk<'_, Scripted>, bytes: &mut [u8]| -> usize {
        let cuts = (10..18).map(|raw| body(disk, raw, BODY, bytes).len());
        cuts.sum()
    };
    let natives = reads(&mut disk, &mut bytes);
    assert_eq!(tokens(&mut disk, 7), [0; 0], "one part of eight is out");
    assert_eq!(put(&mut disk, 2, BODY, &mut bytes), BESIDE);
    assert_eq!(tokens(&mut disk, 1), [1], "told behind the last part");
    let ended: usize = (0..8).map(|_| tokens(&mut disk, natives / 8).len()).sum();
    assert_eq!(ended, 8, "the reads ended");
    reads(&mut disk, &mut bytes);
    assert_eq!(tokens(&mut disk, 4), [2], "eight reads are open");
    assert_eq!(put(&mut disk, 3, BODY, &mut bytes), LONE);
}

#[test]
fn a_start_s_named_read_keeps_its_four_parts_beside_fifteen_others() {
    let mut bytes = backing();
    let mut disk = hdd("start-crowd", 48, &mut bytes);
    disk.write_lane(Some((2, 0)));
    for raw in 0..16 {
        let cut = body(&mut disk, raw, TRANSFER, &mut bytes);
        assert_eq!(cut, [128; 4], "beside {raw} others");
    }
}

#[test]
fn only_an_hdd_namespace_with_no_boundary_takes_a_write_or_a_read_above_one_transfer() {
    let mut bytes = backing();
    let invalid = Err(RefusalReason::InvalidRange);
    let mut disk = hdd("bounds", 8, &mut bytes);
    let five = range(0, 5 * TRANSFER, &mut bytes);
    assert_eq!(reason(write(&mut disk, five)), invalid);
    assert_eq!(reason(read(&mut disk, five)), invalid);
    let two = range(0, 2 * TRANSFER, &mut bytes);
    let natives = SCRIPT.with_borrow(|script| script.submits.len());
    assert_eq!(natives, 0, "a refused range reaches no native call");
    drop(disk);

    SCRIPT.take();
    let mut ebs = SpdkDisk::<Scripted>::scripted("scripted:long-ebs", limits(8, ENTRIES));
    ebs.mark_verified(memory(&mut bytes, 4096));
    assert_eq!((ebs.long_write(), ebs.long_read()), (TRANSFER, TRANSFER));
    assert_eq!(reason(write(&mut ebs, two)), invalid);
    assert_eq!(reason(read(&mut ebs, two)), invalid);
    drop(ebs);

    SCRIPT.take();
    let address = "scripted:long-boundary";
    let mut bounded = SpdkDisk::<Scripted>::scripted_hdd(address, limits(8, ENTRIES), 1, 256);
    bounded.mark_verified(memory(&mut bytes, 4096));
    assert_eq!(bounded.long_write(), TRANSFER, "a boundary of 256 sectors");
    assert_eq!(reason(write(&mut bounded, two)), invalid);
    assert_eq!(reason(read(&mut bounded, two)), invalid);
    let body = range(0, BODY, &mut bytes);
    assert_eq!(read(&mut bounded, body), Ok(()));
    assert_eq!(
        sent(0).len(),
        1,
        "a namespace with a boundary sends one command"
    );
    drop(bounded);

    let shallow = hdd_over("shallow", limits(3, 8), &mut bytes);
    assert_eq!(shallow.long_write(), TRANSFER, "three records, four parts");
    drop(shallow);
    let parted = hdd("parted", 3, &mut bytes);
    assert_eq!(
        parted.long_write(),
        4 * TRANSFER,
        "12 records hold the four parts"
    );
}

/// Each poll entry completes one part. `pick_completions` delivers a single write completion when the fourth part finishes.
#[test]
fn a_poll_whose_entries_are_the_ends_of_a_write_s_parts_delivers_nothing_and_reads_the_queue_by_its_return()
 {
    let mut bytes = backing();
    let mut disk = hdd("part-ends", 8, &mut bytes);
    let command = range(8 * u64::from(TRANSFER), 4 * TRANSFER, &mut bytes);
    assert_eq!(write(&mut disk, command), Ok(()));
    assert_eq!(sent(0).len(), 4, "premise: four parts of one write");
    let mut picked = |ends: usize| {
        SCRIPT.with_borrow_mut(|script| script.finished.push_back(ends));
        let mut out = Vec::with_capacity(2);
        disk.pick_completions(&mut CompletionSink::new(&mut out, 2));
        let (returned, parts) =
            SCRIPT.with_borrow(|script| (script.poll_returns.last().copied(), script.queued.len()));
        (returned, out.len(), parts, disk.drained())
    };
    assert_eq!(
        [picked(2), picked(1), picked(1)],
        [
            (Some(2), 0, 2, false),
            (Some(1), 0, 1, true),
            (Some(1), 1, 0, true),
        ],
        "(the native poll's return, the completions delivered, the parts still at the device, whether the pick read the queue empty) for a poll of limit 2 that takes the ends of two parts, one that takes the third part's end, and one that takes the fourth's"
    );
}
