//! The tests drive `HitTaker` between volume ticks to control when hit chunks are checked.

use std::ops::Range;

use super::super::allocation::AllocationId;
use super::super::device::sim::SimControl;
use super::super::device::{CommandToken, PoolKind, RefusalReason, SubmitRefusal};
use super::super::lease::ExtentLease;
use super::super::owner::Storage;
use super::super::publish_tests::key;
use super::super::record::{
    Crc32c, ExtentPosition, RecordConfig, RecordIdentity, RunningCrc, encode_header,
};
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::Device;
use super::hit_checks::{Arrived, HitChecks, Lent, Noted, Settled, cut};
use super::lifecycle_tests::{dones, step};
use super::volume_tests::{
    CHUNK, PLACED, Record, SESSION, TICK, TestVolume, arena, arena_with_reads, attach, attach_over,
    last_submitted, place, record, record_chunked, sized_units, storage_edited,
    storage_reading_ahead, storage_reading_ahead_by, storage_shared_reading_ahead, storage_with,
    write, write_set,
};
use super::{
    ChunkFold, Grant, HitChunk, HitFold, HitNote, HitResult, HitTaker, ReadEvent, ReadOp,
    ReadRefusal, ReadStatus, TickConfig,
};
use crate::storage::BufferArena;

const WINDOW: u32 = 4096;
const NEVER: u64 = u64::MAX;
const BUFFERS: u32 = 4;

fn storage() -> Storage<TestPlatform> {
    storage_with(2, RecordConfig { chunk_len: WINDOW }).expect("valid")
}

fn hit(start_unit: u64, body_len: u32, seed: u64) -> Record {
    record_chunked(WINDOW, PLACED + start_unit, 0, body_len, SESSION, seed)
}

fn free(arena: &BufferArena<TestPlatform>) -> u32 {
    arena.report(PoolKind::ReadResponse).free
}

fn take_all(taker: &mut HitTaker) -> u32 {
    let mut taken = 0;
    while taker.take_one() {
        taken += 1;
    }
    taken
}

fn until_handed<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
) {
    for _ in 0..8 {
        step(volume, control, 0, out);
        assert!(out.is_empty(), "an event left ahead of the chunks' sums");
        if volume.hit_jobs_out() == 1 {
            return;
        }
    }
    panic!("the hit's chunks were not handed over");
}

struct Ended {
    ranges: Vec<Range<u64>>,
    bytes: Vec<u8>,
    status: Option<ReadStatus>,
}

fn finish<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    op: ReadOp,
    now: u64,
    out: &mut Vec<ReadEvent<'a>>,
    mut taker: Option<&mut HitTaker>,
) -> Ended {
    let mut ended = Ended {
        ranges: Vec::new(),
        bytes: Vec::new(),
        status: None,
    };
    for _ in 0..64 {
        step(volume, control, now, out);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { range, chunk, .. } => {
                    ended.bytes.extend_from_slice(chunk.bytes());
                    ended.ranges.push(range);
                    let _ = volume.grant_read(op);
                }
                ReadEvent::Done { status, .. } => ended.status = Some(status),
            }
        }
        if ended.status.is_some() {
            break;
        }
        if let Some(taker) = taker.as_deref_mut() {
            take_all(taker);
        }
    }
    ended
}

fn altered(record: &Record, index: u32) -> Vec<u8> {
    let chunk = record.layout.chunk(index).expect("in range");
    let mut forged = record.bytes.clone();
    forged[record.layout.header_bytes() + chunk.start as usize + 7] ^= 0x01;
    forged
}

fn place_bytes(
    storage: &Storage<TestPlatform>,
    control: &SimControl,
    record: &Record,
    bytes: &[u8],
) {
    control.write_device(
        crate::storage::volume_fixture::device_byte(storage, record.read.locator),
        bytes,
    );
}

#[test]
fn a_chunk_altered_on_the_drive_ends_a_handed_read_at_that_chunk_with_only_the_earlier_chunks_handed_off()
 {
    for (index, beside_a_fill) in [
        (0, false),
        (2, false),
        (3, false),
        (0, true),
        (2, true),
        (3, true),
    ] {
        let storage = storage();
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut taker = taker_of(&mut volume);
        let record = hit(0, 15000, 50 + u64::from(index));
        assert_eq!(
            record.layout.chunk_count(),
            4,
            "premise: one command of four chunks"
        );
        place_bytes(&storage, &control, &record, &altered(&record, index));
        let fill = beside_a_fill.then(|| {
            let (reservation, set) = write_set(&storage, &mut volume, 1);
            let buffer = arena.acquire(PoolKind::ReceiveWrite).expect("free");
            write(&mut volume, set, buffer, 0).expect("submitted");
            (reservation, set)
        });
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        until_handed(&mut volume, &control, &mut out);
        let before = volume.report().validated_bytes;
        assert_eq!(take_all(&mut taker), 4, "one call a chunk");
        let ended = finish(&mut volume, &control, op, 0, &mut out, None);
        let case = format!("chunk {index}, beside a fill: {beside_a_fill}");
        assert_eq!(
            ended.status,
            Some(ReadStatus::ChunkMismatch { index }),
            "{case}"
        );
        let upto = record.layout.chunk(index).expect("in range").start;
        assert_eq!(ended.bytes, record.payload[..upto as usize], "{case}");
        let whole: Vec<Range<u64>> = (index > 0).then_some(0..upto).into_iter().collect();
        assert_eq!(ended.ranges, whole, "{case}");
        let report = volume.report();
        assert_eq!(
            (report.chunk_mismatch, report.header_mismatch),
            (1, 0),
            "{case}"
        );
        assert_eq!(
            report.validated_bytes, before,
            "the owner folded a handed chunk: {case}"
        );
        assert_eq!(
            (free(&arena), volume.hit_jobs_out()),
            (BUFFERS, 0),
            "{case}"
        );
        assert!(volume.read_drained(op), "{case}");
        if let Some((_reservation, set)) = fill {
            assert!(
                volume.write_progress(set).expect("live").is_ready(),
                "{case}"
            );
        }
    }
}

#[test]
fn a_handed_hit_completes_with_its_payload_and_the_owner_folds_its_header_alone() {
    let storage = storage();
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = hit(0, 5 * WINDOW + 900, 60);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    let mut out = Vec::with_capacity(8);
    let ended = finish(&mut volume, &control, op, 0, &mut out, Some(&mut taker));
    assert_eq!(ended.status, Some(ReadStatus::Complete));
    assert_eq!(ended.bytes, record.payload);
    assert_eq!(
        volume.report().validated_bytes,
        record.layout.header_bytes() as u64,
        "both commands' chunks went to the taker"
    );
    assert_eq!((free(&arena), volume.hit_jobs_out()), (BUFFERS, 0));
    assert!(!taker.take_one(), "every job was taken whole");
}

#[test]
fn a_hit_below_the_least_bytes_and_a_command_whose_chunks_lie_in_one_unit_take_no_job() {
    let storage = storage();
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let small = hit(0, 4095, 61);
    let tail = hit(8, 5 * WINDOW - 132, 62);
    assert_eq!(
        tail.layout.header_bytes(),
        132,
        "premise: the record ends with its fifth window"
    );
    let mut out = Vec::with_capacity(8);

    place(&storage, &control, &small);
    let op = volume.read_raw(&small.read, NEVER).expect("admitted");
    let mut jobs = 0;
    let mut ended = None;
    for _ in 0..16 {
        step(&mut volume, &control, 0, &mut out);
        jobs += volume.hit_jobs_out();
        ended = ended.or(dones(&mut out).first().map(|done| done.1));
    }
    assert_eq!(
        (ended, jobs),
        (Some(ReadStatus::Complete), 0),
        "4,095 bytes stay with the owner"
    );
    assert!(!taker.take_one());
    let own = small.layout.header_bytes() as u64 + 4095;
    assert_eq!(volume.report().validated_bytes, own);
    assert!(volume.read_drained(op));

    place(&storage, &control, &tail);
    let op = volume.read_raw(&tail.read, NEVER).expect("admitted");
    until_handed(&mut volume, &control, &mut out);
    assert_eq!(take_all(&mut taker), 4, "the first command's four chunks");
    let ended = finish(&mut volume, &control, op, 0, &mut out, None);
    assert_eq!(
        ended.status,
        Some(ReadStatus::Complete),
        "the last command needs no taker"
    );
    assert_eq!(ended.bytes, tail.payload);
    assert_eq!(
        volume.report().validated_bytes,
        own + 132 + u64::from(WINDOW),
        "the owner folds the header and the one chunk of the second command"
    );
}

fn taker_of(volume: &mut TestVolume<'_, '_>) -> HitTaker {
    let mut budget = crate::storage::EngineBudget::new(1 << 20);
    let taker = volume
        .check_hits_apart(1, &mut budget)
        .expect("the volume's one taker")
        .remove(0);
    assert!(budget.used() > 0, "the ring is charged");
    taker
}

fn lent_bytes(volume: &TestVolume<'_, '_>, op: ReadOp) -> Option<Vec<u8>> {
    let record = volume.reads.get(op.slot, op.generation)?;
    Some(record.lent.as_ref()?.held().bytes().to_vec())
}

#[derive(Debug, Clone, Copy)]
enum End {
    Cancel,
    Deadline,
    Lost,
}

fn a_read_ended_with_its_job_out_keeps_its_record_and_bytes_until_the_job_is_back(end: End) {
    const DEADLINE: u64 = 10;
    let storage = storage();
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = hit(0, 15000, 70);
    place(&storage, &control, &record);
    let (deadline, now, status) = match end {
        End::Cancel => (NEVER, 0, ReadStatus::Cancelled),
        End::Deadline => (DEADLINE, DEADLINE, ReadStatus::TimedOut),
        End::Lost => (NEVER, 0, ReadStatus::Lost),
    };
    let op = volume.read_raw(&record.read, deadline).expect("admitted");
    let mut out = Vec::with_capacity(8);
    until_handed(&mut volume, &control, &mut out);
    if matches!(end, End::Cancel) {
        assert_eq!(volume.cancel_read(op), Ok(()));
    }
    let lost = matches!(end, End::Lost);
    if lost {
        let gone = SubmitRefusal {
            reason: RefusalReason::DeviceGone,
            code: None,
        };
        assert!(
            control.try_refuse_next(gone).is_ok(),
            "the next submit meets a gone device"
        );
        let other = hit(8, 3000, 79);
        assert_eq!(volume.read_raw(&other.read, NEVER), Err(ReadRefusal::Lost));
        assert!(volume.is_lost());
    }
    step(&mut volume, &control, now, &mut out);
    assert_eq!(
        dones(&mut out),
        [(op, status)],
        "{end:?}: the end comes in the tick it came in before"
    );
    let arrived = lent_bytes(&volume, op).expect("the ended read keeps its bytes");
    assert_eq!(arrived, record.bytes[..arrived.len()], "{end:?}");
    assert!(arrived.len() >= record.layout.record_len() as usize);
    let held = |volume: &TestVolume<'_, '_>| {
        (volume.read_drained(op), free(&arena), volume.hit_jobs_out())
    };
    assert_eq!(held(&volume), (false, BUFFERS - 1, 1), "{end:?}");
    for seed in 0..if lost { 0 } else { u64::from(BUFFERS) } {
        let other = hit(8, 3000, 71 + seed);
        place(&storage, &control, &other);
        let next = volume.read_raw(&other.read, NEVER).expect("the other slot");
        let ended = finish(&mut volume, &control, next, now, &mut out, None);
        assert_eq!(ended.status, Some(ReadStatus::Complete), "{end:?}");
        assert_eq!(ended.bytes, other.payload);
        assert_eq!(
            lent_bytes(&volume, op).as_deref(),
            Some(&arrived[..]),
            "{end:?}"
        );
        assert_eq!(held(&volume), (false, BUFFERS - 1, 1), "{end:?}");
    }
    assert_eq!(
        take_all(&mut taker),
        4,
        "the thread read the bytes after the read's end"
    );
    step(&mut volume, &control, now, &mut out);
    assert!(out.is_empty(), "{end:?}: the job's return frees silently");
    assert_eq!(held(&volume), (true, BUFFERS, 0), "{end:?}");
    if lost {
        return;
    }
    let again = volume
        .read_raw(&record.read, NEVER)
        .expect("the slot is free again");
    let ended = finish(
        &mut volume,
        &control,
        again,
        now,
        &mut out,
        Some(&mut taker),
    );
    assert_eq!(ended.status, Some(ReadStatus::Complete));
    assert_eq!(ended.bytes, record.payload);
}

