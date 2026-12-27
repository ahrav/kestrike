//! Cases of the RAM tier over the simulated device in `Direct` mode, which moves real bytes between the media and a command's memory.
//! The oracles are the test's own: the patterns it wrote to the media and to its buffers, the device's count of the reads it accepted, and the tokens and statuses each pick delivers.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::Duration;

use super::super::ledger::EngineBudget;
use super::loss_pairing::{self, Subject};
use super::read_tier::{ReadTier, ReadTierConfig, ReadTierCounts, ReadTierError};
use super::sim::{
    Fault, Mode, QuiesceMode, SimConfig, SimControl, SimDisk, StatusForm, Unwind, sim,
};
use super::sim_tests::{LEN, arena, block, config, token};
use super::{
    Buffer, Completion, CompletionSink, DeviceRange, DeviceStatus, Disk, Operation, PoolKind,
    QuiesceStatus, RefusalReason, SubmitRefusal,
};

const UNIT: usize = LEN as usize;

/// The success status of a whole read or write of one block.
const WHOLE: DeviceStatus = DeviceStatus::Kernel(LEN as i32);

/// A block is four 4 KiB units, so under this interval a block is kept when it is asked for again within four asked reads.
const GAP: u64 = 16;

/// A block of bytes that differ along the block and between seeds, so a copy from another offset or another block shows.
fn pattern(seed: u8) -> [u8; UNIT] {
    std::array::from_fn(|at| (at as u8).wrapping_mul(31).wrapping_add(seed))
}

/// A table of `sets` sets over the device's first seven blocks, each entry one block long.
fn table(sets: usize, gap: u64) -> ReadTierConfig {
    ReadTierConfig {
        area_start: 0,
        area_end: 7 * u64::from(LEN),
        sets,
        entry_len: LEN,
        gap,
    }
}

/// A tier of `table` over a device of `depth` commands whose first eight blocks hold `pattern(block)`.
fn tier(seed: u64, depth: u32, table: ReadTierConfig) -> (ReadTier<SimDisk>, SimControl) {
    let (disk, control) = sim(SimConfig {
        queue_depth: depth,
        ..config(seed, Mode::Direct)
    });
    for index in 0..8 {
        control.write_device(index * UNIT, &pattern(index as u8));
    }
    let built = ReadTier::new(disk, table, &mut EngineBudget::new(usize::MAX));
    (built.map_err(|(_, refusal)| refusal).unwrap(), control)
}

fn read(
    disk: &mut ReadTier<SimDisk>,
    raw: u64,
    device: DeviceRange,
    buffer: &Buffer<'_>,
) -> Result<(), SubmitRefusal> {
    let memory = buffer.range(device.byte_len()).unwrap();
    // SAFETY: the test holds `buffer`, forms no view of it and keeps the arena mapped until the command's completion is picked or a quiesce returned `Stopped`.
    unsafe { disk.submit_read(token(raw), device, memory) }
}

fn write(
    disk: &mut ReadTier<SimDisk>,
    raw: u64,
    device: DeviceRange,
    buffer: &Buffer<'_>,
) -> Result<(), SubmitRefusal> {
    let memory = buffer.range(device.byte_len()).unwrap();
    // SAFETY: as for `read`.
    unsafe { disk.submit_write(token(raw), device, memory) }
}

