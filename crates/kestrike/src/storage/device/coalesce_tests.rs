//! Cases of the read coalescer over the simulated device in `Direct` mode, which moves real bytes between the media and a command's memory.
//! The oracles are the test's own: the patterns it wrote to the media and to its buffers, the device's count of the reads it accepted, and the tokens and statuses each pick delivers.

use std::time::Duration;

use super::coalesce::Coalesce;
use super::sim::{Fault, Mode, QuiesceMode, SimConfig, SimControl, SimDisk, sim};
use super::sim_tests::{LEN, arena, block, config, token};
use super::{
    Buffer, Completion, CompletionSink, DeviceRange, DeviceStatus, Disk, Operation, PoolKind,
    QuiesceStatus, RefusalReason, SubmitRefusal,
};

const UNIT: usize = LEN as usize;

/// The success status of a whole read or write of one block.
const WHOLE: DeviceStatus = DeviceStatus::Kernel(LEN as i32);

/// A block of bytes that differ along the block and between seeds, so a copy from another offset or another block shows.
fn pattern(seed: u8) -> [u8; UNIT] {
    std::array::from_fn(|at| (at as u8).wrapping_mul(31).wrapping_add(seed))
}

/// A coalescer over a device of `depth` commands whose first eight blocks hold `pattern(block)`.
fn coalescer(seed: u64, depth: u32) -> (Coalesce<SimDisk>, SimControl) {
    let (disk, control) = sim(SimConfig {
        queue_depth: depth,
        ..config(seed, Mode::Direct)
    });
    for index in 0..8 {
        control.write_device(index * UNIT, &pattern(index as u8));
    }
    (Coalesce::new(disk), control)
}

fn read(
    disk: &mut Coalesce<SimDisk>,
    raw: u64,
    device: DeviceRange,
    buffer: &Buffer<'_>,
) -> Result<(), SubmitRefusal> {
    let memory = buffer.range(device.byte_len()).unwrap();
    // SAFETY: the test holds `buffer`, forms no view of it and keeps the arena mapped until the command's completion is picked or a quiesce returned `Stopped`.
    unsafe { disk.submit_read(token(raw), device, memory) }
}

fn write(
    disk: &mut Coalesce<SimDisk>,
    raw: u64,
    device: DeviceRange,
    buffer: &Buffer<'_>,
) -> Result<(), SubmitRefusal> {
    let memory = buffer.range(device.byte_len()).unwrap();
    // SAFETY: as for `read`.
    unsafe { disk.submit_write(token(raw), device, memory) }
}

/// The completions one pick delivers into a sink of `capacity`.
fn pick(disk: &mut Coalesce<SimDisk>, capacity: usize) -> Vec<Completion> {
    let mut out = Vec::with_capacity(capacity);
    disk.pick_completions(&mut CompletionSink::new(&mut out, capacity));
    out
}

fn done(raw: u64, status: DeviceStatus) -> Completion {
    Completion {
        token: token(raw),
        status,
    }
}

/// Two reads of one range while the first is outstanding reach the device as one command; both end with its status and both buffers hold the media's bytes. A coalescer that submitted both would count two reads, and one that reported the follower without the copy would leave the follower's fill in its buffer.
#[test]
fn a_read_of_a_range_being_read_takes_no_command_and_ends_with_its_leaders_status_and_bytes() {
    let arena = arena();
    let (mut disk, control) = coalescer(1, 8);
    let mut first = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut second = arena.acquire(PoolKind::ReadResponse).unwrap();
    first.bytes_mut().fill(0x11);
    second.bytes_mut().fill(0x22);
    assert_eq!(read(&mut disk, 1, block(3), &first), Ok(()));
    assert_eq!(read(&mut disk, 2, block(3), &second), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        1,
        "{}",
        control.describe()
    );
    assert_eq!(disk.followed(), 1);
    assert!(
        pick(&mut disk, 4).is_empty(),
        "nothing ends before the device reports"
    );
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(1, WHOLE), done(2, WHOLE)]);
    assert_eq!(first.bytes(), pattern(3));
    assert_eq!(second.bytes(), pattern(3));
    assert!(pick(&mut disk, 4).is_empty(), "each token is reported once");
    drop((first, second));
    assert!(arena.release().is_ok());
}

