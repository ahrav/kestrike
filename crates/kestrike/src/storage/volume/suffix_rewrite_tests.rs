//! A suffix block's failed write keeps the block queued with its payload for the next stage,
//! which encodes the same bytes (UNIQUE-BLOCK), and only the write's `Written` terminal advances the log's
//! durable prefix, which the tick then publishes to the journal words' prefix word (HOLD-UNTIL-DURABLE).
//!
//! `observe` runs a cold tenure on the simulated device with the suffix log covering LSNs
//! `[0, 16)`, as `storage::volume::warm::sim_tests::tenure` builds it. One fill is published, which
//! records an INSERT, and the next delta stage seals the block of LSN 0 and submits its write at the first
//! unit of the delta region.
//!
//! - `a_suffix_block_whose_write_failed_stays_queued_and_is_written_again_with_the_same_bytes`: the first
//!   write completes with a device error status (`Fault::Status`, which moves no byte). Once that terminal
//!   was applied and the delta stage that takes its result ran, the durable prefix and the prefix word are
//!   still 0, the block is still queued and the unit on the media is still zero. The volume then submits a
//!   second write at the same unit, whose bytes, read from the pending command, equal the first write's.
//!   The prefix stays 0 while that write is pending and reads 1 after its terminal was delivered, and the
//!   unit on the media then decodes to the one INSERT.
//! - `a_suffix_block_whose_write_succeeded_advances_the_prefix_after_one_write`: the control. The same steps
//!   with no fault: one write, the prefix stays 0 while that write is pending, and it reads 1 once the write's
//!   terminal was applied.
//! - `reading_the_words_leaves_the_published_due_time_as_it_was`: `words`, which `observe` calls between
//!   ticks, leaves the pool's published due time unchanged, so the second write follows a due time the delta
//!   stage published.
//!
//! `observe` reads every value before the fixtures drop and asserts nothing about the property, so a failed
//! expectation ends the test with a result line. Its own `expect`s cover only the steps before the fault.
//!
//! The tenure is `warm::sim_tests::tenure` and `observe`'s own ticks are `bootstrap_tests::tick`. The block's
//! first write is the one `first_write` of `warm::suffix_sim_tests` returns, which `warm::sim_tests` hands on; it
//! ticks through `warm::tests::tick`, which also releases a parked helper pool's terminals, and this tenure parks
//! none. `first_write` returns the last write in the device's capture, of any region, so `observe` holds the token
//! to the block's unit among the delta region's writes: the check shows that the write is the block's. `observe`
//! faults the write itself, after it read the write's bytes: `fail_first_write` of `warm::suffix_sim_tests` hands
//! back neither the token nor the bytes.

use std::sync::atomic::Ordering;

use super::super::device::sim::{Captured, Fault, SimControl};
use super::super::device::{DeviceStatus, Operation};
use super::super::publication_tests::publish;
use super::super::publish_tests::key;
use super::super::record::Crc32c;
use super::super::recovery::delta::{Assembler, Block, Record, decode};
use super::super::recovery::delta_tests::fed;
use super::super::store_tests::shard;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{Device, arena_with};
use super::super::{CommandToken, IO_UNIT, Storage};
use super::bootstrap_tests::{submitted, tick};
use super::warm::sim_tests::{first_write, predecessor_session, prefix, storage, tenure};

/// The first prefix unit of `layout`'s delta region, `9 + K * S`, which holds the block of LSN 0.
pub(super) const DELTA: u64 = crate::failover::records::FIRST_SLOT_UNIT + 3 * 3;

/// The LSN of the tenure's first block.
pub(super) const LSN: u64 = 0;

/// The durable prefix, the journal words' prefix word, and whether the log still holds a record.
type Words = (u64, u64, bool);

fn words(storage: &Storage<TestPlatform>, dev: &Device<'_, '_>) -> Words {
    let (durable, idle) = {
        let capture =
            (storage.pool().capture_lock()).expect("the capture mutex is free between ticks");
        (capture.suffix.durable(), capture.suffix.idle())
    };
    let prefix = dev.volume.journal_words.prefix.load(Ordering::Acquire);
    (durable, prefix, !idle)
}

/// The writes `control` accepted inside the delta region, as `(token, prefix unit)`.
pub(super) fn delta_writes(control: &SimControl) -> Vec<(CommandToken, u64)> {
    (submitted(control, Operation::Write).into_iter())
        .map(|(token, start)| (token, start / IO_UNIT as u64))
        .filter(|(_, unit)| (DELTA..prefix()).contains(unit))
        .collect()
}