/// The completions one pick delivers into a sink of `capacity`.
fn pick(disk: &mut ReadTier<SimDisk>, capacity: usize) -> Vec<Completion> {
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

/// Reads `device` through the device and picks its completion: the read is submitted, the device moves, and one pick delivers it whole.
fn through(
    disk: &mut ReadTier<SimDisk>,
    control: &SimControl,
    raw: u64,
    device: DeviceRange,
    buffer: &Buffer<'_>,
) {
    let before = control.accepted(Operation::Read);
    assert_eq!(read(disk, raw, device, buffer), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        before + 1,
        "read {raw} reaches the device\n{}",
        control.describe()
    );
    control.tick(8);
    assert_eq!(pick(disk, 4), [done(raw, WHOLE)]);
}

/// A block asked for twice within its interval reaches the device both times, and its third read takes no command: it ends at the next pick, with no device step between, with the status of the read that was kept and the media's bytes. A tier that kept a block at its first read would count one device read at the second, and one that answered without the copy would leave the third buffer's fill in place.
#[test]
fn a_range_asked_for_twice_inside_its_interval_is_kept_and_its_next_read_takes_no_command() {
    let arena = arena();
    let (mut disk, control) = tier(1, 8, table(2, GAP));
    let mut buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    for buffer in &mut buffers {
        buffer.bytes_mut().fill(0x11);
    }
    through(&mut disk, &control, 1, block(3), &buffers[0]);
    through(&mut disk, &control, 2, block(3), &buffers[1]);
    assert_eq!(read(&mut disk, 3, block(3), &buffers[2]), Ok(()));
    assert_eq!(
        control.accepted(Operation::Read),
        2,
        "{}",
        control.describe()
    );
    assert_eq!(pick(&mut disk, 4), [done(3, WHOLE)]);
    assert_eq!(buffers[2].bytes(), pattern(3));
    let counts = ReadTierCounts {
        asked: 3,
        answered: 1,
        kept: 1,
        dropped: 0,
    };
    assert_eq!(disk.counts(), counts);
    assert!(pick(&mut disk, 4).is_empty(), "each token is reported once");
    drop(buffers);
    assert!(arena.release().is_ok());
}

/// Block 0 is asked for a second time six asked reads after its first. Under an interval of four asked reads a block the second read is not kept and the third reaches the device; under one of sixteen the second is kept and the third takes no command. A tier that kept every range at its second read would answer the third under both.
#[test]
fn a_range_asked_for_again_outside_its_interval_is_not_kept() {
    for (gap, third_reaches_the_device) in [(GAP, true), (4 * GAP, false)] {
        let arena = arena();
        let (mut disk, control) = tier(2, 8, table(2, gap));
        let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        through(&mut disk, &control, 1, block(0), &buffer);
        through(&mut disk, &control, 2, block(1), &buffer);
        through(&mut disk, &control, 3, block(1), &buffer);
        for raw in 4..=6 {
            assert_eq!(read(&mut disk, raw, block(1), &buffer), Ok(()));
            assert_eq!(pick(&mut disk, 4), [done(raw, WHOLE)]);
        }
        assert_eq!(control.accepted(Operation::Read), 3, "gap {gap}");
        through(&mut disk, &control, 7, block(0), &buffer);
        buffer.bytes_mut().fill(0x11);
        assert_eq!(read(&mut disk, 8, block(0), &buffer), Ok(()));
        let reached = control.accepted(Operation::Read) == 5;
        assert_eq!(reached, third_reaches_the_device, "gap {gap}");
        control.tick(8);
        assert_eq!(pick(&mut disk, 4), [done(8, WHOLE)]);
        assert_eq!(buffer.bytes(), pattern(0));
        drop(buffer);
        assert!(arena.release().is_ok());
    }
}

/// A write through the tier drops each entry it overlaps, whole, by the entry's last unit alone, or from a start below the entry's, and no other: the next read of each written block reaches the device and holds the written bytes, and a kept block no write touches still takes no command. A tier that kept an entry would answer with the bytes read ahead of the write, one that dropped by equal ranges or looked no further than the write's own start would miss the two partial writes, and one that emptied the table would send the untouched block to the device.
#[test]
fn a_write_drops_the_entries_it_overlaps_and_no_other() {
    let arena = arena();
    let (mut disk, control) = tier(3, 8, table(64, GAP));
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut sources: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    for (raw, index) in [(1, 2), (3, 4), (5, 6), (7, 3)] {
        through(&mut disk, &control, raw, block(index), &buffer);
        through(&mut disk, &control, raw + 1, block(index), &buffer);
    }
    let written = pattern(9);
    for source in &mut sources {
        source.bytes_mut().copy_from_slice(&written);
    }
    assert_eq!(write(&mut disk, 9, block(2), &sources[0]), Ok(()));
    // The last 4 KiB unit of block 4 takes the first unit of its source.
    let tail = DeviceRange::new(4 * u64::from(LEN) + 3 * 4096, 4096).unwrap();
    assert_eq!(write(&mut disk, 10, tail, &sources[1]), Ok(()));
    // The last unit of block 5 and the first of block 6 take the first two units of their source.
    let across = DeviceRange::new(5 * u64::from(LEN) + 3 * 4096, 8192).unwrap();
    assert_eq!(write(&mut disk, 11, across, &sources[2]), Ok(()));
    control.tick(8);
    let mut ended = pick(&mut disk, 4);
    ended.sort_by_key(|completion| completion.token.raw());
    let parts = [DeviceStatus::Kernel(4096), DeviceStatus::Kernel(8192)];
    assert_eq!(
        ended,
        [done(9, WHOLE), done(10, parts[0]), done(11, parts[1])]
    );
    assert_eq!(disk.counts().dropped, 3);
    buffer.bytes_mut().fill(0x11);
    through(&mut disk, &control, 12, block(2), &buffer);
    assert_eq!(buffer.bytes(), written);
    through(&mut disk, &control, 13, block(4), &buffer);
    let mut patched = pattern(4);
    patched[3 * 4096..].copy_from_slice(&written[..4096]);
    assert_eq!(buffer.bytes(), patched);
    through(&mut disk, &control, 14, block(6), &buffer);
    let mut patched = pattern(6);
    patched[..4096].copy_from_slice(&written[4096..8192]);
    assert_eq!(buffer.bytes(), patched);
    buffer.bytes_mut().fill(0x11);
    let reads = control.accepted(Operation::Read);
    assert_eq!(read(&mut disk, 15, block(3), &buffer), Ok(()));
    assert_eq!(control.accepted(Operation::Read), reads);
    assert_eq!(pick(&mut disk, 4), [done(15, WHOLE)]);
    assert_eq!(buffer.bytes(), pattern(3));
    drop((buffer, sources));
    assert!(arena.release().is_ok());
}

/// A due read that a write of one unit of its block crosses is not kept, whichever was submitted first: the read after each pair reaches the device and holds the written unit. A tier that kept a read outstanding at the write's submit would answer with the bytes the device held ahead of the write, one that kept a read submitted under an outstanding write would answer the next read with no command, and one that compared whole ranges would do both.
#[test]
fn a_read_outstanding_with_a_write_of_its_range_is_not_kept() {
    let arena = arena();
    let (mut disk, control) = tier(4, 8, table(2, GAP));
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let scratch = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut source = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    // The last 4 KiB unit of block 1, which takes the first unit of the source.
    let last = DeviceRange::new(u64::from(LEN) + 3 * 4096, 4096).unwrap();
    let part = DeviceStatus::Kernel(4096);
    let patched = |seed: u8| {
        let mut bytes = pattern(1);
        bytes[3 * 4096..].copy_from_slice(&pattern(seed)[..4096]);
        bytes
    };
    let both = |disk: &mut ReadTier<SimDisk>, ended: [Completion; 2]| {
        control.tick(8);
        let mut picked = pick(disk, 4);
        picked.sort_by_key(|completion| completion.token.raw());
        assert_eq!(picked, ended);
    };
    through(&mut disk, &control, 1, block(1), &buffer);
    source.bytes_mut().copy_from_slice(&pattern(9));
    assert_eq!(read(&mut disk, 2, block(1), &scratch), Ok(()));
    assert_eq!(write(&mut disk, 3, last, &source), Ok(()));
    both(&mut disk, [done(2, WHOLE), done(3, part)]);
    buffer.bytes_mut().fill(0x11);
    through(&mut disk, &control, 4, block(1), &buffer);
    assert_eq!(buffer.bytes(), patched(9));
    assert_eq!(disk.counts().kept, 1, "the read behind the write is kept");
    source.bytes_mut().copy_from_slice(&pattern(10));
    assert_eq!(write(&mut disk, 5, last, &source), Ok(()));
    assert_eq!(read(&mut disk, 6, block(1), &scratch), Ok(()));
    both(&mut disk, [done(5, part), done(6, WHOLE)]);
    buffer.bytes_mut().fill(0x11);
    through(&mut disk, &control, 7, block(1), &buffer);
    assert_eq!(buffer.bytes(), patched(10));
    let counts = ReadTierCounts {
        asked: 5,
        answered: 0,
        kept: 2,
        dropped: 1,
    };
    assert_eq!(disk.counts(), counts);
    drop((buffer, scratch, source));
    assert!(arena.release().is_ok());
}

/// A command that ends with an error empties the table: the kept block's next read reaches the device, and the block is kept again once it is asked for twice. A status that deposes the holder closes the table for good: no later read is answered however often the block is asked for.
#[test]
fn a_failed_command_empties_the_table_and_a_deposing_status_closes_it() {
    let failed = DeviceStatus::Kernel(-5);
    // Generic status code 0x83, reservation conflict, in an NVMe status word.
    let deposed = DeviceStatus::Nvme(0x83 << 1);
    for (status, answers_again) in [(failed, true), (deposed, false)] {
        let arena = arena();
        let (mut disk, control) = tier(5, 8, table(2, GAP));
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        through(&mut disk, &control, 1, block(0), &buffer);
        through(&mut disk, &control, 2, block(0), &buffer);
        assert_eq!(read(&mut disk, 3, block(5), &buffer), Ok(()));
        control.fault(token(3), Fault::Status(status));
        control.tick(8);
        assert_eq!(pick(&mut disk, 4), [done(3, status)]);
        assert_eq!(disk.counts().dropped, 1);
        through(&mut disk, &control, 4, block(0), &buffer);
        through(&mut disk, &control, 5, block(0), &buffer);
        let reads = control.accepted(Operation::Read);
        assert_eq!(read(&mut disk, 6, block(0), &buffer), Ok(()));
        let answered = control.accepted(Operation::Read) == reads;
        assert_eq!(answered, answers_again, "{status:?}");
        control.tick(8);
        assert_eq!(pick(&mut disk, 4), [done(6, WHOLE)]);
        drop(buffer);
        assert!(arena.release().is_ok());
    }
}

/// Answered reads take places of the queue depth until a sink accepts their completions: with a depth of two and two answered reads unpicked, a third submit is refused `QueueFull` and reaches no device, and one delivered completion frees one place. A tier that counted device commands alone would accept the third.
#[test]
fn answered_reads_fill_the_queue_depth_and_no_more() {
    let arena = arena();
    let (mut disk, control) = tier(6, 2, table(2, GAP));
    let buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    through(&mut disk, &control, 1, block(0), &buffers[0]);
    through(&mut disk, &control, 2, block(0), &buffers[0]);
    assert_eq!(read(&mut disk, 3, block(0), &buffers[0]), Ok(()));
    assert_eq!(read(&mut disk, 4, block(0), &buffers[1]), Ok(()));
    let full = SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    };
    assert_eq!(read(&mut disk, 5, block(1), &buffers[2]), Err(full));
    assert_eq!(control.accepted(Operation::Read), 2);
    assert_eq!(pick(&mut disk, 1), [done(3, WHOLE)]);
    assert_eq!(read(&mut disk, 5, block(1), &buffers[2]), Ok(()));
    assert_eq!(read(&mut disk, 6, block(1), &buffers[0]), Err(full));
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(4, WHOLE), done(5, WHOLE)]);
    assert_eq!(buffers[1].bytes(), pattern(0));
    assert_eq!(buffers[2].bytes(), pattern(1));
    drop(buffers);
    assert!(arena.release().is_ok());
}