/// A read follows a leader of exactly its range and only until the driver reports that leader: a read of another block, and a read of the same block after its leader's completion was picked, each take a command of their own and read their own bytes.
#[test]
fn a_read_follows_no_leader_of_another_range_and_none_the_driver_reported() {
    let arena = arena();
    let (mut disk, control) = coalescer(2, 8);
    let buffers: Vec<_> = (0..4)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    assert_eq!(read(&mut disk, 1, block(0), &buffers[0]), Ok(()));
    assert_eq!(read(&mut disk, 2, block(1), &buffers[1]), Ok(()));
    // A range that starts where the leader's starts and is shorter is another range.
    let head = DeviceRange::new(0, LEN / 2).unwrap();
    assert_eq!(read(&mut disk, 3, head, &buffers[2]), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        3,
        "{}",
        control.describe()
    );
    assert_eq!(disk.followed(), 0);
    control.tick(8);
    let mut ended = pick(&mut disk, 4);
    ended.sort_by_key(|completion| completion.token.raw());
    let half = DeviceStatus::Kernel((LEN / 2) as i32);
    assert_eq!(ended, [done(1, WHOLE), done(2, WHOLE), done(3, half)]);
    assert_eq!(buffers[1].bytes(), pattern(1));
    // The media changes after the first read of block 0 ended; a read that followed that ended leader would hold the old bytes.
    control.write_device(0, &pattern(9));
    assert_eq!(read(&mut disk, 4, block(0), &buffers[3]), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        4,
        "{}",
        control.describe()
    );
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(4, WHOLE)]);
    assert_eq!(buffers[0].bytes(), pattern(0));
    assert_eq!(buffers[3].bytes(), pattern(9));
    drop(buffers);
    assert!(arena.release().is_ok());
}

/// A write closes the leaders whose ranges it overlaps to later reads, and no other leader. The leader of block 0 has moved its bytes when a write of block 0 is submitted, executed and acknowledged; a read of block 0 submitted after that acknowledgement takes its own command and holds the written bytes, where a read that followed the leader would hold the bytes from before the write. The read that joined before the write keeps its leader. A write that covers one unit inside a leader's range closes it too, and a write of the unit behind a leader's range leaves it open.
#[test]
fn a_write_closes_the_leaders_it_overlaps_to_later_reads_and_no_other() {
    let arena = arena();
    let (mut disk, control) = coalescer(3, 8);
    let reads: Vec<_> = (0..7)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    let mut writes: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    writes[0].bytes_mut().copy_from_slice(&pattern(100));
    assert_eq!(read(&mut disk, 1, block(0), &reads[0]), Ok(()));
    assert_eq!(read(&mut disk, 2, block(0), &reads[1]), Ok(()));
    control.execute(token(1));
    assert_eq!(write(&mut disk, 3, block(0), &writes[0]), Ok(()));
    control.execute(token(3));
    control.post(token(3));
    assert_eq!(pick(&mut disk, 4), [done(3, WHOLE)]);
    assert_eq!(read(&mut disk, 4, block(0), &reads[2]), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        2,
        "{}",
        control.describe()
    );
    assert_eq!(disk.followed(), 1);
    control.tick(8);
    let mut ended = pick(&mut disk, 4);
    ended.sort_by_key(|completion| completion.token.raw());
    assert_eq!(ended, [done(1, WHOLE), done(2, WHOLE), done(4, WHOLE)]);
    assert_eq!(reads[0].bytes(), pattern(0));
    assert_eq!(reads[1].bytes(), pattern(0));
    assert_eq!(reads[2].bytes(), pattern(100));

    // One unit at the end of block 4's range closes its leader; one unit behind block 5's range leaves that leader open.
    let unit = |start: u64| DeviceRange::new(start, 4096).unwrap();
    assert_eq!(read(&mut disk, 5, block(4), &reads[3]), Ok(()));
    assert_eq!(read(&mut disk, 6, block(5), &reads[4]), Ok(()));
    let inside = unit(block(4).end() - 4096);
    let behind = unit(block(5).end());
    assert_eq!(write(&mut disk, 7, inside, &writes[1]), Ok(()));
    assert_eq!(write(&mut disk, 8, behind, &writes[2]), Ok(()));
    assert_eq!(read(&mut disk, 9, block(4), &reads[5]), Ok(()));
    assert_eq!(read(&mut disk, 10, block(5), &reads[6]), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        5,
        "{}",
        control.describe()
    );
    assert_eq!(disk.followed(), 2);
    control.tick(8);
    assert_eq!(pick(&mut disk, 8).len(), 6, "{}", control.describe());
    assert_eq!(reads[6].bytes(), pattern(5));
    drop((reads, writes));
    assert!(arena.release().is_ok());
}