/// Whether the device handed the volume the completion of `token`.
fn delivered(control: &SimControl, token: CommandToken) -> bool {
    (control.capture().events.iter())
        .any(|event| matches!(*event, Captured::Delivered { token: ended, .. } if ended == token))
}

/// Whether `words` hold a durable prefix or a prefix word above 0 while the terminal of `token` is undelivered.
fn early((durable, prefix, _): Words, control: &SimControl, token: CommandToken) -> bool {
    (durable > 0 || prefix > 0) && !delivered(control, token)
}

/// The bytes of the block's unit as the media holds them.
fn unit_on_media(control: &SimControl) -> Vec<u8> {
    let media = control.shared_media();
    let media = media.borrow();
    let at = (DELTA + LSN) as usize * IO_UNIT;
    media[at..at + IO_UNIT].to_vec()
}

/// The records `unit` decodes to as the tenure's block of LSN 0, or `None` when it is no such block.
pub(super) fn records(unit: &[u8]) -> Option<Vec<Record>> {
    let expected = Block {
        shard: shard(),
        session: predecessor_session().get(),
        lsn: LSN,
    };
    let parts = decode(
        Crc32c::detect(),
        expected,
        expected.session,
        unit,
        Vec::new(),
    )
    .ok()?;
    let mut assembler = Assembler::default();
    assembler.admit(&parts).ok()?;
    let mut records = Vec::new();
    for part in parts {
        if let Some(record) = fed(&mut assembler, part).ok()? {
            records.push(crate::storage::recovery::delta_tests::whole(
                record,
                expected.session,
            ));
        }
    }
    Some(records)
}

/// What one run showed, each value read while the fixtures lived.
struct Observed {
    /// The words before the fill.
    opened: Words,
    /// The bytes the first write carried while it was pending.
    first: Vec<u8>,
    /// Whether the first write's terminal was applied and the delta stage that takes its result ran.
    first_applied: bool,
    /// The words and the unit on the media after that stage.
    after_first: (Words, Vec<u8>),
    /// The second write's unit, its bytes while it was pending, and the words read beside them.
    second: Option<(u64, Option<Vec<u8>>, Words)>,
    /// Whether the durable prefix or the prefix word was above 0 at a tick before the first write's terminal or
    /// the last write's terminal was delivered.
    advanced_early: bool,
    /// Whether the log drained inside the test's tick bound.
    drained: bool,
    /// The units of every delta write, the words and the unit on the media once the log drained.
    end: (Vec<u64>, Words, Vec<u8>),
}

/// Runs the tenure through one sealed block; with `fault`, the block's first write completes with a device error.
fn observe(fault: bool) -> Observed {
    observe_under(fault.then_some(Fault::Status(DeviceStatus::Kernel(-5))))
}