/// A proven stop empties the table and ends an answered read unreported: the stop drops the kept block, the pick behind it is empty, and a read of that block is the stopped driver's to refuse. A tier that kept its queue through the stop would report the answered read, and one that kept its table would hold bytes of a device it can no longer read.
#[test]
fn a_proven_stop_ends_an_answered_read_unreported_and_empties_the_table() {
    let arena = arena();
    let (mut disk, control) = tier(7, 8, table(2, GAP));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    through(&mut disk, &control, 1, block(0), &buffer);
    through(&mut disk, &control, 2, block(0), &buffer);
    assert_eq!(read(&mut disk, 3, block(0), &buffer), Ok(()));
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    assert_eq!(disk.counts().dropped, 1);
    assert!(pick(&mut disk, 4).is_empty());
    let refused = read(&mut disk, 4, block(0), &buffer).unwrap_err();
    assert_eq!(refused.reason, RefusalReason::DeviceGone);
    drop(buffer);
    assert!(arena.release().is_ok());
}

/// A read that ends where the area starts, one that starts where it ends, and one longer than an entry reach the device however often they are asked for, and a range that fits is kept beside each. A tier that kept by its interval alone would answer the third read of each.
#[test]
fn a_read_outside_the_area_or_longer_than_an_entry_is_never_kept() {
    let arena = arena();
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let counts = ReadTierCounts {
        asked: 3,
        answered: 1,
        kept: 1,
        dropped: 0,
    };
    // The area is blocks 2 to 6.
    let inner = ReadTierConfig {
        area_start: 2 * u64::from(LEN),
        ..table(2, 4 * GAP)
    };
    let (mut disk, control) = tier(8, 8, inner);
    for index in [1, 7, 2] {
        through(&mut disk, &control, 1, block(index), &buffer);
        through(&mut disk, &control, 2, block(index), &buffer);
    }
    through(&mut disk, &control, 3, block(1), &buffer);
    through(&mut disk, &control, 4, block(7), &buffer);
    assert_eq!(read(&mut disk, 5, block(2), &buffer), Ok(()));
    assert_eq!(control.accepted(Operation::Read), 8);
    assert_eq!(pick(&mut disk, 4), [done(5, WHOLE)]);
    assert_eq!(disk.counts(), counts);
    // A block is four times an entry of this table.
    let short = ReadTierConfig {
        entry_len: 4096,
        ..table(2, 4 * GAP)
    };
    let (mut disk, control) = tier(8, 8, short);
    for raw in 1..=3 {
        through(&mut disk, &control, raw, block(0), &buffer);
    }
    let unit = DeviceRange::new(0, 4096).unwrap();
    let whole = DeviceStatus::Kernel(4096);
    for raw in [11, 12] {
        assert_eq!(read(&mut disk, raw, unit, &buffer), Ok(()));
        control.tick(8);
        assert_eq!(pick(&mut disk, 4), [done(raw, whole)]);
    }
    buffer.bytes_mut().fill(0x11);
    assert_eq!(read(&mut disk, 13, unit, &buffer), Ok(()));
    assert_eq!(control.accepted(Operation::Read), 5);
    assert_eq!(pick(&mut disk, 4), [done(13, whole)]);
    assert_eq!(buffer.bytes()[..4096], pattern(0)[..4096]);
    assert!(buffer.bytes()[4096..].iter().all(|&byte| byte == 0x11));
    assert_eq!(disk.counts(), counts);
    drop(buffer);
    assert!(arena.release().is_ok());
}