/// A follower ends with its leader's failure status, as the device produced it, and not with a success of its own.
#[test]
fn a_follower_ends_with_the_failure_of_its_leader() {
    let arena = arena();
    let (mut disk, control) = coalescer(4, 8);
    let first = arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert_eq!(read(&mut disk, 1, block(2), &first), Ok(()));
    assert_eq!(read(&mut disk, 2, block(2), &second), Ok(()));
    let failed = DeviceStatus::Kernel(-5);
    control.fault(token(1), Fault::Status(failed));
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(1, failed), done(2, failed)]);
    drop((first, second));
    assert!(arena.release().is_ok());
}

/// A sink with room for one completion gets a leader first and each of its two followers at a later pick, in the order they joined, and a read of the range submitted once the driver reported the leader takes its own command although the followers' completions still wait.
#[test]
fn a_sink_too_small_for_a_leader_and_its_followers_gets_the_rest_at_later_picks() {
    let arena = arena();
    let (mut disk, control) = coalescer(5, 8);
    let buffers: Vec<_> = (0..4)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    assert_eq!(read(&mut disk, 1, block(6), &buffers[0]), Ok(()));
    assert_eq!(read(&mut disk, 3, block(6), &buffers[1]), Ok(()));
    assert_eq!(read(&mut disk, 2, block(6), &buffers[2]), Ok(()));
    control.tick(8);
    assert_eq!(pick(&mut disk, 1), [done(1, WHOLE)]);
    assert_eq!(read(&mut disk, 4, block(6), &buffers[3]), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        2,
        "{}",
        control.describe()
    );
    control.tick(8);
    assert_eq!(pick(&mut disk, 1), [done(3, WHOLE)]);
    assert_eq!(pick(&mut disk, 4), [done(2, WHOLE), done(4, WHOLE)]);
    for buffer in &buffers {
        assert_eq!(buffer.bytes(), pattern(6));
    }
    drop(buffers);
    assert!(arena.release().is_ok());
}

/// Leaders and followers together fill the queue depth and no more. With a depth of two, a leader and its follower are the two tokens: a third read of their block and a read of another block are each refused `QueueFull`, although the device holds one command. A follower whose completion waits for a sink still counts, so one more read is accepted behind it and the next refused, and once the sink took it a read of the block being read follows again.
#[test]
fn leaders_and_followers_together_fill_the_queue_depth_and_no_more() {
    let arena = arena();
    let (mut disk, control) = coalescer(6, 2);
    let buffers: Vec<_> = (0..7)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    let full = Err(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    assert_eq!(read(&mut disk, 1, block(0), &buffers[0]), Ok(()));
    assert_eq!(read(&mut disk, 2, block(0), &buffers[1]), Ok(()));
    assert_eq!(read(&mut disk, 3, block(0), &buffers[2]), full);
    assert_eq!(read(&mut disk, 4, block(1), &buffers[3]), full);
    assert_eq!(
        control.accepted(Operation::Read),
        1,
        "{}",
        control.describe()
    );
    assert_eq!(disk.followed(), 1);
    control.tick(8);
    assert_eq!(pick(&mut disk, 1), [done(1, WHOLE)]);
    assert_eq!(read(&mut disk, 5, block(1), &buffers[4]), Ok(()));
    assert_eq!(read(&mut disk, 6, block(1), &buffers[5]), full);
    assert_eq!(pick(&mut disk, 4), [done(2, WHOLE)]);
    assert_eq!(read(&mut disk, 7, block(1), &buffers[6]), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        2,
        "{}",
        control.describe()
    );
    assert_eq!(disk.followed(), 2);
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(5, WHOLE), done(7, WHOLE)]);
    assert_eq!(buffers[1].bytes(), pattern(0));
    assert_eq!(buffers[6].bytes(), pattern(1));
    drop(buffers);
    assert!(arena.release().is_ok());
}

