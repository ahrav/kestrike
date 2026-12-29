//! The scripted namespace has 512-byte sectors and a transfer of 131,072 bytes, so one part carries 256 sectors
//! and a write of four transfers has four parts.

use std::ptr::NonNull;

use super::super::disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, RefusalReason, SubmitRefusal,
};
use super::super::geometry::DeviceRange;
use super::super::status::{Classification, ControllerEvent, DeviceStatus};
use super::disk::SpdkDisk;
use super::disk_tests::{SCRIPT, Scripted, limits};

const TRANSFER: u32 = 131_072;
const SECTORS: u32 = 256;
/// Media and data integrity error, Write Fault.
const WRITE_FAULT: u16 = (2 << 9) | (0x80 << 1);
const TOKEN: CommandToken = CommandToken::from_raw(7);

fn backing() -> Vec<u8> {
    vec![0; 5 * TRANSFER as usize]
}

fn memory(bytes: &mut [u8], len: u32) -> DmaRange {
    DmaRange::new(NonNull::from(bytes).cast::<u8>(), 0, len)
}

fn hdd(name: &str, depth: u32, bytes: &mut [u8]) -> SpdkDisk<'static, Scripted> {
    SCRIPT.take();
    let address = format!("scripted:long-{name}");
    let mut disk = SpdkDisk::<Scripted>::scripted_hdd(&address, limits(depth), 1, 0);
    disk.mark_verified(memory(bytes, 4096));
    disk
}

/// Runs one pick in which the native layer ends at most `ends` commands.
fn pick(disk: &mut SpdkDisk<'_, Scripted>, ends: usize) -> Vec<Completion> {
    SCRIPT.with_borrow_mut(|script| script.finished.push_back(ends));
    let mut out = Vec::with_capacity(8);
    disk.pick_completions(&mut CompletionSink::new(&mut out, 8));
    out
}

fn writes(from: usize) -> Vec<(u64, u32, usize, usize, i32)> {
    SCRIPT.with_borrow(|script| {
        (script.submits[from..].iter())
            .map(|sent| {
                assert!(sent.write, "premise: a long write issues writes alone");
                (sent.lba, sent.count, sent.payload, sent.qpair, sent.rc)
            })
            .collect()
    })
}

fn long(start: u64, parts: u32, bytes: &mut [u8]) -> (DeviceRange, DmaRange) {
    let len = parts * TRANSFER;
    (DeviceRange::new(start, len).unwrap(), memory(bytes, len))
}

fn submit(
    disk: &mut SpdkDisk<'_, Scripted>,
    (device, memory): (DeviceRange, DmaRange),
) -> Result<(), SubmitRefusal> {
    // SAFETY: `memory` lies in the test's allocation, which outlives the driver, and the scripted native layer
    // keeps its address without touching its bytes.
    unsafe { disk.submit_write(TOKEN, device, memory) }
}

fn reason(answer: Result<(), SubmitRefusal>) -> Result<(), RefusalReason> {
    answer.map_err(|refusal| refusal.reason)
}

#[test]
fn a_write_of_four_transfers_goes_out_as_four_parts_in_address_order_and_ends_once_behind_the_last()
{
    let mut bytes = backing();
    let base = bytes.as_ptr().addr();
    let mut disk = hdd("whole", 8, &mut bytes);
    assert_eq!(disk.long_write(), 4 * TRANSFER);
    let command = long(8 * u64::from(TRANSFER), 4, &mut bytes);
    assert_eq!(submit(&mut disk, command), Ok(()));
    let sent = writes(0);
    let qpair = sent[0].3;
    let expected: Vec<_> = (0..4u32)
        .map(|part| {
            let lba = u64::from((8 + part) * SECTORS);
            (lba, SECTORS, base + (part * TRANSFER) as usize, qpair, 0)
        })
        .collect();
    assert_eq!(sent, expected, "one native write a part, on one qpair");
    for ended in 1..4 {
        assert_eq!(pick(&mut disk, 1), [], "{ended} of four parts ended");
    }
    let done = pick(&mut disk, 1);
    assert_eq!(done.len(), 1, "one completion behind the fourth part");
    assert_eq!(done[0].token, TOKEN);
    assert_eq!(
        done[0].status.classify(4 * TRANSFER),
        Classification::Success
    );
    assert_eq!(pick(&mut disk, 1), [], "the command ended once");
    assert_eq!(
        submit(&mut disk, command),
        Ok(()),
        "the token is free again"
    );
}

#[test]
fn a_part_that_posts_an_error_fails_the_command_only_once_every_part_has_ended() {
    let mut bytes = backing();
    let mut disk = hdd("posted", 8, &mut bytes);
    let command = long(0, 4, &mut bytes);
    assert_eq!(submit(&mut disk, command), Ok(()));
    SCRIPT.with_borrow_mut(|script| script.status.extend([0, WRITE_FAULT, 0, 0]));
    assert_eq!(pick(&mut disk, 2), [], "the failed part ended, two are out");
    assert_eq!(pick(&mut disk, 1), [], "one part is out");
    let done = pick(&mut disk, 1);
    let failed = Completion {
        token: TOKEN,
        status: DeviceStatus::Nvme(WRITE_FAULT),
    };
    assert_eq!(done, [failed], "the failed part's own status");
}

