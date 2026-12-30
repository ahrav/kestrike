//! Loom explores schedules as one owner submits hit chunks and collects sums from one taker: with up to two preemptions in the control of an early result, and with up to four in every other kernel.
//!
//! Run with
//! `RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_LTO=false cargo test -p kestrike --lib --release hit_checks_model`.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::sync::atomic::Ordering;

use loom::cell::UnsafeCell;
use loom::thread;
use std::sync::Arc;

use super::super::record::Crc32c;
use super::hit_checks::{
    Arrived, HitChecks, HitNote, HitResult, HitTaker, Kept, Lent, Noted, RawChunk, Rules, Settled,
};

const PREEMPTION_BOUND: usize = 4;

struct SumBehindCount;

impl Rules for SumBehindCount {
    const SUM_FIRST: bool = false;
    const RESULT_FIRST: bool = true;
    const ONE_JOB: bool = true;
    const HELD: bool = true;
}

struct ResultBehindCount;

impl Rules for ResultBehindCount {
    const SUM_FIRST: bool = true;
    const RESULT_FIRST: bool = false;
    const ONE_JOB: bool = true;
    const HELD: bool = true;
}

struct GivenBackOut;

impl Rules for GivenBackOut {
    const SUM_FIRST: bool = true;
    const RESULT_FIRST: bool = true;
    const ONE_JOB: bool = true;
    const HELD: bool = false;
}

struct TwoJobsAPlace;

impl Rules for TwoJobsAPlace {
    const SUM_FIRST: bool = true;
    const RESULT_FIRST: bool = true;
    const ONE_JOB: bool = false;
    const HELD: bool = true;
}

struct Place {
    at: &'static [u8; 2],
    bytes: UnsafeCell<[u8; 2]>,
}

struct Buffer(Arc<Place>);

impl Buffer {
    fn new(bytes: [u8; 2]) -> Self {
        Self(Arc::new(Place {
            at: Box::leak(Box::new([0; 2])),
            bytes: UnsafeCell::new(bytes),
        }))
    }

    fn write(&self, bytes: [u8; 2]) {
        // SAFETY: Loom checks that `with_mut` has exclusive access to `bytes` throughout the closure.
        self.0.bytes.with_mut(|held| unsafe { *held = bytes });
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.write([0; 2]);
    }
}

// SAFETY: `at` is a leaked allocation, which keeps its address and its bytes for the process's life.
unsafe impl Arrived for Buffer {
    fn arrived(&self) -> &[u8] {
        self.0.at
    }
}

fn fold(places: &[Arc<Place>]) -> impl FnOnce(RawChunk, &mut HitResult) -> u32 + '_ {
    move |raw, result| {
        let (base, len) = (raw.base, raw.len);
        assert_eq!(len, 1, "a chunk of the model holds one byte");
        if let Some(noted) = raw.noted.filter(|_| raw.part + 1 == raw.parts) {
            (result[0], result[4]) = (1, made(&noted.note));
        }
        let (place, at) = places
            .iter()
            .find_map(|place| {
                let at = base.addr().checked_sub(place.at.as_ptr().addr())?;
                (at < place.at.len()).then_some((place, at))
            })
            .expect("a job names bytes its owner handed over");
        // SAFETY: Loom checks that `with` shares `bytes` with readers alone throughout the closure.
        place.bytes.with(|held| u32::from(unsafe { (*held)[at] }))
    }
}

fn made(note: &HitNote) -> u64 {
    note[0] + 100
}

fn takes<R: Rules>(mut taker: HitTaker, places: Vec<Arc<Place>>, chunks: u32) {
    let mut taken = 0;
    while taken < chunks {
        if taker.step::<R>(fold(&places)) {
            taken += 1;
        } else {
            thread::yield_now();
        }
    }
}

fn model(body: impl Fn() + Sync + Send + 'static) {
    bounded(PREEMPTION_BOUND, body);
}

fn bounded(preemptions: usize, body: impl Fn() + Sync + Send + 'static) {
    let mut builder = loom::model::Builder::new();
    builder.preemption_bound = Some(preemptions);
    builder.check(body);
}