#[test]
fn a_cancelled_read_keeps_its_record_and_bytes_until_its_job_is_back() {
    a_read_ended_with_its_job_out_keeps_its_record_and_bytes_until_the_job_is_back(End::Cancel);
}

#[test]
fn a_read_on_a_lost_volume_keeps_its_record_and_bytes_until_its_job_is_back() {
    a_read_ended_with_its_job_out_keeps_its_record_and_bytes_until_the_job_is_back(End::Lost);
}

#[test]
fn a_read_past_its_deadline_keeps_its_record_and_bytes_until_its_job_is_back() {
    a_read_ended_with_its_job_out_keeps_its_record_and_bytes_until_the_job_is_back(End::Deadline);
}

#[test]
fn a_released_volume_keeps_a_buffer_whose_job_is_out_and_frees_it_once_the_taker_dropped() {
    for dropped in [false, true] {
        let storage = storage();
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut taker = Some(taker_of(&mut volume));
        let record = hit(0, 15000, 80);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        until_handed(&mut volume, &control, &mut out);
        let _ = volume.close();
        for _ in 0..4 {
            step(&mut volume, &control, 0, &mut out);
        }
        assert!(
            dones(&mut out).is_empty(),
            "the stop ends no read whose job is out"
        );
        assert_eq!(
            (volume.read_drained(op), free(&arena)),
            (false, BUFFERS - 1)
        );
        if dropped {
            taker = None;
        }
        let released = volume.release().map_err(|kept| kept.1);
        assert!(released.is_ok(), "{released:?}");
        assert_eq!(free(&arena), if dropped { BUFFERS } else { BUFFERS - 1 });
        if let Some(taker) = taker.as_mut() {
            assert_eq!(
                take_all(taker),
                4,
                "the taker reads the bytes behind the release"
            );
        }
    }
}

#[test]
fn a_volume_without_a_checking_thread_folds_every_chunk_in_its_turn_within_the_byte_budget() {
    #[derive(Debug, Clone, Copy)]
    enum Without {
        NeverAsked,
        TakerDropped,
        TakerDroppedWithTheJobOut,
    }
    for without in [
        Without::NeverAsked,
        Without::TakerDropped,
        Without::TakerDroppedWithTheJobOut,
    ] {
        let storage = storage();
        let arena = arena();
        let tick = TickConfig {
            validate_bytes: 3000,
            ..TICK
        };
        let (mut volume, control) = attach(&storage, &arena, tick);
        let mut taker = match without {
            Without::NeverAsked => None,
            _ => Some(taker_of(&mut volume)),
        };
        if matches!(without, Without::TakerDropped) {
            taker = None;
        }
        let record = hit(0, 15000, 90);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        if matches!(without, Without::TakerDroppedWithTheJobOut) {
            until_handed(&mut volume, &control, &mut out);
            assert!(
                taker.as_mut().is_some_and(HitTaker::take_one),
                "one chunk of four"
            );
            taker = None;
        }
        let (mut ticks, mut last, mut status, mut bytes) = (
            Vec::new(),
            volume.report().validated_bytes,
            None,
            Vec::new(),
        );
        for _ in 0..64 {
            step(&mut volume, &control, 0, &mut out);
            let now = volume.report().validated_bytes;
            if now > last {
                ticks.push(now - last);
            }
            last = now;
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { chunk, .. } => bytes.extend_from_slice(chunk.bytes()),
                    ReadEvent::Done { status: ended, .. } => status = Some(ended),
                }
            }
            if status.is_some() {
                break;
            }
        }
        drop(taker);
        assert_eq!(status, Some(ReadStatus::Complete), "{without:?}");
        assert_eq!(bytes, record.payload, "{without:?}");
        let header = record.layout.header_bytes() as u64;
        let expected: Vec<u64> = match without {
            Without::TakerDroppedWithTheJobOut => vec![3000; 5],
            _ => [3000; 5]
                .into_iter()
                .chain([(header + 15000) % 3000])
                .collect(),
        };
        assert!(volume.read_drained(op), "{without:?}");
        assert_eq!(ticks, expected, "{without:?}: the turns' folded bytes");
        assert_eq!(
            (free(&arena), volume.hit_jobs_out()),
            (BUFFERS, 0),
            "{without:?}"
        );
    }
}

struct Bytes(Vec<u8>);

// SAFETY: The tests only read the `Vec`'s bytes. Moving the `Vec` preserves their heap address.
unsafe impl Arrived for Bytes {
    fn arrived(&self) -> &[u8] {
        &self.0
    }
}

fn settled(lent: &Lent<Bytes>, hits: &mut HitChecks) -> Option<Vec<u32>> {
    match lent.settle(hits) {
        Settled::Back(back) => Some(
            back.sums
                .iter()
                .map(|sum| sum.load(std::sync::atomic::Ordering::Relaxed))
                .collect(),
        ),
        Settled::Out => None,
        Settled::Free | Settled::Ended => panic!("the taker lives and a job was handed over"),
    }
}

#[test]
fn the_taker_folds_one_chunk_a_call_in_the_order_of_the_hand_overs_and_a_job_is_back_at_its_own_last_count()
 {
    let crc = Crc32c::detect();
    let (mut hits, mut taker) = HitChecks::one(2, 1, 3, crc).expect("a ring");
    let bytes = |seed: u8| Bytes((0..25u8).map(|at| at.wrapping_mul(7) ^ seed).collect());
    let sums = |lent: &Lent<Bytes>, range: std::ops::Range<usize>| -> Vec<u32> {
        let bytes = &lent.held().0[range];
        vec![
            crc.checksum(&bytes[..4]),
            crc.checksum(&bytes[4..14]),
            crc.checksum(&bytes[14..20]),
        ]
    };
    let (first, second) = (Lent::new(bytes(1)), Lent::new(bytes(2)));
    assert!(!taker.take_one(), "an empty ring");
    assert!(first.hand(&mut hits, 3..23, 4, 10, None));
    assert!(second.hand(&mut hits, 5..25, 4, 10, None));
    assert!(!first.hand(&mut hits, 3..23, 4, 10, None), "one job a hold");
    assert_eq!(hits.out(), 2);
    let mut back = None;
    for taken in 0..6 {
        if back.is_none() {
            back = settled(&first, &mut hits);
        }
        assert_eq!(back.is_some(), taken >= 3, "{taken} calls");
        assert_eq!(hits.out(), if taken >= 3 { 1 } else { 2 }, "{taken} calls");
        assert!(settled(&second, &mut hits).is_none(), "{taken} calls");
        assert!(taker.take_one());
    }
    assert_eq!(back, Some(sums(&first, 3..23)));
    assert!(!taker.take_one(), "two jobs of three chunks");
    assert_eq!(settled(&second, &mut hits), Some(sums(&second, 5..25)));
    assert_eq!(hits.out(), 0);
    drop(first.into_held());

    let third = Lent::new(bytes(3));
    assert!(third.hand(&mut hits, 3..23, 4, 10, None));
    assert!(
        settled(&third, &mut hits).is_none(),
        "the earlier job's count reads as out"
    );
    assert!(taker.take_one() && taker.take_one());
    assert!(settled(&third, &mut hits).is_none(), "two chunks of three");
    assert!(taker.take_one());
    assert_eq!(settled(&third, &mut hits), Some(sums(&third, 3..23)));
}

#[test]
fn a_ring_of_one_place_refuses_a_second_job_and_a_range_outside_the_bytes_and_more_chunks_than_its_row()
 {
    let (mut hits, _taker) = HitChecks::one(1, 1, 2, Crc32c::detect()).expect("a ring");
    let hold = || -> Lent<Bytes> { Lent::new(Bytes(vec![0; 16])) };
    let (first, second) = (hold(), hold());
    assert!(
        !first.hand(&mut hits, 0..17, 8, 8, None),
        "past the arrived bytes"
    );
    assert!(
        !first.hand(&mut hits, 0..16, 4, 4, None),
        "four chunks for a row of two"
    );
    assert!(!first.hand(&mut hits, 0..0, 8, 8, None), "an empty range");
    assert_eq!(hits.out(), 0);
    assert!(first.hand(&mut hits, 0..16, 8, 8, None));
    assert!(
        !second.hand(&mut hits, 0..16, 8, 8, None),
        "the place holds a job"
    );
    assert_eq!(hits.out(), 1);
    assert!(first.is_out() && !second.is_out());
}

#[test]
fn the_taker_moves_to_another_thread_and_folds_there() {
    fn sendable<T: Send + 'static>(taker: T) -> T {
        taker
    }
    let crc = Crc32c::detect();
    let (mut hits, taker) = HitChecks::one(1, 1, 2, crc).expect("a ring");
    let lent: Lent<Bytes> = Lent::new(Bytes((0..32u8).collect()));
    assert!(lent.hand(&mut hits, 0..32, 16, 16, None));
    let mut taker = sendable(taker);
    let thread = std::thread::spawn(move || {
        let mut taken = 0;
        while taker.take_one() {
            taken += 1;
        }
        taken
    });
    assert_eq!(thread.join().expect("the taker's thread"), 2);
    let ended = match lent.settle(&mut hits) {
        Settled::Back(back) => Some(
            back.sums
                .iter()
                .map(|sum| sum.load(std::sync::atomic::Ordering::Relaxed))
                .collect::<Vec<_>>(),
        ),
        _ => None,
    };
    let bytes = &lent.held().0;
    assert_eq!(
        ended,
        Some(vec![crc.checksum(&bytes[..16]), crc.checksum(&bytes[16..])]),
        "a job the thread finished ahead of its end is back, not ended"
    );
}

#[test]
fn a_volume_gives_its_taker_once_and_charges_the_ring_to_a_budget_that_holds_it() {
    use super::ChecksApartRefusal;
    let storage = storage();
    let arena = arena();
    let (mut volume, _control) = attach(&storage, &arena, TICK);
    let mut short = crate::storage::EngineBudget::new(64);
    let refused = volume.check_hits_apart(1, &mut short).err();
    assert!(
        matches!(refused, Some(ChecksApartRefusal::Budget(_))),
        "{refused:?}"
    );
    assert_eq!(short.used(), 0, "a refusal charges nothing");
    let mut budget = crate::storage::EngineBudget::new(1 << 20);
    let takers = volume
        .check_hits_apart(1, &mut budget)
        .expect("a taker after a refusal");
    let used = budget.used();
    assert!(used >= 2 * 128 + 2 * 4 * 4, "{used} bytes");
    let again = volume.check_hits_apart(1, &mut budget).err();
    assert_eq!(again, Some(ChecksApartRefusal::Given));
    assert_eq!(budget.used(), used);
    drop(takers);
}

fn two_commands(seed: u64) -> Record {
    let record = record(0, 0, 3 * CHUNK + 100, SESSION, seed);
    assert_eq!(
        record.layout.chunk_count(),
        4,
        "premise: two commands of two chunks each"
    );
    record
}

fn until_both_handed<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    op: ReadOp,
    out: &mut Vec<ReadEvent<'a>>,
) {
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    for _ in 0..8 {
        step(volume, control, 0, out);
        assert!(out.is_empty(), "an event left ahead of the chunks' sums");
        if volume.hit_jobs_out() == 2 {
            return;
        }
    }
    panic!(
        "the command ahead was not handed over beside the first: {} out",
        volume.hit_jobs_out()
    );
}

#[derive(Debug, PartialEq, Eq)]
enum Left {
    Bytes(Range<u64>),
    End(ReadStatus),
}

fn left(out: &mut Vec<ReadEvent<'_>>, of: ReadOp) -> Vec<Left> {
    let events = out.iter().filter_map(|event| match event {
        ReadEvent::Chunk { op, range, .. } => (*op == of).then(|| Left::Bytes(range.clone())),
        ReadEvent::Done { op, status, .. } => (*op == of).then_some(Left::End(*status)),
    });
    events.collect()
}