fn observe_under(planted: Option<Fault>) -> Observed {
    let fault = planted.is_some();
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    let opened = words(&storage, &dev);

    // The membership change: one published fill records an INSERT in the open block.
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).expect("the fill publishes"));

    // The next delta stage seals the block and submits its write, which stays pending until the next device tick.
    let first = first_write(&mut dev, LSN).expect("the block of LSN 0 was submitted");
    let unit = (delta_writes(&dev.control).into_iter())
        .find_map(|(token, unit)| (token == first).then_some(unit));
    assert_eq!(
        unit,
        Some(DELTA + LSN),
        "the block's write names its prefix unit"
    );
    let first_bytes = (dev.control.submitted(first)).expect("the first write is pending");
    if let Some(planted) = planted {
        (dev.control).fault(first, planted);
    }

    // The first write's terminal, then the delta stage that takes its result. The words are read before each
    // tick, the first time while the write is pending.
    let mut advanced_early = false;
    let mut first_applied = false;
    for _ in 0..8 {
        advanced_early |= early(words(&storage, &dev), &dev.control, first);
        tick(&mut dev.volume, &dev.control);
        if delivered(&dev.control, first) && dev.volume.metadata.delta.is_none() {
            first_applied = true;
            break;
        }
    }
    let after_first = (words(&storage, &dev), unit_on_media(&dev.control));

    // A second write of the block, if the volume submits one: read while it is pending.
    let mut second = None;
    for _ in 0..8 {
        if let [_, (token, unit)] = delta_writes(&dev.control)[..] {
            second = Some((token, unit, dev.control.submitted(token)));
            break;
        }
        if !fault {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    let second_words = words(&storage, &dev);
    let last = second.as_ref().map_or(first, |(token, ..)| *token);

    // Ticks until the log drained, watching for a prefix that moves before the last write's terminal.
    let mut drained = false;
    for _ in 0..64 {
        let read @ (_, _, queued) = words(&storage, &dev);
        advanced_early |= early(read, &dev.control, last);
        if !queued && dev.volume.metadata.delta.is_none() {
            drained = true;
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    let units = (delta_writes(&dev.control).into_iter())
        .map(|(_, unit)| unit)
        .collect();
    let end = (units, words(&storage, &dev), unit_on_media(&dev.control));
    Observed {
        opened,
        first: first_bytes,
        first_applied,
        after_first,
        second: second.map(|(_, unit, bytes)| (unit, bytes, second_words)),
        advanced_early,
        drained,
        end,
    }
}

/// Whether `unit` decodes to the block's one record, the INSERT of the published key.
fn holds_the_insert(unit: &[u8]) -> bool {
    matches!(records(unit).as_deref(), Some([Record::Insert(insert)]) if insert.key == key(1))
}

/// The `u64::MAX` stored in `pool.suffix_due` differs from the log's finite due time, so the word shows
/// whether `words` published that time.
#[test]
fn reading_the_words_leaves_the_published_due_time_as_it_was() {
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let mut dev = tenure(&storage, &buffers, 16);
    drop(publish(&storage, &mut dev, &key(1), &[1; 40]).expect("the fill publishes"));
    let pool = storage.pool();
    let due = (pool.capture_lock())
        .expect("the capture mutex is free between ticks")
        .suffix
        .due();
    pool.suffix_due.store(u64::MAX, Ordering::Relaxed);
    let read = words(&storage, &dev);
    let published = pool.suffix_due.load(Ordering::Relaxed);
    drop(dev);
    assert!(
        due.is_some_and(|due| due != u64::MAX),
        "premise: the log has a due time to publish: {due:?}"
    );
    assert_eq!(
        read,
        (0, 0, true),
        "the open block holds the INSERT and nothing is durable"
    );
    assert_eq!(
        published,
        u64::MAX,
        "reading the words published the log's due time"
    );
}

#[test]
fn a_suffix_block_whose_write_failed_stays_queued_and_is_written_again_with_the_same_bytes() {
    let seen = observe(true);
    assert_eq!(
        seen.opened,
        (0, 0, false),
        "an open log with no record: nothing durable, nothing queued"
    );
    assert!(
        holds_the_insert(&seen.first),
        "the first write carried the block of the INSERT"
    );
    assert!(
        seen.first_applied,
        "the failed terminal was applied and the next delta stage ran"
    );
    let (words_after, media_after) = &seen.after_first;
    assert_eq!(
        *words_after,
        (0, 0, true),
        "a failed write advances neither the durable prefix nor the prefix word, and its block stays queued"
    );
    assert_eq!(
        *media_after,
        vec![0; IO_UNIT],
        "the failed write stored nothing at the block's unit"
    );
    let (unit, bytes, words_beside) = seen.second.expect("the volume submits the block again");
    assert_eq!(
        unit,
        DELTA + LSN,
        "the second write names the same prefix unit"
    );
    assert_eq!(
        bytes.as_ref(),
        Some(&seen.first),
        "the second write carries the bytes of the first"
    );
    assert_eq!(
        words_beside,
        (0, 0, true),
        "the prefix waits while the second write is pending"
    );
    assert!(
        !seen.advanced_early,
        "the prefix moved before the first write's terminal or the second write's terminal was delivered"
    );
    assert!(seen.drained, "the log drains once the block persisted");
    let (units, words_end, media_end) = seen.end;
    assert_eq!(
        units,
        [DELTA + LSN, DELTA + LSN],
        "the block took two writes, both at its own unit"
    );
    assert_eq!(
        words_end,
        (1, 1, false),
        "the Written terminal advanced the durable prefix over the block and the tick published it"
    );
    assert_eq!(media_end, seen.first, "the media holds the block's bytes");
    assert!(
        holds_the_insert(&media_end),
        "the unit on the media decodes to the block's records"
    );
}

#[test]
fn a_suffix_block_whose_write_succeeded_advances_the_prefix_after_one_write() {
    let seen = observe(false);
    assert_eq!(seen.opened, (0, 0, false));
    assert!(
        holds_the_insert(&seen.first),
        "the first write carried the block of the INSERT"
    );
    assert!(
        seen.first_applied,
        "the Written terminal was applied and the next delta stage ran"
    );
    let (words_after, media_after) = &seen.after_first;
    assert_eq!(
        *words_after,
        (1, 1, false),
        "one Written terminal advances the durable prefix and the prefix word, and the block leaves the queue"
    );
    assert_eq!(
        *media_after, seen.first,
        "the media holds the block's bytes"
    );
    assert!(
        seen.second.is_none(),
        "a written block is not written again"
    );
    assert!(
        !seen.advanced_early,
        "the prefix moved before the write's terminal was delivered"
    );
    assert!(seen.drained);
    let (units, words_end, media_end) = seen.end;
    assert_eq!(units, [DELTA + LSN], "the block took one write");
    assert_eq!(words_end, (1, 1, false));
    assert!(
        holds_the_insert(&media_end),
        "the unit on the media decodes to the block's records"
    );
}

#[test]
fn a_suffix_block_whose_write_ended_short_is_written_again_with_the_same_bytes() {
    let seen = observe_under(Some(Fault::Status(DeviceStatus::Kernel(0))));
    let (unit, bytes, _) = seen.second.expect("the volume submits the block again");
    assert_eq!(
        (unit, bytes.as_ref()),
        (DELTA + LSN, Some(&seen.first)),
        "the second write names the same unit and carries the bytes of the first"
    );
    let (units, words_end, media_end) = seen.end;
    assert_eq!(units, [DELTA + LSN, DELTA + LSN]);
    assert_eq!(words_end, (1, 1, false));
    assert_eq!(media_end, seen.first);
}

#[test]
fn a_suffix_block_whose_write_ended_deposed_is_written_no_more() {
    const RESERVATION_CONFLICT: u16 = 0x83 << 1;
    let seen = observe_under(Some(Fault::Status(DeviceStatus::Nvme(
        RESERVATION_CONFLICT,
    ))));
    assert_eq!(
        seen.second.map(|(unit, ..)| unit),
        None,
        "the volume submits the block no second time"
    );
    let (units, (durable, prefix, _), media_end) = seen.end;
    assert_eq!(units, [DELTA + LSN], "the block took one write");
    assert_eq!((durable, prefix), (0, 0), "nothing is durable");
    assert_eq!(media_end, vec![0; IO_UNIT], "the unit holds no byte of it");
}

/// The tenure with its first block's write submitted and pending.
fn pending_block<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::BufferArena<TestPlatform>,
) -> (Device<'s, 'a>, CommandToken) {
    let mut dev = tenure(storage, buffers, 16);
    drop(publish(storage, &mut dev, &key(1), &[1; 40]).expect("the fill publishes"));
    let first = first_write(&mut dev, LSN).expect("the block of LSN 0 was submitted");
    (dev, first)
}

#[test]
fn a_deposed_end_of_a_suffix_block_s_write_shuts_the_delta_writer() {
    const RESERVATION_CONFLICT: u16 = 0x83 << 1;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, first) = pending_block(&storage, &buffers);
    let deposed = Fault::Status(DeviceStatus::Nvme(RESERVATION_CONFLICT));
    dev.control.fault(first, deposed);
    for _ in 0..8 {
        if delivered(&dev.control, first) {
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert!(
        delivered(&dev.control, first),
        "premise: the write's terminal"
    );
    assert!(
        dev.volume.metadata.delta_shut,
        "the deposed end of the block's write shuts the delta writer"
    );
    assert_eq!(dev.volume.metadata.delta, Some((LSN, false)));
}

#[test]
fn a_suffix_block_whose_write_a_proven_stop_ended_is_written_no_more() {
    use super::super::device::sim::QuiesceMode;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, first) = pending_block(&storage, &buffers);
    dev.control.hold(first);
    dev.control.set_quiesce(QuiesceMode::Reset);
    let mut out = Vec::with_capacity(4);
    for _ in 0..8 {
        let _ = dev.volume.close();
        dev.volume.poll_storage(0, &mut out);
        out.clear();
    }
    assert!(
        dev.volume.metadata.delta_shut,
        "the stop's terminal of the block's write shuts the delta writer"
    );
    assert_eq!(
        delta_writes(&dev.control).len(),
        1,
        "the block took one write"
    );
}

#[test]
fn a_suffix_block_whose_write_ended_abandoned_loses_the_volume_and_is_written_no_more() {
    use super::super::device::Terminal;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, first) = pending_block(&storage, &buffers);
    let abandoned = Terminal::Abandoned {
        token: first,
        op: Operation::Write,
        status: None,
    };
    dev.volume
        .apply_metadata(super::metadata::JOURNAL as u32, abandoned);
    assert!(
        dev.volume.is_lost() && dev.volume.metadata.delta_shut,
        "the volume is lost and its delta writer shut"
    );
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        delta_writes(&dev.control).len(),
        1,
        "the block took one write"
    );
}