/// A table of one set holds four blocks, and a block kept by two reads that were outstanding together holds one entry: blocks 0 to 3 fill the set and drop nothing. A fifth kept block takes the place of the one kept or answered longest ago, block 1 here, since block 0 was answered after the four were kept: blocks 0, 2, 3 and 4 then take no command and block 1 reaches the device. A tier that gave each kept read an entry would drop one for block 3, and one that replaced its first entry, or its newest, would send another block to the device.
#[test]
fn a_kept_range_of_a_full_set_takes_the_place_of_the_one_used_longest_ago() {
    let arena = arena();
    let (mut disk, control) = tier(9, 8, table(1, 1 << 20));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let scratch = arena.acquire(PoolKind::ReadResponse).unwrap();
    let answered = |disk: &mut ReadTier<SimDisk>, raw: u64, index: u64| {
        let reads = control.accepted(Operation::Read);
        assert_eq!(read(disk, raw, block(index), &buffer), Ok(()));
        assert_eq!(control.accepted(Operation::Read), reads, "block {index}");
        assert_eq!(pick(disk, 4), [done(raw, WHOLE)]);
        assert_eq!(buffer.bytes(), pattern(index as u8));
    };
    through(&mut disk, &control, 0, block(0), &buffer);
    assert_eq!(read(&mut disk, 1, block(0), &buffer), Ok(()));
    assert_eq!(read(&mut disk, 2, block(0), &scratch), Ok(()));
    control.tick(8);
    let mut ended = pick(&mut disk, 4);
    ended.sort_by_key(|completion| completion.token.raw());
    assert_eq!(ended, [done(1, WHOLE), done(2, WHOLE)]);
    for index in 1..4 {
        through(&mut disk, &control, 2 * index + 1, block(index), &buffer);
        through(&mut disk, &control, 2 * index + 2, block(index), &buffer);
    }
    let counts = ReadTierCounts {
        asked: 9,
        answered: 0,
        kept: 5,
        dropped: 0,
    };
    assert_eq!(disk.counts(), counts);
    answered(&mut disk, 9, 0);
    through(&mut disk, &control, 10, block(4), &buffer);
    through(&mut disk, &control, 11, block(4), &buffer);
    for (raw, index) in [(12, 0), (13, 2), (14, 3), (15, 4)] {
        answered(&mut disk, raw, index);
    }
    assert_eq!(disk.counts().dropped, 1);
    through(&mut disk, &control, 16, block(1), &buffer);
    drop((buffer, scratch));
    assert!(arena.release().is_ok());
}