fn sums(row: &[loom::sync::atomic::AtomicU32]) -> Vec<u32> {
    row.iter().map(|sum| sum.load(Ordering::Relaxed)).collect()
}

/// Waits for the job, which comes back with the sums `expected` and with the note and the last result word of `noted`.
fn until_back<R: Rules>(
    lent: &Lent<Buffer, R>,
    hits: &mut HitChecks,
    expected: &[u32],
    noted: Option<(HitNote, u64)>,
) {
    loop {
        match lent.settle(hits) {
            Settled::Out => thread::yield_now(),
            Settled::Back(back) => {
                assert_eq!(
                    sums(back.sums),
                    expected,
                    "a sum was read ahead of its write"
                );
                assert_eq!(
                    back.note.copied(),
                    noted.map(|(note, _)| note),
                    "a job came back without its own note"
                );
                if let Some((_, result)) = noted {
                    assert_eq!(
                        back.result()[4],
                        result,
                        "a result was read ahead of its write"
                    );
                }
                return;
            }
            Settled::Free | Settled::Ended => panic!("the taker lives and the job was out"),
        }
    }
}

fn two_jobs_through_one_place<R: Rules>() {
    model(|| {
        let (mut hits, taker) = HitChecks::one(1, 1, 2, Crc32c::detect()).expect("a ring");
        let (first, second) = (Buffer::new([1, 2]), Buffer::new([7, 8]));
        let places = vec![Arc::clone(&first.0), Arc::clone(&second.0)];
        let thread = thread::spawn(move || takes::<R>(taker, places, 4));
        for (buffer, expected) in [(first, [1, 2]), (second, [7, 8])] {
            let lent = Lent::<_, R>::new(buffer);
            assert!(
                lent.hand(&mut hits, 0..2, 1, 1, None),
                "a free place takes its job"
            );
            until_back(&lent, &mut hits, &expected, None);
            drop(lent.into_held());
        }
        thread.join().expect("the taker");
    });
}

fn one_noted_job<R: Rules>(preemptions: usize) {
    bounded(preemptions, || {
        let (mut hits, taker) = HitChecks::one(1, 1, 1, Crc32c::detect()).expect("a ring");
        let buffer = Buffer::new([5, 0]);
        let places = vec![Arc::clone(&buffer.0)];
        let thread = thread::spawn(move || takes::<R>(taker, places, 1));
        let lent = Lent::<_, R>::new(buffer);
        let note = [40, 0, 0, 0, 0, 0];
        let noted = Noted {
            note,
            at: 0,
            total: 1,
        };
        assert!(
            lent.hand(&mut hits, 0..1, 1, 1, Some(noted)),
            "a free place takes its job"
        );
        until_back(&lent, &mut hits, &[5], Some((note, 140)));
        thread.join().expect("the taker");
    });
}

fn an_early_end<R: Rules>(lingers: bool) {
    model(move || {
        let (mut hits, taker) = HitChecks::one(1, 1, 2, Crc32c::detect()).expect("a ring");
        let buffer = Buffer::new([1, 2]);
        let places = vec![Arc::clone(&buffer.0)];
        let chunks = if lingers { 4 } else { 2 };
        let thread = thread::spawn(move || takes::<R>(taker, places, chunks));
        let lent = Lent::<_, R>::new(buffer);
        assert!(
            lent.hand(&mut hits, 0..2, 1, 1, None),
            "a free place takes its job"
        );
        if lingers {
            while matches!(lent.settle(&mut hits), Settled::Out) {
                thread::yield_now();
            }
            let buffer = lent.into_held();
            buffer.write([3, 4]);
            let lent = Lent::<_, R>::new(buffer);
            assert!(
                lent.hand(&mut hits, 0..2, 1, 1, None),
                "the place is free again"
            );
            until_back(&lent, &mut hits, &[3, 4], None);
        } else {
            drop(lent);
        }
        thread.join().expect("the taker");
    });
}