#[test]
fn two_hits_whose_four_commands_are_checked_ahead_of_one_call_leave_whole_in_that_call() {
    let storage = storage_shared_reading_ahead(2, 4);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let first = two_commands(150);
    let units = u64::from(first.read.locator.len_units());
    let second = record(units, 0, 3 * CHUNK + 100, SESSION, 151);
    let ops = [&first, &second].map(|record| {
        place(&storage, &control, record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        assert_eq!(volume.grant_read(op), Ok(Grant::Added));
        op
    });
    let mut out = Vec::with_capacity(8);
    for _ in 0..8 {
        step(&mut volume, &control, 0, &mut out);
    }
    assert_eq!((volume.hit_jobs_out(), out.len()), (4, 0), "premise");
    assert_eq!(take_all(&mut taker), 8);
    step(&mut volume, &control, 0, &mut out);
    let third = first.layout.chunk(2).expect("in range").start;
    let whole = first.payload.len() as u64;
    for op in ops {
        let expected = [
            Left::Bytes(0..third),
            Left::Bytes(third..whole),
            Left::End(ReadStatus::Complete),
        ];
        assert_eq!(left(&mut out, op), expected, "{op:?}");
    }
}

#[test]
fn a_hit_of_four_checked_commands_leaves_in_one_call_and_waits_where_the_events_have_no_room() {
    for (room, calls) in [(8, vec![5]), (4, vec![3, 2]), (2, vec![1, 1, 1, 2])] {
        let storage = storage_reading_ahead_by(2, 3);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut taker = taker_of(&mut volume);
        let record = record(0, 0, 7 * CHUNK + 100, SESSION, 160);
        assert_eq!(record.layout.chunk_count(), 8, "premise: four commands");
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        for _ in 0..3 {
            let _ = volume.grant_read(op);
            for _ in 0..4 {
                step(&mut volume, &control, 0, &mut Vec::with_capacity(8));
            }
        }
        assert_eq!(volume.hit_jobs_out(), 4, "premise");
        assert_eq!(take_all(&mut taker), 8);
        let mut bytes = Vec::new();
        for (call, events) in calls.into_iter().enumerate() {
            let mut out = Vec::with_capacity(room);
            step(&mut volume, &control, 0, &mut out);
            assert_eq!(out.len(), events, "room {room}, call {call}");
            for event in out {
                if let ReadEvent::Chunk { chunk, .. } = event {
                    bytes.extend_from_slice(chunk.bytes());
                }
            }
        }
        assert_eq!(bytes, record.payload, "room {room}");
        assert_eq!((free(&arena), volume.hit_jobs_out()), (BUFFERS, 0));
    }
}

#[test]
fn both_commands_of_a_hit_are_handed_over_as_they_land_and_the_hit_ends_behind_its_last_check() {
    let storage = storage_reading_ahead(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = two_commands(100);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    let mut out = Vec::with_capacity(8);
    until_both_handed(&mut volume, &control, op, &mut out);
    assert_eq!(free(&arena), BUFFERS - 2);
    assert_eq!(take_all(&mut taker), 4, "one pass over both commands");
    let ended = finish(&mut volume, &control, op, 0, &mut out, None);
    assert_eq!(ended.status, Some(ReadStatus::Complete));
    assert_eq!(ended.bytes, record.payload);
    let third = record.layout.chunk(2).expect("in range").start;
    assert_eq!(
        ended.ranges,
        [0..third, third..record.payload.len() as u64],
        "each command's chunks leave behind its own compare, in the commands' order"
    );
    assert!(!taker.take_one(), "the second command took no later job");
    assert_eq!(
        volume.report().validated_bytes,
        record.layout.header_bytes() as u64
    );
    assert_eq!((free(&arena), volume.hit_jobs_out()), (BUFFERS, 0));
}

#[test]
fn a_chunk_altered_in_either_command_ends_the_hit_there_and_the_other_command_s_job_comes_back() {
    for index in [0, 3] {
        let storage = storage_reading_ahead(2);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut taker = taker_of(&mut volume);
        let record = two_commands(101 + u64::from(index));
        place_bytes(&storage, &control, &record, &altered(&record, index));
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        until_both_handed(&mut volume, &control, op, &mut out);
        assert_eq!(take_all(&mut taker), 4);
        let ended = finish(&mut volume, &control, op, 0, &mut out, None);
        assert_eq!(
            ended.status,
            Some(ReadStatus::ChunkMismatch { index }),
            "chunk {index}"
        );
        let upto = record.layout.chunk(index).expect("in range").start as usize;
        assert_eq!(ended.bytes, record.payload[..upto], "chunk {index}");
        step(&mut volume, &control, 0, &mut out);
        assert!(out.is_empty());
        assert_eq!(
            (volume.read_drained(op), free(&arena), volume.hit_jobs_out()),
            (true, BUFFERS, 0),
            "chunk {index}"
        );
        assert_eq!(volume.report().chunk_mismatch, 1);
    }
}

fn takers_of(volume: &mut TestVolume<'_, '_>) -> [HitTaker; 2] {
    let mut budget = crate::storage::EngineBudget::new(1 << 20);
    let takers = volume.check_hits_apart(2, &mut budget);
    let takers = takers.expect("a taker for each thread").try_into();
    takers.ok().expect("two threads")
}

#[test]
fn two_threads_take_a_command_each_of_one_hit_and_no_byte_leaves_ahead_of_its_own_command_s_sums() {
    for (altered_at, first) in [
        (None, 0),
        (None, 1),
        (Some(0), 0),
        (Some(0), 1),
        (Some(3), 0),
        (Some(3), 1),
    ] {
        let case = format!("chunk {altered_at:?} altered, thread {first} ends first");
        let storage = storage_reading_ahead(2);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut takers = takers_of(&mut volume);
        let record = two_commands(120);
        let bytes = altered_at.map_or(record.bytes.clone(), |at| altered(&record, at));
        place_bytes(&storage, &control, &record, &bytes);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        until_both_handed(&mut volume, &control, op, &mut out);
        assert_eq!(take_all(&mut takers[first]), 2, "{case}: one command");
        step(&mut volume, &control, 0, &mut out);
        let third = record.layout.chunk(2).expect("in range").start as usize;
        let left: usize = (out.iter())
            .map(|event| match event {
                ReadEvent::Chunk { chunk, .. } => chunk.bytes().len(),
                ReadEvent::Done { .. } => 0,
            })
            .sum();
        let sound = first == 0 && altered_at != Some(0);
        assert_eq!(left, if sound { third } else { 0 }, "{case}");
        assert_eq!(take_all(&mut takers[1 - first]), 2, "{case}: the other");
        let ended = finish(&mut volume, &control, op, 0, &mut out, None);
        let (status, upto) = match altered_at {
            None => (ReadStatus::Complete, record.payload.len()),
            Some(index) => {
                let start = record.layout.chunk(index).expect("in range").start;
                (ReadStatus::ChunkMismatch { index }, start as usize)
            }
        };
        assert_eq!(ended.status, Some(status), "{case}");
        assert_eq!(ended.bytes, record.payload[..upto], "{case}");
        step(&mut volume, &control, 0, &mut out);
        assert!(out.is_empty(), "{case}");
        assert_eq!(
            (volume.read_drained(op), free(&arena), volume.hit_jobs_out()),
            (true, BUFFERS, 0),
            "{case}"
        );
        assert_eq!(
            volume.report().validated_bytes,
            record.layout.header_bytes() as u64,
            "{case}: the owner folded the header alone"
        );
    }
}

#[test]
fn a_thread_that_ends_with_one_of_a_hit_s_two_commands_leaves_that_command_to_the_owner() {
    for living in [0, 1] {
        for begun in [0, 1] {
            let case = format!("thread {living} lives, the other folded {begun} chunks");
            let storage = storage_reading_ahead(2);
            let arena = arena();
            let (mut volume, control) = attach(&storage, &arena, TICK);
            let [one, two] = takers_of(&mut volume);
            let (mut lives, mut ends) = if living == 0 { (one, two) } else { (two, one) };
            let record = two_commands(130);
            place(&storage, &control, &record);
            let op = volume.read_raw(&record.read, NEVER).expect("admitted");
            let mut out = Vec::with_capacity(8);
            until_both_handed(&mut volume, &control, op, &mut out);
            assert_eq!(take_all(&mut lives), 2, "{case}");
            assert_eq!((0..begun).filter(|_| ends.take_one()).count(), begun);
            drop(ends);
            let ended = finish(&mut volume, &control, op, 0, &mut out, None);
            assert_eq!(ended.status, Some(ReadStatus::Complete), "{case}");
            assert_eq!(ended.bytes, record.payload, "{case}");
            let third = record.layout.chunk(2).expect("in range").start as usize;
            let alone = [record.payload.len() - third, third][living];
            let header = record.layout.header_bytes();
            let folded = volume.report().validated_bytes;
            assert_eq!(folded, (header + alone) as u64, "{case}");
            assert_eq!((free(&arena), volume.hit_jobs_out()), (BUFFERS, 0));

            let op = volume.read_raw(&record.read, NEVER).expect("admitted");
            let ended = finish(&mut volume, &control, op, 0, &mut out, Some(&mut lives));
            assert_eq!(ended.status, Some(ReadStatus::Complete), "{case}");
            assert_eq!(ended.bytes, record.payload, "{case}");
            assert_eq!(
                volume.report().validated_bytes - folded,
                header as u64,
                "{case}: the living thread takes both commands of the next hit"
            );
        }
    }
}

#[test]
fn a_hit_cancelled_with_one_thread_s_command_back_keeps_the_other_s_bytes_until_that_thread_lets_go()
 {
    for first in [0, 1] {
        let storage = storage_reading_ahead(2);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut takers = takers_of(&mut volume);
        let record = two_commands(140);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        until_both_handed(&mut volume, &control, op, &mut out);
        assert_eq!(take_all(&mut takers[first]), 2);
        assert!(takers[1 - first].take_one(), "one chunk of the other's two");
        assert_eq!(volume.cancel_read(op), Ok(()));
        for _ in 0..3 {
            step(&mut volume, &control, 0, &mut out);
        }
        assert_eq!(dones(&mut out), [(op, ReadStatus::Cancelled)]);
        let held = |volume: &TestVolume<'_, '_>| {
            (volume.read_drained(op), free(&arena), volume.hit_jobs_out())
        };
        assert_eq!(held(&volume), (false, BUFFERS - 1, 1), "thread {first}");
        assert_eq!(take_all(&mut takers[1 - first]), 1);
        step(&mut volume, &control, 0, &mut out);
        assert!(out.is_empty());
        assert_eq!(held(&volume), (true, BUFFERS, 0), "thread {first}");
    }
}

#[test]
fn a_hit_on_two_threads_ends_with_its_own_bytes_behind_an_invalidation_and_no_eviction_takes_it() {
    use crate::storage::owner_fixture::{Device, arena, held_units, invalidate};
    use crate::storage::publish_tests::key;
    for (evicts, first) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let case = format!("evicts {evicts}, thread {first} ends first");
        let storage = crate::storage::owner_fixture::storage_reading_ahead(4);
        let buffers = arena(8);
        let mut dev = Device::new(&storage, &buffers);
        let mut takers = takers_of(&mut dev.volume);
        let payload = crate::storage::writable_tests::bytes(3 * 8192 + 15, 9);
        let lease = crate::storage::hit_tests::published(&storage, &mut dev, &key(1), 0, &payload);
        let id = lease.id();
        let (idle, units) = (free(&buffers), held_units(&storage, id));
        let op = dev.volume.read(lease, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        until_both_handed(&mut dev.volume, &dev.control, op, &mut out);
        assert_eq!(take_all(&mut takers[first]), 2, "{case}");
        if evicts {
            let mut budget = crate::storage::WorkBudget::new(1 << 16);
            let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
            let passed = step.commit.is_none() && step.blocked_by_readers_or_io;
            assert!(passed, "{case}: {step:?}");
        } else {
            invalidate(&storage, &key(1)).unwrap();
        }
        for _ in 0..3 {
            crate::storage::attempt_tests::service(&storage);
        }
        let held = (free(&buffers), dev.volume.hit_jobs_out());
        assert_eq!(held, (idle - 2, 2), "{case}: no hold ends with its key");
        assert_eq!(held_units(&storage, id), units, "{case}: nor its place");
        assert_eq!(take_all(&mut takers[1 - first]), 2, "{case}");
        let ended = finish(&mut dev.volume, &dev.control, op, 0, &mut out, None);
        assert_eq!(ended.status, Some(ReadStatus::Complete), "{case}");
        assert!(ended.bytes == payload, "{case}: the hit's own bytes");
        let held = (free(&buffers), dev.volume.hit_jobs_out());
        assert_eq!(held, (idle, 0), "{case}");
    }
}

#[test]
fn a_job_goes_to_the_thread_that_owes_the_fewest_bytes_of_hits_and_uploads_and_past_a_full_or_ended_one()
 {
    let started = HitChecks::start(3, 6, 1, 1, Crc32c::detect());
    let (mut hits, mut takers) = started.expect("three rings of two places");
    hits.uploads_owe([0, 30, 0].into_iter());
    let owed = |hits: &HitChecks| hits.owed().collect::<Vec<_>>();
    let mut lents = Vec::new();
    for (len, expected) in [
        (20, [20, 0, 0]),
        (25, [20, 0, 25]),
        (4, [24, 0, 25]),
        (3, [24, 3, 25]),
        (1, [24, 4, 25]),
        (2, [24, 4, 27]),
    ] {
        let lent = Lent::<_>::new(Bytes(vec![len as u8; len]));
        assert!(lent.hand(&mut hits, 0..len, len as u32, 1, None));
        assert_eq!(owed(&hits), expected, "behind {len} bytes");
        lents.push(lent);
    }
    let refused = Lent::<_>::new(Bytes(vec![0; 9]));
    assert!(!refused.hand(&mut hits, 0..9, 9, 1, None), "six places");
    let taken: Vec<u32> = takers.iter_mut().map(take_all).collect();
    assert_eq!(taken, [2, 2, 2]);
    assert!(lents.iter().all(|lent| settled(lent, &mut hits).is_some()));
    assert_eq!((owed(&hits), hits.out()), (vec![0; 3], 0));
    drop(takers.remove(0));
    assert!(refused.hand(&mut hits, 0..9, 9, 1, None));
    assert_eq!(owed(&hits), [0, 9, 0], "the first thread ended");
    assert_eq!(take_all(&mut takers[0]), 1);
    assert!(settled(&refused, &mut hits).is_some());
}

#[test]
fn a_command_is_cut_from_96_kib_on_at_the_fragment_s_edge_nearest_to_its_middle() {
    for (at, len, expected) in [
        (0, 98_303, None),
        (0, 98_304, Some(49_152)),
        (0, 130_924, Some(65_536)),
        (130_924, 110_087, Some(57_492)),
        (130_924, 98_303, None),
        (3, 98_304, Some(49_149)),
    ] {
        assert_eq!(cut(at, len), expected, "{len} bytes from byte {at} on");
    }
}

#[test]
fn a_job_cut_at_any_byte_is_back_behind_both_threads_with_the_checksum_of_each_whole_chunk() {
    let crc = Crc32c::detect();
    let bytes: Vec<u8> = (0..29u8).map(|at| at.wrapping_mul(37) ^ 0x5a).collect();
    let sums = [0..4, 4..14, 14..24, 24..29].map(|chunk| crc.checksum(&bytes[chunk]));
    let started = HitChecks::start(2, 2, 1, 4, crc);
    let (mut hits, mut takers) = started.expect("two rings of one place");
    for cut in 1..29 {
        for first in [0, 1] {
            let case = format!("cut at {cut}, thread {first} ends first");
            let lent = Lent::<_>::new(Bytes(bytes.clone()));
            assert!(lent.hand_two(&mut hits, 0..29, 4, 10, None, cut));
            let owed: Vec<u64> = hits.owed().collect();
            assert_eq!(owed, [cut as u64, 29 - cut as u64], "{case}");
            assert_eq!(hits.out(), 2, "{case}");
            for taker in [first, 1 - first] {
                assert!(!lent.is_back(&hits), "{case}");
                assert_eq!(settled(&lent, &mut hits), None, "{case}");
                assert!(take_all(&mut takers[taker]) > 0, "{case}");
            }
            assert!(lent.is_back(&hits), "{case}");
            assert_eq!(settled(&lent, &mut hits), Some(sums.to_vec()), "{case}");
            assert_eq!((hits.owed().sum::<u64>(), hits.out()), (0, 0), "{case}");
        }
    }
    for cut in [0, 29, 30] {
        let lent = Lent::<_>::new(Bytes(bytes.clone()));
        assert!(!lent.hand_two(&mut hits, 0..29, 4, 10, None, cut), "{cut}");
        assert_eq!((hits.owed().sum::<u64>(), hits.out()), (0, 0), "{cut}");
    }
}

#[test]
fn a_job_is_cut_only_where_two_threads_owe_no_byte_of_hits_or_uploads_and_both_take_jobs() {
    let hold = || Lent::<_>::new(Bytes(vec![7; 20]));
    let two = |lent: &Lent<Bytes>, hits: &mut HitChecks| {
        let out = hits.out();
        let handed = lent.hand_two(hits, 0..20, 5, 5, None, 8);
        assert_eq!(hits.out() - out, if handed { 2 } else { 0 });
        handed.then(|| hits.owed().collect::<Vec<_>>())
    };
    let one = |lent: &Lent<Bytes>, hits: &mut HitChecks| {
        assert!(lent.hand(hits, 0..20, 5, 5, None));
        hits.owed().collect::<Vec<_>>()
    };
    let started = HitChecks::start(3, 6, 1, 4, Crc32c::detect());
    let (mut hits, mut takers) = started.expect("three rings of two places");
    hits.uploads_owe([0, 1, 0].into_iter());
    let lents: Vec<Lent<Bytes>> = (0..4).map(|_| hold()).collect();
    let past = two(&lents[0], &mut hits);
    assert_eq!(past, Some(vec![8, 0, 12]), "past the upload");
    hits.uploads_owe([0; 3].into_iter());
    assert_eq!(two(&lents[1], &mut hits), None, "one thread is idle");
    assert_eq!(one(&lents[1], &mut hits), [8, 20, 12], "and takes it whole");
    assert!(take_all(&mut takers[0]) > 0 && take_all(&mut takers[1]) > 0);
    let ended = two(&lents[2], &mut hits);
    assert_eq!(ended, Some(vec![16, 32, 12]), "their last jobs ended");
    assert!(takers.iter_mut().all(|taker| take_all(taker) > 0));
    assert_eq!(two(&lents[3], &mut hits), None, "two rings are full");
    assert_eq!(one(&lents[3], &mut hits), [0, 0, 32]);
    assert!(take_all(&mut takers[2]) > 0);
    assert!(lents.iter().all(|lent| settled(lent, &mut hits).is_some()));
    drop(takers.remove(0));
    let next = hold();
    assert_eq!(
        two(&next, &mut hits),
        Some(vec![0, 8, 12]),
        "past the ended"
    );
    assert!(takers.iter_mut().all(|taker| take_all(taker) > 0));
    assert!(settled(&next, &mut hits).is_some());
    drop(takers.remove(0));
    let last = hold();
    assert_eq!(two(&last, &mut hits), None, "one ring's thread lives");
    assert_eq!(one(&last, &mut hits), [0, 0, 20]);

    let started = HitChecks::start(2, 2, 1, 3, Crc32c::detect());
    let (mut hits, _takers) = started.expect("two rings of three chunks a job");
    assert_eq!(
        two(&hold(), &mut hits),
        None,
        "four chunks for a row of three"
    );
}

#[test]
fn a_thread_that_ends_with_its_half_of_a_job_ends_the_job_once_the_other_thread_let_go() {
    for ends in [0, 1] {
        for begun in [false, true] {
            let case = format!("thread {ends} ends, its half begun: {begun}");
            let started = HitChecks::start(2, 2, 1, 4, Crc32c::detect());
            let (mut hits, mut takers) = started.expect("two rings");
            let lent = Lent::<_>::new(Bytes(vec![9; 40]));
            assert!(lent.hand_two(&mut hits, 0..40, 10, 10, None, 20));
            let mut ended = takers.remove(ends);
            assert!(!begun || ended.take_one(), "{case}");
            drop(ended);
            assert!(matches!(lent.settle(&mut hits), Settled::Out), "{case}");
            assert_eq!(take_all(&mut takers[0]), 2, "{case}");
            assert!(!lent.is_back(&hits), "{case}");
            assert!(matches!(lent.settle(&mut hits), Settled::Ended), "{case}");
            assert_eq!((hits.owed().sum::<u64>(), hits.out()), (0, 0), "{case}");
            drop(lent.into_held());
        }
    }
}

const READ: u32 = 128 * 1024;
const HALF: u64 = 57_344;

fn wide_storage() -> Storage<TestPlatform> {
    let (chunks, body) = (RecordConfig { chunk_len: CHUNK }, 241_011);
    let units = sized_units(chunks, body) * crate::storage::IO_UNIT;
    storage_edited(units, (2, 2, 1), chunks, body, |_| {}).expect("valid")
}

fn wide_volume<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    threads: usize,
) -> (TestVolume<'s, 'a>, SimControl, Vec<HitTaker>) {
    let device = crate::storage::volume_fixture::device_with(7, READ);
    let authority = crate::storage::ServingAuthority::fixture();
    let (mut volume, control) = attach_over(storage, arena, TICK, authority, device);
    let mut budget = crate::storage::EngineBudget::new(1 << 20);
    let takers = volume.check_hits_apart(threads, &mut budget);
    (volume, control, takers.expect("a taker for each thread"))
}

fn cut_command(seed: u64) -> Record {
    let record = record(0, 0, 120_000, SESSION, seed);
    let straddles = record.layout.chunk(7).expect("fifteen chunks");
    assert!(
        record.layout.chunk_count() == 15 && straddles.start < HALF && HALF < straddles.end,
        "premise: one command, cut inside its eighth chunk"
    );
    record
}

fn until_jobs<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
) -> (u32, Vec<u64>) {
    for _ in 0..8 {
        step(volume, control, 0, out);
        assert!(out.is_empty(), "an event left ahead of the chunks' sums");
        if volume.hit_jobs_out() > 0 {
            break;
        }
    }
    (volume.hit_jobs_out(), volume.hit_bytes_owed().collect())
}