/// A refused configuration gives the driver back and charges nothing, each rule by its own name, and an accepted one charges at least its entries' bytes.
#[test]
fn a_refused_configuration_returns_its_driver_and_leaves_the_budget() {
    let good = table(2, GAP);
    let refused = [
        (ReadTierConfig { sets: 3, ..good }, ReadTierError::Sets),
        (ReadTierConfig { sets: 0, ..good }, ReadTierError::Sets),
        (
            ReadTierConfig {
                entry_len: 0,
                ..good
            },
            ReadTierError::EntryLen,
        ),
        (
            ReadTierConfig {
                entry_len: 512,
                ..good
            },
            ReadTierError::EntryLen,
        ),
        (
            ReadTierConfig {
                area_start: 512,
                ..good
            },
            ReadTierError::Area,
        ),
        (
            ReadTierConfig {
                area_start: 8 * u64::from(LEN),
                ..good
            },
            ReadTierError::Area,
        ),
    ];
    let entries_bytes = 2 * 4 * UNIT;
    for (config_refused, error) in refused {
        let (disk, _control) = sim(config(10, Mode::Direct));
        let mut budget = EngineBudget::new(usize::MAX);
        let Err((disk, refusal)) = ReadTier::new(disk, config_refused, &mut budget) else {
            panic!("{config_refused:?} is accepted");
        };
        assert_eq!((refusal, budget.used()), (error, 0));
        assert_eq!(disk.geometry().queue_depth, 8);
    }
    let (disk, _control) = sim(config(10, Mode::Direct));
    let mut small = EngineBudget::new(entries_bytes - 1);
    let Err((disk, refusal)) = ReadTier::new(disk, good, &mut small) else {
        panic!("a table past its budget is accepted");
    };
    assert_eq!((refusal, small.used()), (ReadTierError::Memory, 0));
    let mut budget = EngineBudget::new(usize::MAX);
    assert!(ReadTier::new(disk, good, &mut budget).is_ok());
    assert!(budget.used() >= entries_bytes, "{}", budget.used());
}