#[test]
fn a_part_refused_behind_a_taken_part_ends_the_command_unsent_once_the_taken_part_has_ended() {
    let mut bytes = backing();
    let mut disk = hdd("unsent", 8, &mut bytes);
    let command = long(0, 4, &mut bytes);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.extend([0, -libc::ENOMEM]));
    assert_eq!(
        submit(&mut disk, command),
        Ok(()),
        "the first part is taken"
    );
    let results: Vec<i32> = writes(0).iter().map(|sent| sent.4).collect();
    assert_eq!(results, [0, -libc::ENOMEM], "two native writes in all");
    assert!(
        !disk.lost(),
        "premise: the refusal leaves the driver running"
    );
    let done = pick(&mut disk, 1);
    let unsent = Completion {
        token: TOKEN,
        status: DeviceStatus::Unsent,
    };
    assert_eq!(done, [unsent]);
    assert_eq!(
        done[0].status.classify(4 * TRANSFER),
        Classification::Failed
    );
    assert_eq!(pick(&mut disk, 1), []);
}

#[test]
fn a_refused_first_part_refuses_the_command_and_a_full_queue_refuses_it_with_no_native_write() {
    let mut bytes = backing();
    let mut disk = hdd("first", 8, &mut bytes);
    let command = long(0, 4, &mut bytes);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    let full = Err(RefusalReason::QueueFull);
    assert_eq!(reason(submit(&mut disk, command)), full);
    assert_eq!(writes(0).len(), 1, "one native write, the refused first");
    assert_eq!(
        pick(&mut disk, 8),
        [],
        "a refused command has no completion"
    );
    drop(disk);

    let mut disk = hdd("full", 4, &mut bytes);
    let page = (DeviceRange::new(0, 4096).unwrap(), memory(&mut bytes, 4096));
    // SAFETY: as in `submit`.
    let single = unsafe { disk.submit_write(CommandToken::from_raw(1), page.0, page.1) };
    assert_eq!(single, Ok(()));
    let sent = writes(0).len();
    assert_eq!(
        reason(submit(&mut disk, command)),
        full,
        "three free records"
    );
    assert_eq!(writes(sent), [], "a command with no room sends no part");
    assert_eq!(pick(&mut disk, 1).len(), 1, "premise: the single one ended");
    assert_eq!(submit(&mut disk, command), Ok(()));
}

#[test]
fn a_controller_that_fails_between_two_parts_never_ends_the_command_whole() {
    let mut bytes = backing();
    let mut disk = hdd("reset", 8, &mut bytes);
    let command = long(0, 2, &mut bytes);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.extend([0, -libc::ENXIO]));
    assert_eq!(
        submit(&mut disk, command),
        Ok(()),
        "the first part is taken"
    );
    assert!(disk.lost());
    assert_eq!(disk.controller_event(), Some(ControllerEvent::Reset));
    let delivered: Vec<Completion> = (0..3).flat_map(|_| pick(&mut disk, 8)).collect();
    assert_eq!(delivered, [], "a gone driver certifies no terminal");
    let gone = Err(RefusalReason::DeviceGone);
    assert_eq!(reason(submit(&mut disk, command)), gone);
}

#[test]
fn only_an_hdd_namespace_with_no_boundary_and_four_records_takes_a_write_above_one_transfer() {
    let mut bytes = backing();
    let invalid = Err(RefusalReason::InvalidRange);
    let mut disk = hdd("bounds", 8, &mut bytes);
    let five = long(0, 5, &mut bytes);
    assert_eq!(reason(submit(&mut disk, five)), invalid);
    let two = long(0, 2, &mut bytes);
    // SAFETY: as in `submit`.
    let read = unsafe { disk.submit_read(TOKEN, two.0, two.1) };
    assert_eq!(reason(read), invalid, "a read keeps one transfer");
    assert_eq!(writes(0), [], "a refused range reaches no native call");
    drop(disk);

    SCRIPT.take();
    let mut ebs = SpdkDisk::<Scripted>::scripted("scripted:long-ebs", limits(8));
    ebs.mark_verified(memory(&mut bytes, 4096));
    assert_eq!(ebs.long_write(), TRANSFER);
    assert_eq!(reason(submit(&mut ebs, two)), invalid);
    drop(ebs);

    SCRIPT.take();
    let address = "scripted:long-boundary";
    let mut bounded = SpdkDisk::<Scripted>::scripted_hdd(address, limits(8), 1, 256);
    bounded.mark_verified(memory(&mut bytes, 4096));
    assert_eq!(bounded.long_write(), TRANSFER, "a boundary of 256 sectors");
    assert_eq!(reason(submit(&mut bounded, two)), invalid);
    drop(bounded);

    let shallow = hdd("shallow", 3, &mut bytes);
    assert_eq!(shallow.long_write(), TRANSFER, "three records, four parts");
}