#[test]
fn a_hit_of_a_command_below_96_kib_is_one_job_beside_three_idle_threads_and_a_longer_one_is_two() {
    for (body, jobs, owed) in [
        (4_096, 1, [4_096, 0, 0]),
        (16_384, 1, [16_384, 0, 0]),
        (65_536, 1, [65_536, 0, 0]),
        (98_303, 1, [98_303, 0, 0]),
        (98_304, 2, [49_152, 49_152, 0]),
        (120_000, 2, [HALF, 120_000 - HALF, 0]),
    ] {
        let storage = wide_storage();
        let arena = arena_with_reads(BUFFERS, READ);
        let (mut volume, control, mut takers) = wide_volume(&storage, &arena, 3);
        let record = record(0, 0, body, SESSION, 170);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        let laid = until_jobs(&mut volume, &control, &mut out);
        assert_eq!(laid, (jobs, owed.to_vec()), "{body} bytes");
        let taken = takers
            .iter_mut()
            .filter_map(|taker| (take_all(taker) > 0).then_some(1));
        assert_eq!(taken.sum::<u32>(), jobs, "{body} bytes: threads at work");
        let ended = finish(&mut volume, &control, op, 0, &mut out, None);
        assert_eq!(ended.status, Some(ReadStatus::Complete), "{body} bytes");
        assert!(ended.bytes == record.payload, "{body} bytes");
        assert_eq!((free(&arena), volume.hit_jobs_out()), (BUFFERS, 0));
    }
}