/// The tier over the simulated device meets the shared `Disk` contract with its whole device as the area and an interval that keeps every range at its second read, so the contract's reads of a block it read before are answered from memory.
#[test]
fn the_tier_meets_the_disk_contract() {
    let arena = arena();
    let (disk, control) = sim(config(37, Mode::Direct));
    let everything = ReadTierConfig {
        area_start: 0,
        area_end: disk.geometry().capacity,
        sets: 4,
        entry_len: LEN,
        gap: u64::MAX,
    };
    let built = ReadTier::new(disk, everything, &mut EngineBudget::new(usize::MAX));
    let mut disk = built.map_err(|(_, refusal)| refusal).unwrap();
    control.set_quiesce(QuiesceMode::Reset);
    // SAFETY: the simulated device and the tier reach the buffers only on this thread inside driver and control calls, so an unwind leaves no access in flight.
    unsafe {
        super::disk_contract::meets_the_disk_contract(&mut disk, &arena, Duration::ZERO, || {
            control.tick(u32::MAX);
        });
    }
    assert!(disk.counts().answered > 0);
    assert!(arena.release().is_ok());
}

/// A read of a kept block whose memory is shorter than the block is the inner driver's to refuse: the tier answers nothing and writes nothing. A tier that answered by the device range alone would copy a whole block into half a block of memory.
#[test]
fn a_read_whose_memory_is_shorter_than_its_range_is_the_drivers_to_refuse() {
    let arena = arena();
    let (mut disk, control) = tier(12, 8, table(2, GAP));
    let mut buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    through(&mut disk, &control, 1, block(0), &buffer);
    through(&mut disk, &control, 2, block(0), &buffer);
    buffer.bytes_mut().fill(0x11);
    let half = buffer.range(LEN / 2).unwrap();
    // SAFETY: the test holds `buffer` and forms no view of it while the submit may be accepted.
    let refused = unsafe { disk.submit_read(token(3), block(0), half) }.unwrap_err();
    assert_eq!(refused.reason, RefusalReason::InvalidRange);
    assert!(pick(&mut disk, 4).is_empty());
    assert!(buffer.bytes().iter().all(|&byte| byte == 0x11));
    assert_eq!(disk.counts().answered, 0);
    drop(buffer);
    assert!(arena.release().is_ok());
}

