use std::ptr::NonNull;

use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, RefusalReason, SubmitRefusal,
};
use super::super::geometry::DeviceRange;
use super::super::shape::AttachShape;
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
const TOKEN: CommandToken = CommandToken::from_raw(7);
const ENTRIES: u32 = 256;

fn backing() -> Vec<u8> {
    vec![0; 5 * TRANSFER as usize]
}

fn memory(bytes: &mut [u8], len: u32) -> DmaRange {
    DmaRange::new(NonNull::from(bytes).cast::<u8>(), 0, len)
}

fn limits(depth: u32, entries: u32) -> Limits {
    let facts = NamespaceFacts {
        max_transfer: TRANSFER,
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
fn no_part_of_an_hdd_command_above_65_536_bytes_is_under_32_kib_and_the_parts_hold_it_whole_in_order()
 {
    let mut bytes = backing();
    let mut disk = hdd("shares", 48, &mut bytes);
    for len in (PART + 4096..=TRANSFER).step_by(4096) {
        for writes in [false, true] {
            let (before, command) = (sent(0).len(), range(0, len, &mut bytes));
            let taken = match writes {
                true => write(&mut disk, command),
                false => read(&mut disk, command),
            };
            assert_eq!(taken, Ok(()), "{len}");
            let parts = sent(before);
            let mut next = 0;
            for &(_, lba, sectors, ..) in &parts {
                assert_eq!((lba, sectors >= 64), (next, true), "{len}: {parts:?}");
                next += u64::from(sectors);
            }
            assert_eq!(next, u64::from(len / 512), "{len}: the parts hold it");
            assert_eq!(parts.len() as u32, len.div_ceil(PART), "{len}");
            assert_eq!(pick(&mut disk, parts.len()).len(), 1, "{len}");
        }
    }
}

fn reverse_ends() {
    SCRIPT.with_borrow_mut(|script| script.queued.make_contiguous().reverse());
}

#[test]
fn a_read_of_241_664_bytes_goes_out_as_four_reads_and_ends_once_behind_the_last_whatever_the_order_of_ends()
 {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd("read", 48, &mut bytes);
    let command = range(8 * u64::from(TRANSFER), BODY, &mut bytes);
    assert_eq!(read(&mut disk, command), Ok(()));
    let expected = [
        (false, 4096, 120, base, 0),
        (false, 4216, 120, base + 61_440, 0),
        (false, 4336, 120, base + 122_880, 0),
        (false, 4456, 112, base + 184_320, 0),
    ];
    assert_eq!(sent(0), expected, "one native read a part, on one qpair");
    reverse_ends();
    for ended in 1..4 {
        assert_eq!(pick(&mut disk, 1), [], "{ended} of four parts ended");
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
    assert_eq!(pick(&mut disk, 2), [], "the failed part ended, two are out");
    assert_eq!(pick(&mut disk, 1), [], "one part is out");
    let failed = ended(DeviceStatus::Nvme(READ_ERROR));
    assert_eq!(pick(&mut disk, 1), failed, "the failed part's own status");
    assert!(!disk.staging().failed_write, "a read's part is no write");
    drop(disk);

    let mut disk = hdd("posted-write", 8, &mut bytes);
    assert_eq!(write(&mut disk, command), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, WRITE_FAULT]));
    assert_eq!(pick(&mut disk, 3), [], "the failed part ended, one is out");
    let failed = ended(DeviceStatus::Nvme(WRITE_FAULT));
    assert_eq!(pick(&mut disk, 1), failed, "the failed part's own status");
    assert!(
        disk.staging().failed_write,
        "premise: a write's part is one"
    );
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
    assert_eq!(sent(3).len(), 4, "every part is taken");
    let done = pick(&mut disk, 4);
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
    let single = unsafe { disk.submit_write(CommandToken::from_raw(1), page.0, page.1) };
    assert_eq!(single, Ok(()));
    let before = sent(0).len();
    let second = reason(write(&mut disk, command));
    assert_eq!(second, full, "a table of one command has four records");
    assert_eq!(sent(before), [], "a command with no room sends no part");
    assert_eq!(pick(&mut disk, 1).len(), 1, "premise: the single one ended");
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

#[test]
fn a_full_table_of_commands_of_one_transfer_and_one_log_command_of_1_mib_is_taken_with_none_refused_for_room()
 {
    const COMMANDS: u32 = 48;
    let mut bytes = vec![0u8; (COMMANDS as usize + 3) * TRANSFER as usize];
    let mut disk = hdd("table", COMMANDS, &mut bytes);
    assert_eq!(
        disk.geometry().queue_depth,
        COMMANDS,
        "the table counts commands"
    );
    let base = NonNull::from(&mut bytes[..]).cast::<u8>();
    let mut offset = 0;
    for raw in 0..COMMANDS {
        let len = if raw == COMMANDS - 1 {
            4 * TRANSFER
        } else {
            TRANSFER
        };
        let device = DeviceRange::new(u64::from(offset), len).unwrap();
        // SAFETY: `offset + len` lies inside `bytes`.
        let memory = DmaRange::new(unsafe { base.add(offset as usize) }, offset as usize, len);
        let token = CommandToken::from_raw(u64::from(raw));
        // SAFETY: `memory` lies in the test's allocation, which outlives the driver, and the scripted native
        // layer keeps its address without touching bytes outside it.
        let taken = unsafe {
            match raw < 8 {
                true => disk.submit_read(token, device, memory),
                false => disk.submit_write(token, device, memory),
            }
        };
        assert_eq!(
            taken,
            Ok(()),
            "command {raw} of 8 reads, 39 writes and the log command"
        );
        offset += len;
    }
    let natives = SCRIPT.with_borrow(|script| script.submits.len());
    assert_eq!(
        natives, 192,
        "47 commands of four parts and the long one of four"
    );
    let done: Vec<Completion> = (0..8).flat_map(|_| pick(&mut disk, usize::MAX)).collect();
    let mut tokens: Vec<u64> = done.iter().map(|end| end.token.raw()).collect();
    tokens.sort_unstable();
    assert_eq!(tokens, (0..u64::from(COMMANDS)).collect::<Vec<_>>());
    let whole = |end: &Completion| end.status.classify(0) == Classification::Success;
    assert!(done.iter().all(whole), "each command ended whole");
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
fn on_hdd_65_536_bytes_are_one_command_and_69_632_two_and_on_ebs_and_nvme_241_664_bytes_are_one() {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd("sizes", 8, &mut bytes);
    let one = range(0, PART, &mut bytes);
    assert_eq!(read(&mut disk, one), Ok(()));
    assert_eq!(pick(&mut disk, 1).len(), 1);
    assert_eq!(write(&mut disk, one), Ok(()));
    assert_eq!(pick(&mut disk, 1).len(), 1);
    let whole = [(false, 0, 128, base, 0), (true, 0, 128, base, 0)];
    assert_eq!(sent(0), whole, "65,536 bytes are one command");
    let two = range(0, PART + 4096, &mut bytes);
    assert_eq!(read(&mut disk, two), Ok(()));
    assert_eq!(pick(&mut disk, 2).len(), 1);
    assert_eq!(write(&mut disk, two), Ok(()));
    let halves = [
        (false, 0, 72, base, 0),
        (false, 72, 64, base + 36_864, 0),
        (true, 0, 72, base, 0),
        (true, 72, 64, base + 36_864, 0),
    ];
    assert_eq!(sent(2), halves, "69,632 bytes are two");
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
fn an_hdd_whose_queue_is_short_of_the_table_s_parts_cuts_its_reads_alone_and_a_long_write_in_transfers()
 {
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd_over("short", limits(48, 248), &mut bytes);
    let body = range(0, BODY, &mut bytes);
    assert_eq!(write(&mut disk, body), Ok(()));
    let whole = [(true, 0, 472, base, 0)];
    assert_eq!(
        sent(0),
        whole,
        "248 entries hold 186 commands, six short of 192"
    );
    assert_eq!(pick(&mut disk, 1).len(), 1);
    assert_eq!(read(&mut disk, body), Ok(()));
    let sectors: Vec<u32> = sent(1).iter().map(|sent| sent.2).collect();
    assert_eq!(sectors, [120, 120, 120, 112], "a read leaves in parts");
    assert_eq!(pick(&mut disk, 4).len(), 1);
    assert_eq!(disk.long_write(), 4 * TRANSFER);
    let long = range(0, 4 * TRANSFER, &mut bytes);
    assert_eq!(write(&mut disk, long), Ok(()));
    let sectors: Vec<u32> = sent(5).iter().map(|sent| sent.2).collect();
    assert_eq!(sectors, [512; 4], "four parts of one transfer");
}

fn laid(name: &str, entries: u32, commands: &str) -> Vec<Result<Vec<u32>, RefusalReason>> {
    let mut bytes = backing();
    let mut disk = hdd_over(name, limits(48, entries), &mut bytes);
    let mut take = |(raw, command)| {
        let len = if command == 'j' {
            4 * TRANSFER
        } else {
            TRANSFER
        };
        let (device, memory) = range(0, len, &mut bytes);
        let token = CommandToken::from_raw(raw);
        let before = SCRIPT.with_borrow(|script| script.submits.len());
        // SAFETY: `memory` lies in `bytes`, which outlives `disk`, and the scripted native layer records only the
        // address of `memory`.
        let taken = unsafe {
            match command {
                'r' => disk.submit_read(token, device, memory),
                _ => disk.submit_write(token, device, memory),
            }
        };
        reason(taken).map(|()| sent(before).iter().map(|part| part.2).collect())
    };
    (0..).zip(commands.chars()).map(&mut take).collect()
}

fn parts(sectors: &[u32]) -> Result<Vec<u32>, RefusalReason> {
    Ok(sectors.to_vec())
}

#[test]
fn a_queue_of_64_entries_takes_8_reads_in_27_commands_beside_16_writes_the_journal_s_and_a_unit_in_any_order()
 {
    let (reads, writes) = ("r".repeat(8), "w".repeat(16));
    let orders = [
        format!("{reads}{writes}ju"),
        format!("{writes}{reads}uj"),
        format!("ju{writes}{reads}"),
    ];
    for (nth, order) in orders.iter().enumerate() {
        let taken = laid(&format!("shares-{nth}"), 64, &format!("{order}w"));
        let of = |command| {
            let all = order.chars().zip(&taken);
            all.filter(move |(named, _)| *named == command)
                .map(|(_, taken)| taken.clone())
                .collect::<Vec<_>>()
        };
        let mut cut = vec![parts(&[128; 4]); 6];
        cut.extend([parts(&[256; 2]), parts(&[512])]);
        assert_eq!(of('r'), cut, "{order}");
        assert_eq!(of('w'), vec![parts(&[512]); 16], "{order}");
        let (journal, unit) = (vec![parts(&[512; 4])], vec![parts(&[512])]);
        assert_eq!((of('j'), of('u')), (journal, unit), "{order}");
        let full = Err(RefusalReason::QueueFull);
        assert_eq!(taken.last(), Some(&full), "{order}: the 48 are out");
    }
}

#[test]
fn eight_reads_leave_in_the_parts_that_a_queue_of_each_length_holds_beside_the_plan_s_writes() {
    let rows: [(u32, [usize; 8], Option<u32>); 6] = [
        (70, [4; 8], Some(16)),
        (69, [4, 4, 4, 4, 4, 4, 4, 3], Some(16)),
        (64, [4, 4, 4, 4, 4, 4, 2, 1], Some(16)),
        (40, [2, 1, 1, 1, 1, 1, 1, 1], Some(16)),
        (38, [1; 8], None),
        (21, [1; 8], None),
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
        let held = shares.map_or(commands, |shares| shares.reads + shares.writes + 5);
        assert_eq!(held, commands, "{entries}: the shares are the queue");
    }
}

#[test]
fn a_read_goes_in_the_parts_that_stand_free_and_with_none_free_it_is_refused() {
    for (writes, last) in [
        (45, parts(&[176, 176, 160])),
        (46, parts(&[256; 2])),
        (47, parts(&[512])),
        (48, Err(RefusalReason::QueueFull)),
    ] {
        let order = format!("{}r", "w".repeat(writes));
        let taken = laid(&format!("free-{writes}"), 64, &order);
        assert_eq!(taken.last(), Some(&last), "{writes} writes out");
    }
}

#[test]
fn a_queue_of_256_entries_or_more_sends_each_command_of_a_full_table_in_four_parts() {
    let table = format!("{}{}j", "r".repeat(8), "w".repeat(39));
    let mut whole = vec![parts(&[128; 4]); 47];
    whole.push(parts(&[512; 4]));
    for entries in [256, 1024] {
        assert_eq!(laid(&format!("whole-{entries}"), entries, &table), whole);
        let commands = entries - super::limits::completion_cap(entries);
        assert_eq!(AttachShape::shares(DeviceKind::Hdd, commands), None);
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