#[test]
fn no_byte_of_a_cut_command_leaves_ahead_of_both_halves_and_a_wrong_half_ends_it_in_either_order() {
    let wrong = [
        None,
        Some(3),
        Some(HALF - 1),
        Some(HALF),
        Some(HALF + 9_000),
    ];
    for (wrong, first) in wrong.into_iter().flat_map(|at| [(at, 0), (at, 1)]) {
        let case = format!("byte {wrong:?} altered, thread {first} ends first");
        let storage = wide_storage();
        let arena = arena_with_reads(BUFFERS, READ);
        let (mut volume, control, mut takers) = wide_volume(&storage, &arena, 2);
        let record = cut_command(171);
        let mut bytes = record.bytes.clone();
        if let Some(at) = wrong {
            bytes[record.layout.header_bytes() + at as usize] ^= 0x10;
        }
        place_bytes(&storage, &control, &record, &bytes);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        let laid = until_jobs(&mut volume, &control, &mut out);
        assert_eq!(laid, (2, vec![HALF, 120_000 - HALF]), "{case}");
        assert_eq!(take_all(&mut takers[first]), 8, "{case}: one half");
        for _ in 0..3 {
            step(&mut volume, &control, 0, &mut out);
        }
        assert!(out.is_empty(), "{case}: an event left behind one half");
        let held = (free(&arena), volume.hit_jobs_out());
        assert_eq!(held, (BUFFERS - 1, 2), "{case}");
        assert_eq!(take_all(&mut takers[1 - first]), 8, "{case}: the other");
        let ended = finish(&mut volume, &control, op, 0, &mut out, None);
        let chunk = |at: u64| {
            let mut chunks = (0..15).map(|index| (index, record.layout.chunk(index).unwrap()));
            chunks.find(|(_, chunk)| chunk.contains(&at)).expect("held")
        };
        let (status, upto) = match wrong.map(chunk) {
            None => (ReadStatus::Complete, 120_000),
            Some((index, chunk)) => (ReadStatus::ChunkMismatch { index }, chunk.start as usize),
        };
        assert_eq!(ended.status, Some(status), "{case}");
        assert!(ended.bytes == record.payload[..upto], "{case}");
        step(&mut volume, &control, 0, &mut out);
        assert!(out.is_empty(), "{case}: one verdict");
        let held = (volume.read_drained(op), free(&arena), volume.hit_jobs_out());
        assert_eq!(held, (true, BUFFERS, 0), "{case}");
        let folded = volume.report().validated_bytes;
        assert_eq!(folded, record.layout.header_bytes() as u64, "{case}");
    }
}

#[test]
fn a_cut_command_s_buffer_stays_with_its_ended_read_until_both_threads_let_go() {
    let ends = [End::Cancel, End::Deadline, End::Lost];
    for (end, first) in ends.into_iter().flat_map(|end| [(end, 0), (end, 1)]) {
        let case = format!("{end:?}, thread {first} lets go first");
        let storage = wide_storage();
        let arena = arena_with_reads(BUFFERS, READ);
        let (mut volume, control, mut takers) = wide_volume(&storage, &arena, 2);
        let record = cut_command(172);
        place(&storage, &control, &record);
        let (deadline, now, status) = match end {
            End::Cancel => (NEVER, 0, ReadStatus::Cancelled),
            End::Deadline => (10, 10, ReadStatus::TimedOut),
            End::Lost => (NEVER, 0, ReadStatus::Lost),
        };
        let op = volume.read_raw(&record.read, deadline).expect("admitted");
        let mut out = Vec::with_capacity(8);
        assert_eq!(until_jobs(&mut volume, &control, &mut out).0, 2, "{case}");
        match end {
            End::Cancel => assert_eq!(volume.cancel_read(op), Ok(())),
            End::Deadline => {}
            End::Lost => {
                let gone = SubmitRefusal {
                    reason: RefusalReason::DeviceGone,
                    code: None,
                };
                assert!(control.try_refuse_next(gone).is_ok(), "{case}");
                let refused = volume.read_raw(&record.read, NEVER);
                assert_eq!(refused, Err(ReadRefusal::Lost), "{case}");
            }
        }
        step(&mut volume, &control, now, &mut out);
        assert_eq!(dones(&mut out), [(op, status)], "{case}");
        let held = |volume: &TestVolume<'_, '_>| {
            (volume.read_drained(op), free(&arena), volume.hit_jobs_out())
        };
        for taker in [first, 1 - first] {
            assert_eq!(held(&volume), (false, BUFFERS - 1, 2), "{case}");
            let bytes = lent_bytes(&volume, op).expect("the ended read keeps its bytes");
            assert!(bytes == record.bytes[..bytes.len()], "{case}");
            assert_eq!(take_all(&mut takers[taker]), 8, "{case}");
            step(&mut volume, &control, now, &mut out);
            assert!(out.is_empty(), "{case}: a job's return frees silently");
        }
        assert_eq!(held(&volume), (true, BUFFERS, 0), "{case}");
    }
}

#[test]
fn a_released_volume_frees_a_cut_command_s_buffer_only_where_both_threads_ended() {
    for (dropped, freed) in [(vec![], 0), (vec![0], 0), (vec![1], 0), (vec![0, 1], 1)] {
        let storage = wide_storage();
        let arena = arena_with_reads(BUFFERS, READ);
        let (mut volume, control, takers) = wide_volume(&storage, &arena, 2);
        let record = cut_command(173);
        place(&storage, &control, &record);
        volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        assert_eq!(until_jobs(&mut volume, &control, &mut out).0, 2);
        let _ = volume.close();
        for _ in 0..4 {
            step(&mut volume, &control, 0, &mut out);
        }
        assert!(dones(&mut out).is_empty(), "{dropped:?}");
        let mut takers: Vec<_> = takers.into_iter().map(Some).collect();
        for at in &dropped {
            takers[*at] = None;
        }
        assert!(volume.release().is_ok(), "{dropped:?}");
        assert_eq!(free(&arena), BUFFERS - 1 + freed, "{dropped:?} ended");
        for taker in takers.iter_mut().flatten() {
            assert_eq!(take_all(taker), 8, "behind the release: {dropped:?}");
        }
    }
}

#[test]
fn a_thread_that_ends_with_its_half_leaves_the_command_to_the_owner_behind_the_other_half() {
    for (ends, begun) in [(0, 0), (0, 3), (1, 0), (1, 3)] {
        let case = format!("thread {ends} ends behind {begun} chunks");
        let storage = wide_storage();
        let arena = arena_with_reads(BUFFERS, READ);
        let (mut volume, control, mut takers) = wide_volume(&storage, &arena, 2);
        let record = cut_command(174);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        assert_eq!(until_jobs(&mut volume, &control, &mut out).0, 2, "{case}");
        let mut ended = takers.remove(ends);
        assert_eq!((0..begun).filter(|_| ended.take_one()).count(), begun);
        drop(ended);
        for _ in 0..3 {
            step(&mut volume, &control, 0, &mut out);
        }
        assert!(out.is_empty() && volume.hit_jobs_out() == 2, "{case}");
        let header = record.layout.header_bytes() as u64;
        assert_eq!(volume.report().validated_bytes, header, "{case}");
        assert_eq!(take_all(&mut takers[0]), 8, "{case}");
        let read = finish(&mut volume, &control, op, 0, &mut out, None);
        assert_eq!(read.status, Some(ReadStatus::Complete), "{case}");
        assert!(read.bytes == record.payload, "{case}");
        let folded = volume.report().validated_bytes;
        assert_eq!(folded, header + 120_000, "{case}: the owner's own check");
        assert_eq!((free(&arena), volume.hit_jobs_out()), (BUFFERS, 0));

        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        let laid = until_jobs(&mut volume, &control, &mut out);
        assert_eq!(laid.0, 1, "{case}: one thread left, one job");
        let read = finish(&mut volume, &control, op, 0, &mut out, takers.first_mut());
        assert_eq!(read.status, Some(ReadStatus::Complete), "{case}");
        let again = volume.report().validated_bytes - folded;
        assert_eq!(again, header, "{case}");
    }
}