/// `forget` empties the table and bars the due read outstanding at the call: the next read of the kept block and of the block being read both reach the device. A tier whose `forget` left the outstanding read to be kept would answer the second.
#[test]
fn forget_sends_the_next_read_of_every_range_to_the_device() {
    let arena = arena();
    let (mut disk, control) = tier(13, 8, table(2, GAP));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let scratch = arena.acquire(PoolKind::ReadResponse).unwrap();
    through(&mut disk, &control, 1, block(0), &buffer);
    through(&mut disk, &control, 2, block(0), &buffer);
    through(&mut disk, &control, 3, block(1), &buffer);
    assert_eq!(read(&mut disk, 4, block(1), &scratch), Ok(()));
    disk.forget();
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(4, WHOLE)]);
    through(&mut disk, &control, 5, block(0), &buffer);
    through(&mut disk, &control, 6, block(1), &buffer);
    let counts = ReadTierCounts {
        asked: 6,
        answered: 0,
        kept: 1,
        dropped: 1,
    };
    assert_eq!(disk.counts(), counts);
    drop((buffer, scratch));
    assert!(arena.release().is_ok());
}

/// A driver that latched a loss answers no read from memory: the kept block's next read is the driver's to refuse. A tier that never asked its driver would go on answering for a device that is gone.
#[test]
fn a_latched_loss_closes_the_table() {
    let arena = arena();
    let (mut disk, control) = tier(14, 8, table(2, GAP));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    through(&mut disk, &control, 1, block(0), &buffer);
    through(&mut disk, &control, 2, block(0), &buffer);
    control.set_gone();
    let refused = read(&mut disk, 3, block(0), &buffer).unwrap_err();
    assert_eq!(refused.reason, RefusalReason::DeviceGone);
    assert!(pick(&mut disk, 4).is_empty());
    assert_eq!(disk.counts().dropped, 1);
    drop(buffer);
    assert!(arena.release().is_ok());
}

/// The tier hands on its driver's loss and loss word, ahead of a fault, behind it and behind a proven stop.
#[test]
fn the_tier_forwards_its_simulated_device_s_loss_and_word() {
    loss_pairing::reports::<ReadTier<SimDisk>>(|| {
        let (disk, control) = tier(37, 8, table(2, GAP));
        Subject::simulated(disk, control)
    });
}

/// An answered read carries the status the device gave the read that was kept, in the device's own form: over a device that reports NVMe status words the answer's status is that word. A tier that made a kernel result of the entry's length would report another form.
#[test]
fn an_answered_read_reports_the_status_the_device_gave_the_kept_read() {
    let arena = arena();
    let (disk, control) = sim(SimConfig {
        form: StatusForm::Nvme,
        ..config(15, Mode::Direct)
    });
    control.write_device(0, &pattern(0));
    let built = ReadTier::new(disk, table(2, GAP), &mut EngineBudget::new(usize::MAX));
    let mut disk = built.map_err(|(_, refusal)| refusal).unwrap();
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let mut statuses = Vec::new();
    for raw in [1, 2] {
        assert_eq!(read(&mut disk, raw, block(0), &buffer), Ok(()));
        control.tick(8);
        let ended = pick(&mut disk, 4);
        assert_eq!(ended.len(), 1);
        statuses.push(ended[0].status);
    }
    let status = statuses[1];
    assert!(matches!(status, DeviceStatus::Nvme(_)), "{status:?}");
    assert_eq!(read(&mut disk, 3, block(0), &buffer), Ok(()));
    assert_eq!(control.accepted(Operation::Read), 2);
    assert_eq!(pick(&mut disk, 4), [done(3, status)]);
    drop(buffer);
    assert!(arena.release().is_ok());
}