#[test]
fn a_reservation_terminal_on_a_suffix_block_s_write_loses_the_volume_and_the_block_is_written_no_more()
 {
    use super::super::device::Terminal;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, first) = pending_block(&storage, &buffers);
    let reservation = Terminal::Reservation {
        token: first,
        status: Some(DeviceStatus::Kernel(0)),
        report_error: None,
    };
    dev.volume
        .apply_metadata(super::metadata::JOURNAL as u32, reservation);
    assert!(
        dev.volume.is_lost() && dev.volume.metadata.delta_shut,
        "the volume is lost and its delta writer shut"
    );
    assert_eq!(dev.volume.metadata.delta, Some((LSN, false)));
    for _ in 0..8 {
        tick(&mut dev.volume, &dev.control);
    }
    assert_eq!(
        delta_writes(&dev.control).len(),
        1,
        "the block took one write"
    );
}

#[test]
fn a_read_terminal_on_a_suffix_block_s_write_loses_the_volume_and_the_block_is_written_no_more() {
    use super::super::device::Terminal;
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, first) = pending_block(&storage, &buffers);
    dev.control.hold(first);
    let buffer = (dev.volume.arena)
        .acquire(crate::storage::PoolKind::ReadResponse)
        .expect("a read buffer");
    let block = crate::storage::DeviceRange::new(0, IO_UNIT as u32).unwrap();
    let token = (dev.volume.table.submit_read(buffer, block))
        .map_err(|rejected| rejected.refusal)
        .expect("premise: the device takes a read beside the block's write");
    let mut out = Vec::with_capacity(4);
    for _ in 0..8 {
        dev.control.tick(64);
        dev.volume.table.poll(&mut out);
        if !out.is_empty() {
            break;
        }
    }
    let [read @ Terminal::Read { .. }] = <[Terminal<'_>; 1]>::try_from(out)
        .expect("premise: the read's terminal alone is delivered")
    else {
        panic!("premise: the read ends as a read");
    };
    assert_eq!(read.token(), token);
    dev.volume
        .apply_metadata(super::metadata::JOURNAL as u32, read);
    assert!(
        dev.volume.is_lost() && dev.volume.metadata.delta_shut,
        "the volume is lost and its delta writer shut"
    );
    assert_eq!(dev.volume.metadata.delta, Some((LSN, false)));
}

#[test]
fn the_resend_of_a_block_s_bytes_at_its_place_stands_metadata_retries_times_behind_a_posted_error()
{
    use super::super::recovery::MetadataOutcome;
    let posted = Fault::Status(DeviceStatus::Kernel(-5));
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let (mut dev, first) = pending_block(&storage, &buffers);
    let bytes = (dev.control.submitted(first)).expect("the first write is pending");
    let retries = dev.volume.metadata.retries as usize;
    dev.control.fault(first, posted);
    let mut seen = 1;
    for _ in 0..256 {
        tick(&mut dev.volume, &dev.control);
        let writes = delta_writes(&dev.control);
        for &(token, unit) in &writes[seen..] {
            assert_eq!(unit, DELTA + LSN, "write {seen} names the block's unit");
            assert_eq!(
                dev.control.submitted(token).as_ref(),
                Some(&bytes),
                "write {seen} carries the bytes of the first"
            );
            dev.control.fault(token, posted);
        }
        seen = writes.len();
    }
    assert_eq!(
        seen,
        retries + 1,
        "the block's first write and one resend for each of its retries"
    );
    assert_eq!(
        dev.volume.metadata_outcome(),
        MetadataOutcome::MetadataFailed
    );
}