#[test]
fn a_cut_hit_ends_with_its_own_bytes_behind_an_invalidation_and_no_eviction_takes_it() {
    use crate::storage::owner_fixture::{Shape, held_units, invalidate, sequence_storage_for_puts};
    for (evicts, first) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let case = format!("evicts {evicts}, thread {first} ends first");
        let shape = Shape {
            units: 960,
            slots: 8,
        };
        let storage = sequence_storage_for_puts(33 * CHUNK as usize, shape, (6, 2, 6));
        let buffers = crate::storage::volume_fixture::arena_sized(8, READ, 8);
        let (volume, control) =
            crate::storage::volume_fixture::attach_with(&storage, &buffers, READ);
        let mut dev = Device { volume, control };
        let mut takers = takers_of(&mut dev.volume);
        let payload = crate::storage::writable_tests::bytes(120_000, 9);
        let lease = crate::storage::hit_tests::published(&storage, &mut dev, &key(1), 0, &payload);
        let id = lease.id();
        let (idle, units) = (free(&buffers), held_units(&storage, id));
        let op = dev.volume.read(lease, NEVER).expect("admitted");
        let mut out = Vec::with_capacity(8);
        let laid = until_jobs(&mut dev.volume, &dev.control, &mut out);
        assert_eq!(laid, (2, vec![HALF, 120_000 - HALF]), "{case}");
        assert_eq!(take_all(&mut takers[first]), 8, "{case}");
        if evicts {
            let mut budget = crate::storage::WorkBudget::new(1 << 16);
            let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
            let passed = step.commit.is_none() && step.blocked_by_readers_or_io;
            assert!(passed, "{case}: {step:?}");
        } else {
            invalidate(&storage, &key(1)).unwrap();
        }
        for _ in 0..3 {
            crate::storage::attempt_tests::service(&storage);
            step(&mut dev.volume, &dev.control, 0, &mut out);
        }
        assert!(out.is_empty(), "{case}");
        let held = (free(&buffers), dev.volume.hit_jobs_out());
        assert_eq!(held, (idle - 1, 2), "{case}: no hold ends with its key");
        assert_eq!(held_units(&storage, id), units, "{case}: nor its place");
        assert_eq!(take_all(&mut takers[1 - first]), 8, "{case}");
        let ended = finish(&mut dev.volume, &dev.control, op, 0, &mut out, None);
        assert_eq!(ended.status, Some(ReadStatus::Complete), "{case}");
        assert!(ended.bytes == payload, "{case}: the hit's own bytes");
        let held = (free(&buffers), dev.volume.hit_jobs_out());
        assert_eq!(held, (idle, 0), "{case}");
    }
}
#[test]
fn a_cancelled_hit_keeps_the_bytes_of_both_commands_until_each_job_is_back() {
    let storage = storage_reading_ahead(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = two_commands(110);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    let mut out = Vec::with_capacity(8);
    until_both_handed(&mut volume, &control, op, &mut out);
    assert_eq!(volume.cancel_read(op), Ok(()));
    step(&mut volume, &control, 0, &mut out);
    assert_eq!(dones(&mut out), [(op, ReadStatus::Cancelled)]);
    let held = |volume: &TestVolume<'_, '_>| {
        (volume.read_drained(op), free(&arena), volume.hit_jobs_out())
    };
    assert_eq!(held(&volume), (false, BUFFERS - 2, 2));
    let ahead = |volume: &TestVolume<'_, '_>| -> Option<Vec<u8>> {
        let record = volume.reads.get(op.slot, op.generation)?;
        match &record.ahead.iter().next()?.arrived {
            Some(Ok(lent)) => Some(lent.held().bytes().to_vec()),
            _ => None,
        }
    };
    let first = lent_bytes(&volume, op).expect("the first command's bytes");
    let second = ahead(&volume).expect("the bytes of the command ahead");
    assert_eq!(first, record.bytes[..first.len()]);
    assert_eq!(second, record.bytes[first.len()..][..second.len()]);
    assert!(taker.take_one() && taker.take_one(), "the first job");
    step(&mut volume, &control, 0, &mut out);
    assert!(out.is_empty());
    assert_eq!(
        held(&volume),
        (false, BUFFERS - 1, 1),
        "the second job is still out"
    );
    assert_eq!(ahead(&volume), Some(second));
    assert_eq!(take_all(&mut taker), 2);
    step(&mut volume, &control, 0, &mut out);
    assert!(out.is_empty());
    assert_eq!(held(&volume), (true, BUFFERS, 0));
}

#[test]
fn a_cancel_between_the_two_commands_terminals_keeps_the_first_command_s_bytes_at_the_checker() {
    let storage = storage_reading_ahead(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = two_commands(120);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    let second = last_submitted(&control);
    control.hold(second);
    let mut out = Vec::with_capacity(8);
    until_handed(&mut volume, &control, &mut out);
    assert!(taker.take_one(), "the checker is inside the first job");
    assert_eq!(volume.cancel_read(op), Ok(()));
    step(&mut volume, &control, 0, &mut out);
    assert_eq!(dones(&mut out), [(op, ReadStatus::Cancelled)]);
    let pool = |arena: &BufferArena<TestPlatform>| {
        let pool = arena.report(PoolKind::ReadResponse);
        (pool.free, pool.quarantined)
    };
    let first = lent_bytes(&volume, op).expect("the first command's bytes stay");
    assert_eq!(first, record.bytes[..first.len()]);
    assert_eq!(
        (pool(&arena), volume.hit_jobs_out(), volume.read_drained(op)),
        ((BUFFERS - 2, 1), 1, false),
        "one buffer at the checker and one at the drive"
    );
    control.release(second);
    for _ in 0..4 {
        step(&mut volume, &control, 0, &mut out);
    }
    assert!(out.is_empty(), "the late terminal frees silently");
    assert_eq!(
        (pool(&arena), volume.hit_jobs_out(), volume.read_drained(op)),
        ((BUFFERS - 1, 0), 1, false),
        "the second command's buffer is back and the first job is still out"
    );
    assert_eq!(lent_bytes(&volume, op), Some(first));
    assert!(taker.take_one(), "the first job's second chunk");
    assert!(!taker.take_one(), "the cancelled command ahead took no job");
    step(&mut volume, &control, 0, &mut out);
    assert!(out.is_empty());
    assert_eq!(
        (pool(&arena), volume.hit_jobs_out(), volume.read_drained(op)),
        ((BUFFERS, 0), 0, true)
    );
}

#[test]
fn a_command_that_lands_ahead_of_the_current_one_is_handed_over_at_its_terminal_and_outlives_a_cancel()
 {
    let storage = storage_reading_ahead(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = record(0, 0, 5 * CHUNK + 100, SESSION, 130);
    assert_eq!(
        record.layout.chunk_count(),
        6,
        "premise: three commands of two chunks each"
    );
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    let second = last_submitted(&control);
    control.hold(second);
    let mut out = Vec::with_capacity(8);
    until_handed(&mut volume, &control, &mut out);
    assert_eq!(take_all(&mut taker), 2);
    step(&mut volume, &control, 0, &mut out);
    assert_eq!(out.drain(..).count(), 1, "the first command's chunks");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    until_handed(&mut volume, &control, &mut out);
    let pool = |arena: &BufferArena<TestPlatform>| {
        let pool = arena.report(PoolKind::ReadResponse);
        (pool.free, pool.quarantined)
    };
    assert_eq!(
        pool(&arena),
        (BUFFERS - 2, 0),
        "the second command is at the drive and the third at the checker"
    );
    let ahead = |volume: &TestVolume<'_, '_>| -> Option<Vec<u8>> {
        let record = volume.reads.get(op.slot, op.generation)?;
        record.ahead.iter().find_map(|ahead| match &ahead.arrived {
            Some(Ok(lent)) => Some(lent.held().bytes().to_vec()),
            _ => None,
        })
    };
    let third = ahead(&volume).expect("the third command's bytes");
    assert_eq!(third, record.bytes[4 * CHUNK as usize..][..third.len()]);
    assert_eq!(volume.cancel_read(op), Ok(()));
    step(&mut volume, &control, 0, &mut out);
    assert_eq!(dones(&mut out), [(op, ReadStatus::Cancelled)]);
    assert_eq!(
        (pool(&arena), volume.hit_jobs_out(), volume.read_drained(op)),
        ((BUFFERS - 2, 1), 1, false)
    );
    control.release(second);
    for _ in 0..4 {
        step(&mut volume, &control, 0, &mut out);
    }
    assert!(out.is_empty(), "the late terminal frees silently");
    assert_eq!(
        (pool(&arena), volume.hit_jobs_out(), volume.read_drained(op)),
        ((BUFFERS - 1, 0), 1, false),
        "the third command's job is still out"
    );
    assert_eq!(ahead(&volume), Some(third));
    assert_eq!(take_all(&mut taker), 2);
    step(&mut volume, &control, 0, &mut out);
    assert!(out.is_empty());
    assert_eq!(
        (pool(&arena), volume.hit_jobs_out(), volume.read_drained(op)),
        ((BUFFERS, 0), 0, true)
    );
}

#[test]
fn a_thread_whose_last_job_ended_owes_no_byte_of_a_job_the_owner_has_yet_to_take_back() {
    let started = HitChecks::start(2, 4, 1, 1, Crc32c::detect());
    let (mut hits, mut takers) = started.expect("two rings of two places");
    let mut lents = Vec::new();
    let mut hand = |hits: &mut HitChecks, len: usize| {
        let lent = Lent::<_>::new(Bytes(vec![3; len]));
        assert!(lent.hand(hits, 0..len, len as u32, 1, None));
        lents.push(lent);
        hits.owed().collect::<Vec<_>>()
    };
    assert_eq!(hand(&mut hits, 20), [20, 0]);
    assert_eq!(hand(&mut hits, 4), [20, 4]);
    assert_eq!(take_all(&mut takers[0]), 1);
    assert_eq!(hits.owed().collect::<Vec<_>>(), [0, 4], "the first ended");
    assert_eq!(hand(&mut hits, 1), [21, 4], "and takes the next job");
    assert_eq!(hits.out(), 3, "premise: the owner took no result");
    assert!(takers.iter_mut().all(|taker| take_all(taker) == 1));
    assert_eq!(hits.owed().sum::<u64>(), 0);
    assert!(lents.iter().all(|lent| settled(lent, &mut hits).is_some()));
}

#[test]
fn a_job_covers_a_command_of_its_own_length_first_chunk_offset_and_whole_length_alone() {
    let started = HitChecks::one(1, 1, 3, Crc32c::detect());
    let (mut hits, mut taker) = started.expect("a ring");
    let noted = Noted {
        note: [1; 6],
        at: 100,
        total: 500,
    };
    for note in [Some(noted), None] {
        let lent = Lent::<_>::new(Bytes(vec![5; 20]));
        assert!(lent.hand(&mut hits, 0..20, 8, 8, note));
        assert_eq!(take_all(&mut taker), 3);
        let Settled::Back(back) = lent.settle(&mut hits) else {
            panic!("the job is back");
        };
        assert!(back.covers(&(100..120), 8, 500));
        assert!(!back.covers(&(100..119), 8, 500), "another length");
        assert!(!back.covers(&(100..120), 7, 500), "another first chunk");
        let bare = note.is_none();
        assert_eq!(back.covers(&(104..124), 8, 500), bare, "another offset");
        assert_eq!(
            back.covers(&(100..120), 8, 501),
            bare,
            "another whole length"
        );
    }
}

const THREE_READS: usize = 5 * 8192 + 4;

fn published_hit<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    len: usize,
) -> (ExtentLease<'s, TestPlatform>, Vec<u8>) {
    let payload = crate::storage::writable_tests::bytes(len, 9);
    let lease = crate::storage::hit_tests::published(storage, dev, &key(1), 0, &payload);
    (lease, payload)
}

/// Starts a hit of three reads with the terminal of read `late` held at the drive.
fn read_with_one_late<'s>(
    dev: &mut Device<'s, '_>,
    lease: ExtentLease<'s, TestPlatform>,
    (late, deadline): (usize, u64),
) -> (ReadOp, CommandToken) {
    let op = dev.volume.read(lease, deadline).expect("admitted");
    let mut tokens = vec![last_submitted(&dev.control)];
    for _ in 0..2 {
        assert_eq!(dev.volume.grant_read(op), Ok(Grant::Added));
        tokens.push(last_submitted(&dev.control));
    }
    assert!(tokens[0] != tokens[1] && tokens[1] != tokens[2], "premise");
    dev.control.hold(tokens[late]);
    (op, tokens[late])
}

fn steps<'a>(dev: &mut Device<'_, 'a>, out: &mut Vec<ReadEvent<'a>>) {
    for _ in 0..4 {
        step(&mut dev.volume, &dev.control, 0, out);
    }
}

fn record_start(storage: &Storage<TestPlatform>, id: AllocationId) -> usize {
    let pool = storage.live_pool().expect("a live pool");
    crate::storage::volume_fixture::device_byte(storage, pool.records()[id.slot().0].locator())
}

fn header_of(len: usize) -> usize {
    let config = RecordConfig { chunk_len: CHUNK }.validate().expect("valid");
    config.layout(0, len as u32).header_bytes()
}

#[test]
fn each_read_of_a_hit_is_checked_when_it_ends_whichever_of_the_three_ends_last() {
    for late in 0..3 {
        let storage = crate::storage::owner_fixture::storage_reading_ahead_by(4, 2);
        let buffers = crate::storage::owner_fixture::arena(8);
        let mut dev = Device::new(&storage, &buffers);
        let mut taker = taker_of(&mut dev.volume);
        let (lease, payload) = published_hit(&storage, &mut dev, THREE_READS);
        let before = dev.volume.report().validated_bytes;
        let (op, token) = read_with_one_late(&mut dev, lease, (late, NEVER));
        let mut out = Vec::with_capacity(8);
        steps(&mut dev, &mut out);
        assert!(out.is_empty(), "read {late} late: no command is checked");
        assert_eq!(dev.volume.hit_jobs_out(), 2, "read {late} late");
        assert_eq!(
            take_all(&mut taker),
            4,
            "read {late} late: two chunks a read"
        );
        steps(&mut dev, &mut out);
        assert_eq!(
            out.len(),
            late,
            "read {late} late: the reads ahead of it left"
        );
        let kept = dev.volume.hit_jobs_out() as usize;
        assert_eq!(kept, 2 - late, "read {late} late: the ones behind it stay");
        dev.control.release(token);
        for _ in 0..2 {
            step(&mut dev.volume, &dev.control, 0, &mut out);
        }
        assert_eq!(out.len(), late, "read {late} late: its own check is out");
        assert_eq!(
            take_all(&mut taker),
            2,
            "read {late} late: its chunks alone"
        );
        let mut bytes: Vec<u8> = Vec::new();
        for event in &out {
            if let ReadEvent::Chunk { chunk, .. } = event {
                bytes.extend_from_slice(chunk.bytes());
            }
        }
        out.clear();
        let ended = finish(&mut dev.volume, &dev.control, op, 0, &mut out, None);
        assert_eq!(ended.status, Some(ReadStatus::Complete), "read {late} late");
        bytes.extend(ended.bytes);
        assert!(bytes == payload, "read {late} late: the hit's own bytes");
        let folded = dev.volume.report().validated_bytes - before;
        assert_eq!(folded, header_of(THREE_READS) as u64, "read {late} late");
        assert_eq!((free(&buffers), dev.volume.hit_jobs_out()), (8, 0));
    }
}

#[test]
fn a_wrong_chunk_or_header_ends_a_hit_whose_later_reads_were_checked_ahead_of_the_header() {
    for (wrong, back) in [
        (None, true),
        (None, false),
        (Some(2), true),
        (Some(3), true),
        (Some(4), true),
        (Some(5), true),
    ] {
        let case = format!("chunk {wrong:?} or else the header, its jobs back first: {back}");
        let storage = crate::storage::owner_fixture::storage_reading_ahead_by(4, 2);
        let buffers = crate::storage::owner_fixture::arena(8);
        let mut dev = Device::new(&storage, &buffers);
        let mut taker = taker_of(&mut dev.volume);
        let (lease, payload) = published_hit(&storage, &mut dev, THREE_READS);
        let start = record_start(&storage, lease.id());
        let at = wrong.map_or(40, |index| index * CHUNK as usize + 20);
        let header = header_of(THREE_READS);
        let old = if at < header { 0 } else { payload[at - header] };
        dev.control.write_device(start + at, &[old ^ 0x40]);
        let (op, token) = read_with_one_late(&mut dev, lease, (0, NEVER));
        let mut out = Vec::with_capacity(8);
        steps(&mut dev, &mut out);
        assert_eq!(dev.volume.hit_jobs_out(), 2, "{case}");
        if back {
            assert_eq!(take_all(&mut taker), 4, "{case}");
        }
        steps(&mut dev, &mut out);
        assert!(out.is_empty(), "{case}: no event ahead of the header");
        dev.control.release(token);
        let ended = finish(
            &mut dev.volume,
            &dev.control,
            op,
            0,
            &mut out,
            back.then_some(&mut taker),
        );
        match (ended.status, wrong) {
            (Some(ReadStatus::HeaderMismatch(_)), None) => assert!(ended.bytes.is_empty()),
            (Some(ReadStatus::ChunkMismatch { index }), Some(wrong)) => {
                assert_eq!(index as usize, wrong, "{case}");
                let upto = wrong * CHUNK as usize - header;
                assert!(ended.bytes == payload[..upto], "{case}");
            }
            (status, _) => panic!("{case}: {status:?}"),
        }
        steps(&mut dev, &mut out);
        assert!(out.is_empty(), "{case}: one end");
        if !back {
            let held = (free(&buffers), dev.volume.hit_jobs_out());
            assert_eq!(held, (6, 2), "{case}: the thread reads both buffers");
            assert_eq!(take_all(&mut taker), 4, "{case}");
            steps(&mut dev, &mut out);
        }
        let held = (free(&buffers), dev.volume.hit_jobs_out());
        assert_eq!(
            (dev.volume.read_drained(op), held),
            (true, (8, 0)),
            "{case}"
        );
    }
}