/// The coalescer over the simulated device meets the contract every `Disk` meets. The contract's probe of the queue depth submits that many reads of one block and expects the next refused `QueueFull`, so every read of the probe but the first follows, and each follower's buffer is checked against the block.
#[test]
fn the_coalescer_over_the_simulated_device_meets_the_disk_contract() {
    let arena = arena();
    let (mut disk, control) = coalescer(37, 8);
    control.set_quiesce(QuiesceMode::Reset);
    // SAFETY: the simulated device reaches the buffers only on this thread inside driver and control calls, so an unwind leaves no access in flight.
    unsafe {
        super::disk_contract::meets_the_disk_contract(&mut disk, &arena, Duration::ZERO, || {
            control.tick(u32::MAX);
        });
    }
    assert_eq!(disk.followed(), 7);
    assert!(arena.release().is_ok());
}
/// A read the driver refuses is no leader. A second read of a range past the device's end gets the driver's refusal as the first did, where a follower of the refused read would be accepted and wait for a completion that never comes.
#[test]
fn a_read_the_driver_refuses_leads_no_later_read() {
    let arena = arena();
    let (mut disk, control) = coalescer(8, 8);
    let first = arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = arena.acquire(PoolKind::ReadResponse).unwrap();
    let beyond = DeviceRange::new(1 << 20, LEN).unwrap();
    let invalid = Err(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    assert_eq!(read(&mut disk, 1, beyond, &first), invalid);
    assert_eq!(read(&mut disk, 2, beyond, &second), invalid);
    assert_eq!(disk.followed(), 0);
    assert_eq!(
        control.accepted(Operation::Read),
        0,
        "{}",
        control.describe()
    );
    assert!(pick(&mut disk, 4).is_empty());
    drop((first, second));
    assert!(arena.release().is_ok());
}

/// A read whose memory is shorter than its device range follows no leader. It goes to the driver, whose refusal comes back, where a follower would be accepted and would take as many of its leader's bytes as its own range names.
#[test]
fn a_read_whose_memory_is_shorter_than_its_range_follows_no_leader() {
    let arena = arena();
    let (mut disk, control) = coalescer(9, 8);
    let first = arena.acquire(PoolKind::ReadResponse).unwrap();
    let second = arena.acquire(PoolKind::ReadResponse).unwrap();
    assert_eq!(read(&mut disk, 1, block(0), &first), Ok(()));
    let short = second.range(LEN / 2).unwrap();
    // SAFETY: as for `read`.
    let refused = unsafe { disk.submit_read(token(2), block(0), short) };
    let invalid = Err(SubmitRefusal {
        reason: RefusalReason::InvalidRange,
        code: None,
    });
    assert_eq!(refused, invalid);
    assert_eq!(disk.followed(), 0);
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(1, WHOLE)]);
    drop((first, second));
    assert!(arena.release().is_ok());
}

/// A proven stop ends every command unreported: the completion of a follower that waited for a sink, a leader the device still held and that leader's follower. No leader and no count of outstanding tokens outlives the stop: with the depth of three taken at the stop, a later read of either block gets the stopped driver's refusal, where a leader left behind would accept it and a count left behind would refuse it `QueueFull`.
#[test]
fn a_proven_stop_ends_followers_and_queued_completions_unreported() {
    let arena = arena();
    let (mut disk, control) = coalescer(7, 3);
    let buffers: Vec<_> = (0..6)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    assert_eq!(read(&mut disk, 1, block(0), &buffers[0]), Ok(()));
    assert_eq!(read(&mut disk, 2, block(0), &buffers[1]), Ok(()));
    control.tick(8);
    assert_eq!(pick(&mut disk, 1), [done(1, WHOLE)]);
    assert_eq!(read(&mut disk, 3, block(1), &buffers[2]), Ok(()));
    assert_eq!(read(&mut disk, 4, block(1), &buffers[3]), Ok(()));
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(
        disk.quiesce(),
        QuiesceStatus::Stopped,
        "{}",
        control.describe()
    );
    assert!(pick(&mut disk, 8).is_empty(), "{}", control.describe());
    let gone = Err(SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    });
    assert_eq!(read(&mut disk, 5, block(0), &buffers[4]), gone);
    assert_eq!(read(&mut disk, 6, block(1), &buffers[5]), gone);
    assert_eq!(disk.followed(), 2);
    drop(buffers);
    assert!(arena.release().is_ok());
}