fn one_place_asked_for_two_jobs<R: Rules>() {
    model(|| {
        let (mut hits, taker) = HitChecks::one(1, 1, 1, Crc32c::detect()).expect("a ring");
        let (first, second) = (Buffer::new([1, 0]), Buffer::new([7, 0]));
        let places = vec![Arc::clone(&first.0), Arc::clone(&second.0)];
        let (first, second) = (Lent::<_, R>::new(first), Lent::<_, R>::new(second));
        assert!(
            first.hand(&mut hits, 0..1, 1, 1, None),
            "a free place takes its job"
        );
        let twice = second.hand(&mut hits, 0..1, 1, 1, None);
        assert_eq!(twice, !R::ONE_JOB);
        let thread = thread::spawn(move || takes::<R>(taker, places, 2));
        loop {
            if let Settled::Back(back) = first.settle(&mut hits) {
                assert_eq!(
                    sums(back.sums),
                    [1],
                    "a place held two jobs: the sum is the later job's"
                );
                break;
            }
            if twice && matches!(second.settle(&mut hits), Settled::Back(_)) {
                panic!("a place held two jobs: the later one is back ahead of the earlier");
            }
            thread::yield_now();
        }
        if !twice {
            assert!(
                second.hand(&mut hits, 0..1, 1, 1, None),
                "the place is free again"
            );
            until_back(&second, &mut hits, &[7], None);
        }
        thread.join().expect("the taker");
    });
}

#[test]
fn a_job_s_sums_come_back_behind_its_last_count_and_its_place_then_takes_the_next_job() {
    two_jobs_through_one_place::<Kept>();
}

#[test]
#[should_panic(expected = "a sum was read ahead of its write")]
fn negative_control_a_count_stored_ahead_of_its_sum_lets_the_owner_read_the_sum_early() {
    two_jobs_through_one_place::<SumBehindCount>();
}

#[test]
fn a_job_s_result_comes_back_behind_its_last_count() {
    one_noted_job::<Kept>(PREEMPTION_BOUND);
}

#[test]
#[should_panic(expected = "a result was read ahead of its write")]
fn negative_control_a_count_stored_ahead_of_its_result_lets_the_owner_read_the_result_early() {
    one_noted_job::<ResultBehindCount>(2);
}

#[test]
fn a_hold_keeps_its_bytes_until_the_job_is_back_and_then_lends_them_again() {
    an_early_end::<Kept>(true);
}

#[test]
fn a_hold_dropped_with_its_job_out_keeps_its_bytes_from_their_next_writer() {
    an_early_end::<Kept>(false);
}

#[test]
#[should_panic(expected = "Causality violation")]
fn negative_control_a_hold_that_gives_its_bytes_back_with_the_job_out_lets_a_write_race_the_taker()
{
    an_early_end::<GivenBackOut>(false);
}

#[test]
fn a_place_takes_its_second_job_once_the_first_is_back() {
    one_place_asked_for_two_jobs::<Kept>();
}

#[test]
#[should_panic(expected = "a place held two jobs")]
fn negative_control_a_place_given_a_second_job_with_the_first_out_mixes_their_sums() {
    one_place_asked_for_two_jobs::<TwoJobsAPlace>();
}

#[test]
fn a_taker_that_ends_with_a_job_out_leaves_the_job_and_its_bytes_to_the_owner() {
    model(|| {
        let (mut hits, mut taker) = HitChecks::one(1, 1, 2, Crc32c::detect()).expect("a ring");
        let buffer = Buffer::new([1, 2]);
        let places = vec![Arc::clone(&buffer.0)];
        let thread = thread::spawn(move || {
            let _ = taker.step::<Kept>(fold(&places));
        });
        let lent = Lent::<_, Kept>::new(buffer);
        let handed = lent.hand(&mut hits, 0..2, 1, 1, None);
        loop {
            match lent.settle(&mut hits) {
                Settled::Out => thread::yield_now(),
                Settled::Ended => break,
                Settled::Free => {
                    assert!(!handed, "a handed job is out until it is settled");
                    break;
                }
                Settled::Back(_) => panic!("one call folds one chunk of the job's two"),
            }
        }
        assert_eq!(hits.out(), 0);
        assert!(
            !lent.hand(&mut hits, 0..2, 1, 1, None),
            "an ended ring takes no job"
        );
        lent.into_held().write([5, 6]);
        thread.join().expect("the taker");
    });
}