#[test]
fn a_header_that_names_another_length_than_the_table_s_leaves_each_read_checked_ahead_to_the_owner()
{
    for named in [THREE_READS - 8, THREE_READS + 8] {
        let case = format!("{named} bytes named");
        let storage = crate::storage::owner_fixture::storage_reading_ahead_by(4, 2);
        let buffers = crate::storage::owner_fixture::arena(8);
        let mut dev = Device::new(&storage, &buffers);
        let mut taker = taker_of(&mut dev.volume);
        let (lease, mut payload) = published_hit(&storage, &mut dev, THREE_READS);
        payload.resize(named, 0x3c);
        let config = RecordConfig { chunk_len: CHUNK }.validate().expect("valid");
        let layout = config.layout(0, named as u32);
        let request = TestVolume::request(storage.live_pool().unwrap(), lease.id(), &key(1));
        let units = u64::from(request.locator.len_units());
        assert_eq!(layout.record_units(), units, "premise: the extent's units");
        let identity = RecordIdentity {
            key: request.key,
            allocation: request.allocation,
            session: request.session,
            version: request.version,
        };
        let mut record = vec![0; units as usize * crate::storage::IO_UNIT];
        record[layout.header_bytes()..][..named].copy_from_slice(&payload);
        let crc = Crc32c::detect();
        encode_header(crc, &layout, &identity, ExtentPosition::FIRST, &mut record).expect("fits");
        let start = record_start(&storage, lease.id());
        dev.control.write_device(start, &record);
        let before = dev.volume.report().validated_bytes;
        let (_, token) = read_with_one_late(&mut dev, lease, (0, NEVER));
        let (mut out, mut fold) = (Vec::with_capacity(8), Noting::default());
        for _ in 0..4 {
            noting_step(&mut dev.volume, &dev.control, &mut out, &mut fold);
        }
        assert_eq!(dev.volume.hit_jobs_out(), 2, "{case}");
        let mut echo = Echo::default();
        while taker.take_one_with(&mut echo) {}
        let told = THREE_READS as u64;
        assert!(echo.seen.iter().all(|seen| seen.2 == told), "{case}");
        dev.control.release(token);
        let mut bytes = Vec::new();
        let mut status = None;
        while status.is_none() {
            noting_step(&mut dev.volume, &dev.control, &mut out, &mut fold);
            while taker.take_one_with(&mut echo) {}
            for event in out.drain(..) {
                match event {
                    ReadEvent::Chunk { chunk, .. } => bytes.extend_from_slice(chunk.bytes()),
                    ReadEvent::Done { status: end, .. } => status = Some(end),
                }
            }
        }
        assert_eq!(status, Some(ReadStatus::Complete), "{case}");
        assert!(bytes == payload, "{case}: the header's length counts");
        let first = 2 * u64::from(CHUNK) - layout.header_bytes() as u64;
        let handed: Vec<_> = (fold.handed.iter())
            .map(|(_, range, ..)| (range.start, range.end))
            .collect();
        assert_eq!(
            handed,
            [(0, first)],
            "{case}: the first read's result alone"
        );
        let folded = dev.volume.report().validated_bytes - before;
        let own = layout.header_bytes() as u64 + named as u64 - first;
        assert_eq!(folded, own, "{case}: the owner checks the other two");
        assert_eq!((free(&buffers), dev.volume.hit_jobs_out()), (8, 0));
    }
}

#[test]
fn a_read_checked_ahead_of_the_header_carries_the_caller_s_note_its_place_and_the_whole_length() {
    let storage = crate::storage::owner_fixture::storage_reading_ahead_by(4, 2);
    let buffers = crate::storage::owner_fixture::arena(8);
    let mut dev = Device::new(&storage, &buffers);
    let mut taker = taker_of(&mut dev.volume);
    let (lease, _) = published_hit(&storage, &mut dev, THREE_READS);
    let (op, token) = read_with_one_late(&mut dev, lease, (0, NEVER));
    let (mut out, mut fold) = (Vec::with_capacity(8), Noting::default());
    for _ in 0..4 {
        noting_step(&mut dev.volume, &dev.control, &mut out, &mut fold);
    }
    let mut echo = Echo::default();
    while taker.take_one_with(&mut echo) {}
    let (header, whole) = (header_of(THREE_READS) as u64, THREE_READS as u64);
    let starts = [2, 3, 4, 5].map(|window| window * u64::from(CHUNK) - header);
    let seen: Vec<_> = (echo.seen.iter())
        .map(|seen| (seen.0, seen.1, seen.2))
        .collect();
    assert_eq!(seen, starts.map(|at| (Some(note_of(op)), at, whole)));
    dev.control.release(token);
    for _ in 0..4 {
        noting_step(&mut dev.volume, &dev.control, &mut out, &mut fold);
        while taker.take_one_with(&mut echo) {}
    }
    let ranges = [0..starts[0], starts[0]..starts[2], starts[2]..whole];
    let handed: Vec<_> = (fold.handed.into_iter())
        .map(|(of, range, note, result)| (of, note, range.start == result[0], range))
        .collect();
    assert_eq!(handed, ranges.map(|range| (op, note_of(op), true, range)));
}

#[test]
fn a_hit_with_reads_checked_ahead_of_the_header_keeps_each_buffer_until_its_thread_lets_go() {
    for end in [End::Cancel, End::Deadline, End::Lost] {
        let storage = crate::storage::owner_fixture::storage_reading_ahead_by(4, 2);
        let buffers = crate::storage::owner_fixture::arena(8);
        let mut dev = Device::new(&storage, &buffers);
        let mut taker = taker_of(&mut dev.volume);
        let (lease, _) = published_hit(&storage, &mut dev, THREE_READS);
        let other = lease.duplicate();
        let (deadline, now, status) = match end {
            End::Cancel => (NEVER, 0, ReadStatus::Cancelled),
            End::Deadline => (10, 10, ReadStatus::TimedOut),
            End::Lost => (NEVER, 0, ReadStatus::Lost),
        };
        let (op, token) = read_with_one_late(&mut dev, lease, (0, deadline));
        let mut out = Vec::with_capacity(8);
        steps(&mut dev, &mut out);
        assert_eq!(dev.volume.hit_jobs_out(), 2, "{end:?}");
        assert!(taker.take_one(), "{end:?}: the thread is inside a job");
        match end {
            End::Cancel => assert_eq!(dev.volume.cancel_read(op), Ok(())),
            End::Deadline => {}
            End::Lost => {
                let gone = SubmitRefusal {
                    reason: RefusalReason::DeviceGone,
                    code: None,
                };
                assert!(dev.control.try_refuse_next(gone).is_ok());
                assert!(dev.volume.read(other, NEVER).is_err());
            }
        }
        if !matches!(end, End::Lost) {
            step(&mut dev.volume, &dev.control, now, &mut out);
            assert_eq!(dones(&mut out), [(op, status)], "{end:?}");
        }
        dev.control.release(token);
        for _ in 0..4 {
            step(&mut dev.volume, &dev.control, now, &mut out);
        }
        if matches!(end, End::Lost) {
            assert_eq!(dones(&mut out), [(op, status)], "{end:?}");
        }
        assert!(out.is_empty(), "{end:?}");
        let held = |dev: &Device<'_, '_>| {
            let jobs = dev.volume.hit_jobs_out();
            (dev.volume.read_drained(op), free(&buffers), jobs)
        };
        assert_eq!(held(&dev), (false, 6, 2), "{end:?}: both jobs are out");
        assert!(taker.take_one());
        step(&mut dev.volume, &dev.control, now, &mut out);
        assert_eq!(held(&dev), (false, 7, 1), "{end:?}: one job is back");
        assert_eq!(take_all(&mut taker), 2);
        step(&mut dev.volume, &dev.control, now, &mut out);
        assert!(out.is_empty(), "{end:?}");
        assert_eq!(held(&dev), (true, 8, 0), "{end:?}");
    }
}

#[test]
fn a_hit_with_reads_checked_ahead_of_the_header_outlives_an_invalidation_an_eviction_and_a_stop() {
    for (evicts, stops) in [(false, false), (true, false), (false, true)] {
        let case = format!("evicts {evicts}, stops {stops}");
        let storage = crate::storage::owner_fixture::storage_reading_ahead_by(4, 2);
        let buffers = crate::storage::owner_fixture::arena(8);
        let mut dev = Device::new(&storage, &buffers);
        let mut taker = taker_of(&mut dev.volume);
        let (lease, payload) = published_hit(&storage, &mut dev, THREE_READS);
        let id = lease.id();
        let units = crate::storage::owner_fixture::held_units(&storage, id);
        let (op, token) = read_with_one_late(&mut dev, lease, (0, NEVER));
        let mut out = Vec::with_capacity(8);
        steps(&mut dev, &mut out);
        assert_eq!(dev.volume.hit_jobs_out(), 2, "{case}");
        if stops {
            let _ = dev.volume.close();
            dev.control.release(token);
            steps(&mut dev, &mut out);
            assert!(!dev.volume.read_drained(op), "{case}: its jobs are out");
            let Device { volume, control: _ } = dev;
            assert!(volume.release().is_ok(), "{case}");
            assert_eq!(free(&buffers), 5, "{case}: the thread reads three buffers");
            assert_eq!(take_all(&mut taker), 6, "{case}: behind the release");
            continue;
        }
        if evicts {
            let mut budget = crate::storage::WorkBudget::new(1 << 16);
            let step = storage.evict_step(&mut budget, |_, _| true).unwrap();
            let passed = step.commit.is_none() && step.blocked_by_readers_or_io;
            assert!(passed, "{case}: {step:?}");
        } else {
            crate::storage::owner_fixture::invalidate(&storage, &key(1)).unwrap();
        }
        for _ in 0..3 {
            crate::storage::attempt_tests::service(&storage);
        }
        steps(&mut dev, &mut out);
        assert!(out.is_empty(), "{case}");
        let held = crate::storage::owner_fixture::held_units(&storage, id);
        assert_eq!(
            (held, free(&buffers)),
            (units, 5),
            "{case}: its place stays"
        );
        assert_eq!(take_all(&mut taker), 4, "{case}");
        dev.control.release(token);
        let ended = finish(
            &mut dev.volume,
            &dev.control,
            op,
            0,
            &mut out,
            Some(&mut taker),
        );
        assert_eq!(ended.status, Some(ReadStatus::Complete), "{case}");
        assert!(ended.bytes == payload, "{case}: the hit's own bytes");
        assert_eq!(
            (free(&buffers), dev.volume.hit_jobs_out()),
            (8, 0),
            "{case}"
        );
    }
}