/// A pick asks the driver whatever room its sink has: through a sink of one, a device completion that stood ready ahead of an answered read's submit is delivered ahead of that read. A tier that asked its driver only with room left behind its own queue would deliver answered reads for as long as they came and keep the device's completion waiting.
#[test]
fn a_device_completion_waits_behind_no_later_answered_read() {
    let arena = arena();
    let (mut disk, control) = tier(16, 8, table(2, GAP));
    let buffers: Vec<_> = (0..2)
        .map(|_| arena.acquire(PoolKind::ReadResponse).unwrap())
        .collect();
    through(&mut disk, &control, 1, block(0), &buffers[0]);
    through(&mut disk, &control, 2, block(0), &buffers[0]);
    assert_eq!(read(&mut disk, 3, block(0), &buffers[0]), Ok(()));
    assert_eq!(read(&mut disk, 4, block(1), &buffers[1]), Ok(()));
    control.tick(8);
    assert_eq!(pick(&mut disk, 1), [done(3, WHOLE)]);
    assert_eq!(read(&mut disk, 5, block(0), &buffers[0]), Ok(()));
    assert_eq!(pick(&mut disk, 1), [done(4, WHOLE)]);
    assert_eq!(pick(&mut disk, 1), [done(5, WHOLE)]);
    assert_eq!(control.accepted(Operation::Read), 3);
    drop(buffers);
    assert!(arena.release().is_ok());
}

/// A request to stop closes the table before the stop is proven: behind a `Pending` answer the kept block is dropped and each of its reads reaches the driver, however often it is asked for. A tier that closed at `Stopped` alone would answer a read that its driver, asked to stop, may refuse.
#[test]
fn a_request_to_stop_closes_the_table_before_the_stop_is_proven() {
    let arena = arena();
    let (mut disk, control) = tier(17, 8, table(2, GAP));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    through(&mut disk, &control, 1, block(0), &buffer);
    through(&mut disk, &control, 2, block(0), &buffer);
    control.set_quiesce(QuiesceMode::AllReturned);
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert_eq!(disk.counts().dropped, 1);
    for raw in 3..=5 {
        through(&mut disk, &control, raw, block(0), &buffer);
    }
    drop(buffer);
    assert!(arena.release().is_ok());
}

/// A write whose submit unwinds is held as a write the device may hold: the reads of its range that follow are not kept, however often the range is asked for. A tier that recorded a write only behind its driver's answer would keep the second of them and answer the third.
#[test]
fn a_write_whose_submit_unwinds_bars_the_reads_of_its_range() {
    let arena = arena();
    let (mut disk, control) = tier(18, 8, table(2, GAP));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    let source = arena.acquire(PoolKind::ReceiveWrite).unwrap();
    through(&mut disk, &control, 1, block(1), &buffer);
    control.unwind_next(Some(Unwind::Submit));
    let unwound = catch_unwind(AssertUnwindSafe(|| write(&mut disk, 2, block(1), &source)));
    assert!(unwound.is_err(), "the write's submit unwound");
    for raw in 3..=5 {
        through(&mut disk, &control, raw, block(1), &buffer);
    }
    assert_eq!(disk.counts().kept, 0);
    drop((buffer, source));
    assert!(arena.release().is_ok());
}

/// A due read that ends short is not kept and empties the table as an error does: the kept block's next read and the short block's both reach the device. A tier that judged a due read's completion by its sign alone would take the short read for a success and go on answering the kept block.
#[test]
fn a_due_read_that_ends_short_empties_the_table() {
    let arena = arena();
    let (mut disk, control) = tier(19, 8, table(2, GAP));
    let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
    through(&mut disk, &control, 1, block(0), &buffer);
    through(&mut disk, &control, 2, block(0), &buffer);
    through(&mut disk, &control, 3, block(1), &buffer);
    assert_eq!(read(&mut disk, 4, block(1), &buffer), Ok(()));
    control.fault(token(4), Fault::Short { units: 1 });
    control.tick(8);
    assert_eq!(pick(&mut disk, 4), [done(4, DeviceStatus::Kernel(4096))]);
    let counts = ReadTierCounts {
        asked: 4,
        answered: 0,
        kept: 1,
        dropped: 1,
    };
    assert_eq!(disk.counts(), counts);
    through(&mut disk, &control, 5, block(0), &buffer);
    through(&mut disk, &control, 6, block(1), &buffer);
    drop(buffer);
    assert!(arena.release().is_ok());
}