#[test]
fn a_hit_of_one_read_and_a_later_read_behind_a_busy_table_take_their_job_behind_the_header() {
    let storage = crate::storage::owner_fixture::storage_reading_ahead_by(4, 2);
    let buffers = crate::storage::owner_fixture::arena(8);
    let mut dev = Device::new(&storage, &buffers);
    let mut taker = taker_of(&mut dev.volume);
    let (lease, payload) = published_hit(&storage, &mut dev, 15_000);
    let op = dev.volume.read(lease, NEVER).expect("admitted");
    let token = last_submitted(&dev.control);
    dev.control.hold(token);
    let mut out = Vec::with_capacity(8);
    steps(&mut dev, &mut out);
    assert_eq!(dev.volume.hit_jobs_out(), 0, "no job without its bytes");
    dev.control.release(token);
    step(&mut dev.volume, &dev.control, 0, &mut out);
    assert_eq!(dev.volume.hit_jobs_out(), 1, "one job");
    assert_eq!(take_all(&mut taker), 2);
    let ended = finish(&mut dev.volume, &dev.control, op, 0, &mut out, None);
    assert_eq!(ended.status, Some(ReadStatus::Complete));
    assert!(ended.bytes == payload);
    assert!(!taker.take_one(), "no second job");
    assert!(crate::storage::owner_fixture::invalidate(&storage, &key(1)).is_ok());

    let (lease, payload) = published_hit(&storage, &mut dev, THREE_READS);
    let (op, token) = read_with_one_late(&mut dev, lease, (0, NEVER));
    let gate = storage.pool().try_lock_quiet().expect("a free gate");
    steps(&mut dev, &mut out);
    gate.release();
    assert_eq!(dev.volume.hit_jobs_out(), 0, "the gate was busy");
    dev.control.release(token);
    steps(&mut dev, &mut out);
    assert_eq!(dev.volume.hit_jobs_out(), 3, "each read behind the header");
    assert_eq!(take_all(&mut taker), 6);
    let ended = finish(&mut dev.volume, &dev.control, op, 0, &mut out, None);
    assert_eq!(ended.status, Some(ReadStatus::Complete));
    assert!(ended.bytes == payload);
}

#[derive(Default)]
struct Noting {
    full: bool,
    asked: Vec<ReadOp>,
    handed: Vec<(ReadOp, Range<u64>, HitNote, [u64; 3])>,
    folded: usize,
}

fn note_of(op: ReadOp) -> HitNote {
    [u64::from(op.slot) + 7, op.generation, 2, 3, 4, 5]
}

impl ChunkFold for Noting {
    fn fold(&mut self, _: ReadOp, _: u64, _: bool, bytes: &[u8], running: &mut RunningCrc) {
        self.folded += bytes.len();
        running.update(bytes);
    }

    fn note(&mut self, op: ReadOp) -> Option<HitNote> {
        self.asked.push(op);
        Some(note_of(op))
    }

    fn handed(
        &mut self,
        op: ReadOp,
        range: Range<u64>,
        note: &HitNote,
        result: &HitResult,
        _: Option<&HitResult>,
    ) {
        self.handed
            .push((op, range, *note, [result[0], result[1], result[81]]));
    }

    fn holds_another(&self) -> bool {
        !self.full
    }
}

#[derive(Default)]
struct Echo {
    seen: Vec<(Option<HitNote>, u64, u64, u32, u32, usize)>,
    first: u64,
}

impl HitFold for Echo {
    fn fold(&mut self, chunk: HitChunk<'_>, result: &mut HitResult) -> u32 {
        self.seen.push((
            chunk.note.copied(),
            chunk.at,
            chunk.total,
            chunk.part,
            chunk.parts,
            chunk.bytes.len(),
        ));
        if chunk.part == 0 {
            self.first = chunk.at;
        }
        if chunk.part + 1 == chunk.parts {
            (result[0], result[1], result[81]) = (self.first, chunk.total, 0xabc);
        }
        Crc32c::detect().checksum(chunk.bytes)
    }
}

fn until_one_out<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
    fold: &mut Noting,
) {
    for _ in 0..8 {
        if volume.hit_jobs_out() == 1 {
            break;
        }
        noting_step(volume, control, out, fold);
    }
    assert_eq!(volume.hit_jobs_out(), 1);
}

fn noting_step<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
    fold: &mut Noting,
) {
    control.tick(8);
    volume.poll_terminals(0, out);
    let _ = volume.poll_storage_folding(0, out, fold);
}

#[test]
fn a_caller_that_holds_no_second_result_gets_the_second_checked_command_in_its_next_call() {
    for (full, calls) in [(false, [3, 0]), (true, [1, 2])] {
        let storage = storage_reading_ahead(2);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut taker = taker_of(&mut volume);
        let record = two_commands(170);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, NEVER).expect("admitted");
        assert_eq!(volume.grant_read(op), Ok(Grant::Added));
        let mut out = Vec::with_capacity(8);
        let mut fold = Noting {
            full,
            ..Noting::default()
        };
        for _ in 0..8 {
            noting_step(&mut volume, &control, &mut out, &mut fold);
        }
        assert_eq!((volume.hit_jobs_out(), out.len()), (2, 0), "premise");
        while taker.take_one_with(&mut Echo::default()) {}
        for (call, events) in calls.into_iter().enumerate() {
            noting_step(&mut volume, &control, &mut out, &mut fold);
            assert_eq!(out.drain(..).count(), events, "full {full}, call {call}");
        }
        assert_eq!(fold.handed.len(), 2, "full {full}");
    }
}

#[test]
fn a_handed_command_carries_the_caller_s_note_and_its_result_comes_back_ahead_of_its_chunks() {
    let storage = storage_reading_ahead(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = two_commands(140);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    let (mut out, mut fold, mut echo) = (Vec::with_capacity(8), Noting::default(), Echo::default());
    for _ in 0..8 {
        noting_step(&mut volume, &control, &mut out, &mut fold);
        if volume.hit_jobs_out() == 2 {
            break;
        }
    }
    assert_eq!((volume.hit_jobs_out(), out.len()), (2, 0));
    assert_eq!(
        fold.asked,
        [op],
        "one note for the commands handed in one tick"
    );
    let mut taken = 0;
    while taker.take_one_with(&mut echo) {
        taken += 1;
    }
    assert_eq!(taken, 4);
    let chunk = |index: u32| record.layout.chunk(index).expect("in range");
    let total = record.payload.len() as u64;
    let note = Some(note_of(op));
    let seen: Vec<_> = (0..4)
        .map(|index| {
            let span = chunk(index);
            let len = (span.end - span.start) as usize;
            (note, span.start, total, index % 2, 2, len)
        })
        .collect();
    assert_eq!(
        echo.seen, seen,
        "each chunk with its note, its offset and its place in the job"
    );
    assert!(
        fold.handed.is_empty(),
        "a result waits for the owner's tick"
    );
    let (mut ranges, mut status) = (Vec::new(), None);
    for _ in 0..8 {
        noting_step(&mut volume, &control, &mut out, &mut fold);
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { range, .. } => {
                    assert_eq!(
                        fold.handed.get(ranges.len()).map(|handed| &handed.1),
                        Some(&range),
                        "the result of these chunks is in ahead of them"
                    );
                    ranges.push(range);
                }
                ReadEvent::Done { status: ended, .. } => status = Some(ended),
            }
        }
    }
    assert_eq!(status, Some(ReadStatus::Complete));
    let third = chunk(2).start;
    assert_eq!(ranges, [0..third, third..total]);
    assert_eq!(
        fold.handed,
        [
            (op, 0..third, note_of(op), [0, total, 0xabc]),
            (op, third..total, note_of(op), [third, total, 0xabc]),
        ]
    );
    assert_eq!(
        fold.folded, 0,
        "the owner's fold saw no byte of a handed command"
    );
}

#[test]
fn a_command_handed_over_at_its_terminal_carries_the_note_of_the_read_s_last_hand_over() {
    let storage = storage_reading_ahead(2);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let mut taker = taker_of(&mut volume);
    let record = record(0, 0, 5 * CHUNK + 100, SESSION, 141);
    assert_eq!(
        record.layout.chunk_count(),
        6,
        "premise: three commands of two chunks each"
    );
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, NEVER).expect("admitted");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    let second = last_submitted(&control);
    control.hold(second);
    let (mut out, mut fold, mut echo) = (Vec::with_capacity(8), Noting::default(), Echo::default());
    until_one_out(&mut volume, &control, &mut out, &mut fold);
    assert!(taker.take_one_with(&mut echo) && taker.take_one_with(&mut echo));
    noting_step(&mut volume, &control, &mut out, &mut fold);
    assert_eq!(out.drain(..).count(), 1, "the first command's chunks");
    assert_eq!(volume.grant_read(op), Ok(Grant::Added));
    until_one_out(&mut volume, &control, &mut out, &mut fold);
    assert!(out.is_empty());
    assert_eq!(
        fold.asked,
        [op],
        "the third command went over at its terminal, where no fold stands"
    );
    assert!(taker.take_one_with(&mut echo) && taker.take_one_with(&mut echo));
    let chunk = |index: u32| record.layout.chunk(index).expect("in range");
    let total = record.payload.len() as u64;
    let third: Vec<_> = [4, 5]
        .map(|index| {
            let span = chunk(index);
            let len = (span.end - span.start) as usize;
            (Some(note_of(op)), span.start, total, index - 4, 2, len)
        })
        .to_vec();
    assert_eq!(echo.seen[2..], third);
    control.release(second);
    let (mut ranges, mut status) = (Vec::new(), None);
    for _ in 0..16 {
        noting_step(&mut volume, &control, &mut out, &mut fold);
        while taker.take_one_with(&mut echo) {}
        for event in out.drain(..) {
            match event {
                ReadEvent::Chunk { range, .. } => ranges.push(range),
                ReadEvent::Done { status: ended, .. } => status = Some(ended),
            }
        }
    }
    assert_eq!(status, Some(ReadStatus::Complete));
    let (second, third) = (chunk(2).start, chunk(4).start);
    assert_eq!(ranges, [second..third, third..total]);
    let results: Vec<_> = fold
        .handed
        .iter()
        .map(|handed| (handed.1.clone(), handed.3[0]))
        .collect();
    assert_eq!(
        results,
        [
            (0..second, 0),
            (second..third, second),
            (third..total, third)
        ],
        "each command's result names its own first byte"
    );
    assert_eq!(fold.folded, 0);
}

#[test]
fn a_job_s_result_is_its_own_fold_s_and_a_fold_that_writes_none_leaves_it_empty() {
    let (mut hits, mut taker) = HitChecks::one(1, 1, 2, Crc32c::detect()).expect("a ring");
    let noted = |at: u64| Noted {
        note: [9, 8, 7, 6, 5, 4],
        at,
        total: 1000,
    };
    let result = |lent: &Lent<Bytes>, hits: &mut HitChecks| match lent.settle(hits) {
        Settled::Back(back) => (back.note.copied(), back.result()),
        _ => panic!("the job is back"),
    };
    let first: Lent<Bytes> = Lent::new(Bytes(vec![1; 32]));
    assert!(first.hand(&mut hits, 0..32, 16, 16, Some(noted(100))));
    let mut echo = Echo::default();
    assert!(taker.take_one_with(&mut echo) && taker.take_one_with(&mut echo));
    let (note, made) = result(&first, &mut hits);
    assert_eq!(note, Some([9, 8, 7, 6, 5, 4]));
    assert_eq!((made[0], made[1], made[81]), (100, 1000, 0xabc));
    assert_eq!(
        echo.seen.iter().map(|seen| seen.1).collect::<Vec<_>>(),
        [100, 116],
        "each chunk's offset counts from the job's"
    );

    let second: Lent<Bytes> = Lent::new(Bytes(vec![2; 32]));
    assert!(second.hand(&mut hits, 0..32, 16, 16, Some(noted(200))));
    assert!(taker.take_one() && taker.take_one());
    let (note, made) = result(&second, &mut hits);
    assert_eq!(note, Some([9, 8, 7, 6, 5, 4]));
    assert_eq!(
        made, [0; 82],
        "the earlier job's result does not stand in for this one's"
    );

    let third: Lent<Bytes> = Lent::new(Bytes(vec![3; 32]));
    assert!(third.hand(&mut hits, 0..32, 16, 16, None));
    assert!(taker.take_one_with(&mut echo) && taker.take_one_with(&mut echo));
    assert_eq!(
        result(&third, &mut hits).0,
        None,
        "a job handed over with no note"
    );
    assert_eq!(echo.seen[2].0, None);
}
