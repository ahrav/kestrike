//! The body-checker kernels exercise production operations with Loom atomics and cells under unbounded preemption.
//!
//! Run with `RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_LTO=false cargo test -p kestrike --lib --release body_check_model`.

use std::mem::MaybeUninit;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize as StdUsize, Ordering};

use loom::sync::atomic::{AtomicPtr, AtomicU32};
use loom::thread;

use crate::net::auth::{BodyKeys, KeyEntry};
use crate::net::auth_tests::{CLIENT, ENDPOINT, KEY, OTHER_KEY};
use crate::net::datagram::PeerId;
use crate::net::frame::parse;
use crate::storage::Crc32c;

use super::checker::Checker;
use super::checker_tests::{BODY_AT, body, keyed, sealed};
use super::job::{Held, Job, Verdict, pass};
use super::ring::{Consumer, Producer, ring};
use super::runtime::{Mail, Runtime, Slot, Word};
use super::worker::{Empty, Worker};

const PEER: PeerId = PeerId(0);
const VALUES: [u64; 2] = [0x1111_1111_1111_1111, 0x2222_2222_2222_2222];

struct Loom;

impl Runtime for Loom {
    type Word = AtomicU32;
    type Slot<T> = Cell<T>;
    type Mail<T> = AtomicPtr<T>;

    fn idle() {
        thread::yield_now();
    }
}

impl Word for AtomicU32 {
    fn new(value: u32) -> Self {
        Self::new(value)
    }

    fn load(&self, order: Ordering) -> u32 {
        Self::load(self, order)
    }

    fn store(&self, value: u32, order: Ordering) {
        Self::store(self, value, order);
    }
}

impl<T> Mail<T> for AtomicPtr<T> {
    fn null() -> Self {
        Self::new(std::ptr::null_mut())
    }

    fn load(&self, order: Ordering) -> *mut T {
        Self::load(self, order)
    }

    fn swap(&self, pointer: *mut T, order: Ordering) -> *mut T {
        Self::swap(self, pointer, order)
    }
}

struct Cell<T>(loom::cell::UnsafeCell<MaybeUninit<T>>);

impl<T> Slot<T> for Cell<T> {
    fn empty() -> Self {
        Self(loom::cell::UnsafeCell::new(MaybeUninit::zeroed()))
    }

    unsafe fn write(&self, value: T) {
        // SAFETY: the caller's contract gives this call the slot's only access.
        self.0.with_mut(|slot| unsafe { (*slot).write(value) });
    }

    unsafe fn take(&self) -> T {
        // SAFETY: the caller's contract gives this call the slot's only access to an initialized value.
        self.0.with(|slot| unsafe { (*slot).assume_init_read() })
    }
}

fn model(kernel: impl Fn() + Sync + Send + 'static) {
    let mut builder = loom::model::Builder::new();
    builder.preemption_bound = None;
    builder.check(kernel);
}

/// `control` panics with `named` if `kernel` panics with a `String` or `&str` containing any entry in `signs`. It resumes unwinding with the original payload for every other panic.
fn control(named: &str, signs: &[&str], kernel: impl FnOnce()) {
    let Err(panic) = catch_unwind(AssertUnwindSafe(kernel)) else {
        return;
    };
    let said = (panic.downcast_ref::<String>().map(String::as_str))
        .or_else(|| panic.downcast_ref::<&str>().copied());
    if signs
        .iter()
        .any(|sign| said.is_some_and(|said| said.contains(sign)))
    {
        panic!("{named}");
    }
    resume_unwind(panic);
}

#[derive(Clone, Copy)]
enum Publish {
    BehindEachWrite,
    OnceABurst,
    AheadOfTheWrite,
}

#[derive(Clone, Copy)]
enum Release {
    BehindEachTake,
    OnceABurst,
    AheadOfTheRead,
}

fn published_ahead(producer: &mut Producer<u64, Loom>, value: u64) {
    let slots = producer.slots();
    while producer.tail.wrapping_sub(producer.head) == slots {
        producer.head = producer.shared.head.0.load(Ordering::Acquire);
        if producer.tail.wrapping_sub(producer.head) == slots {
            Loom::idle();
        }
    }
    let at = producer.shared.index(producer.tail);
    producer.tail = producer.tail.wrapping_add(1);
    producer
        .shared
        .tail
        .0
        .store(producer.tail, Ordering::Release);
    // SAFETY: On slot reuse, the acquired `head` orders the previous pop before this write. Publishing `tail` first lets the next pop race with the write. Loom checks for that race, and an early read requires the slot to already contain an initialized `u64`.
    unsafe { producer.shared.slots[at].write(value) };
}

fn released_ahead(consumer: &mut Consumer<u64, Loom>) -> Option<u64> {
    if consumer.head == consumer.tail {
        consumer.tail = consumer.shared.tail.0.load(Ordering::Acquire);
        if consumer.head == consumer.tail {
            return None;
        }
    }
    let at = consumer.shared.index(consumer.head);
    consumer.head = consumer.head.wrapping_add(1);
    consumer
        .shared
        .head
        .0
        .store(consumer.head, Ordering::Release);
    // SAFETY: The acquired `tail` orders the producer's write of the slot before this read. Storing `head` first lets the producer's next write of the slot race with the read. Loom checks for that race, and the slot holds an initialized `u64` at every instant.
    Some(unsafe { consumer.shared.slots[at].take() })
}

fn ring_kernel(publish: Publish, release: Release, slots: u32, rounds: usize) {
    model(move || {
        let (mut producer, mut consumer) = ring::<u64, Loom>(slots).expect("the ring");
        let pusher = thread::spawn(move || {
            for _ in 0..rounds {
                for mut value in VALUES {
                    if matches!(publish, Publish::AheadOfTheWrite) {
                        published_ahead(&mut producer, value);
                        continue;
                    }
                    while let Err(full) = producer.write(value) {
                        value = full;
                        Loom::idle();
                    }
                    if matches!(publish, Publish::BehindEachWrite) {
                        producer.publish();
                    }
                }
                producer.publish();
            }
        });
        for pushed in VALUES.iter().cycle().take(rounds * VALUES.len()) {
            let popped = loop {
                let taken = match release {
                    Release::BehindEachTake => consumer.pop(),
                    Release::OnceABurst => consumer.take(),
                    Release::AheadOfTheRead => released_ahead(&mut consumer),
                };
                if consumer.seen() == 0 {
                    consumer.release();
                }
                match taken {
                    Some(value) => break value,
                    None => Loom::idle(),
                }
            };
            assert_eq!(popped, *pushed, "a value read ahead of its write");
        }
        pusher.join().unwrap();
    });
}

#[test]
fn a_pop_returns_each_pushed_value_whole_and_in_push_order() {
    ring_kernel(Publish::BehindEachWrite, Release::BehindEachTake, 1, 1);
}

#[test]
fn a_burst_cut_by_a_full_ring_reaches_the_pop_whole_and_in_write_order() {
    ring_kernel(Publish::OnceABurst, Release::BehindEachTake, 1, 1);
}

#[test]
fn a_burst_taken_and_released_once_is_read_whole_ahead_of_its_slots_next_writes() {
    ring_kernel(Publish::OnceABurst, Release::OnceABurst, 2, 2);
}

#[test]
#[should_panic(expected = "a slot written again ahead of its read")]
fn negative_control_a_head_stored_ahead_of_the_slot_read_lets_a_write_race_the_read() {
    let signs = ["a value read ahead of its write", "Causality violation"];
    control("a slot written again ahead of its read", &signs, || {
        ring_kernel(Publish::BehindEachWrite, Release::AheadOfTheRead, 1, 1);
    });
}

#[test]
#[should_panic(expected = "a verdict read ahead of its bytes")]
fn negative_control_a_tail_stored_ahead_of_the_slot_write_lets_a_pop_read_ahead() {
    let signs = ["a value read ahead of its write", "Causality violation"];
    control("a verdict read ahead of its bytes", &signs, || {
        ring_kernel(Publish::AheadOfTheWrite, Release::BehindEachTake, 1, 1);
    });
}

struct Packet {
    datagram: Vec<u8>,
    custody: loom::cell::UnsafeCell<()>,
}

struct PacketHold(Arc<Packet>);

// SAFETY: the packet's bytes stay allocated and unwritten while any `Arc` of the packet lives.
unsafe impl Held for PacketHold {
    fn bytes(&self) -> &[u8] {
        &self.0.datagram[BODY_AT..]
    }

    fn ahead(&self, lead: u32) -> Option<NonNull<u8>> {
        let first = BODY_AT.checked_sub(lead as usize)?;
        Some(NonNull::from(&self.0.datagram[first..]).cast())
    }
}

impl Drop for PacketHold {
    fn drop(&mut self) {
        self.0.custody.with_mut(|_| ());
    }
}

#[derive(Clone, Copy)]
enum Owner {
    Production,
    GivesThePacketBack,
    CountsByThePassAlone,
}

struct Counts {
    under_the_old_copy: StdUsize,
    behind_the_new_copy: StdUsize,
}

fn checker_kernel(owner: Owner, rekeys: bool) -> Arc<Counts> {
    let datagram = sealed(&keyed(&KEY, 1), 1, &body(16));
    let counts = Arc::new(Counts {
        under_the_old_copy: StdUsize::new(0),
        behind_the_new_copy: StdUsize::new(0),
    });
    let counted = Arc::clone(&counts);
    model(move || {
        let mut ring = keyed(&KEY, 1);
        let packet = Arc::new(Packet {
            datagram: datagram.clone(),
            custody: loom::cell::UnsafeCell::new(()),
        });
        let (mut checker, worker) =
            Checker::<PacketHold, u32, Loom>::threaded(1, &ring).expect("one slot");
        let read = Arc::clone(&packet);
        let checking = thread::spawn(move || {
            let checked = |keys: &_, job: &_| {
                // SAFETY: The worker's `read` keeps the packet's immutable bytes alive throughout `pass`, even if `Owner::GivesThePacketBack` drops the hold early.
                read.custody.with(|_| unsafe { pass(keys, job) })
            };
            worker.run(checked, Empty);
        });
        let hold = PacketHold(Arc::clone(&packet));
        let job = Job::new(7, PEER, 1, ENDPOINT, BODY_AT as u32, &hold).expect("a whole header");
        assert!(checker.push(hold, job).is_ok());
        checker.publish();
        if matches!(owner, Owner::GivesThePacketBack) {
            drop(checker.out[0].take());
        }
        if rekeys {
            let entry = KeyEntry {
                principal: CLIENT,
                key: &OTHER_KEY,
            };
            ring.replace(&[entry], 2).expect("epoch 2's key");
            checker.rekey(&ring);
        }
        let verdict = loop {
            match checker.take() {
                Some(verdict) => break verdict,
                None => Loom::idle(),
            }
        };
        assert_eq!((verdict.place, verdict.key_epoch), (7, 1));
        let frame = parse(Crc32c::detect(), &packet.datagram, false).expect("it parses");
        let authenticated = ring.authenticate_checked(&frame, PEER, &verdict).is_ok();
        let counts_it = match owner {
            Owner::CountsByThePassAlone => verdict.passed,
            Owner::Production | Owner::GivesThePacketBack => authenticated,
        };
        assert_eq!(counts_it, !rekeys, "a job of an old epoch counted");
        let seen = match verdict.passed {
            true => &counted.under_the_old_copy,
            false => &counted.behind_the_new_copy,
        };
        seen.fetch_add(1, Ordering::Relaxed);
        drop(checker);
        checking.join().unwrap();
    });
    counts
}

#[test]
fn a_packet_stays_held_until_its_job_s_verdict_is_taken() {
    let counts = checker_kernel(Owner::Production, false);
    assert_ne!(counts.under_the_old_copy.load(Ordering::Relaxed), 0);
    assert_eq!(counts.behind_the_new_copy.load(Ordering::Relaxed), 0);
}

#[test]
#[should_panic(expected = "a packet given back with a job out")]
fn negative_control_a_hold_dropped_with_its_job_out_races_the_pass_s_read() {
    let signs = ["Causality violation", "currently reading from cell"];
    control("a packet given back with a job out", &signs, || {
        checker_kernel(Owner::GivesThePacketBack, false);
    });
}

#[test]
fn a_verdict_of_a_job_pushed_under_the_old_epoch_is_counted_in_no_schedule() {
    let counts = checker_kernel(Owner::Production, true);
    let under_the_old_copy = counts.under_the_old_copy.load(Ordering::Relaxed);
    let behind_the_new_copy = counts.behind_the_new_copy.load(Ordering::Relaxed);
    assert_ne!(
        under_the_old_copy, 0,
        "no schedule's pass ran under epoch 1's copy"
    );
    assert_ne!(
        behind_the_new_copy, 0,
        "no schedule's worker collected epoch 2's copy first"
    );
}

#[test]
#[should_panic(expected = "a job of an old epoch counted")]
fn negative_control_an_owner_that_counts_by_the_pass_alone_counts_a_job_of_the_old_epoch() {
    checker_kernel(Owner::CountsByThePassAlone, true);
}

#[derive(Clone, Copy)]
enum Stop {
    Production,
    AheadOfThePublish,
}

fn two_packets(datagram: &[u8]) -> [Arc<Packet>; 2] {
    std::array::from_fn(|_| {
        Arc::new(Packet {
            datagram: datagram.to_vec(),
            custody: loom::cell::UnsafeCell::new(()),
        })
    })
}

fn end_kernel(stop: Stop) {
    let datagram = sealed(&keyed(&KEY, 1), 1, &body(16));
    model(move || {
        let ring = keyed(&KEY, 1);
        let packets = two_packets(&datagram);
        let (mut checker, worker) =
            Checker::<PacketHold, u32, Loom>::threaded(2, &ring).expect("two slots");
        let shared = Arc::clone(&worker.shared);
        let read = packets.clone();
        let checking = thread::spawn(move || {
            let checked = |keys: &_, job: &Job<u32>| {
                // SAFETY: `read` keeps each packet's immutable bytes alive throughout `pass`.
                read[job.place as usize]
                    .custody
                    .with(|_| unsafe { pass(keys, job) })
            };
            worker.run(checked, Empty);
        });
        for (place, packet) in (0..).zip(&packets) {
            let hold = PacketHold(Arc::clone(packet));
            let job =
                Job::new(place, PEER, 1, ENDPOINT, BODY_AT as u32, &hold).expect("a whole header");
            assert!(checker.push(hold, job).is_ok());
        }
        if matches!(stop, Stop::AheadOfThePublish) {
            shared.stop.store(1, Ordering::Release);
        }
        let rest = checker.end();
        let rest: Vec<_> = rest.iter().map(|v| (v.place, v.passed)).collect();
        assert_eq!(rest, [(0, true), (1, true)]);
        checking.join().unwrap();
    });
}

#[test]
fn an_end_behind_a_burst_returns_each_job_s_verdict_in_every_schedule() {
    end_kernel(Stop::Production);
}

#[test]
#[should_panic(expected = "a job written ahead of the stop without its verdict")]
fn negative_control_a_stop_stored_ahead_of_the_burst_s_publish_ends_the_thread_with_jobs_out() {
    let signs = ["the body-check thread ended with a job out"];
    let named = "a job written ahead of the stop without its verdict";
    control(named, &signs, || end_kernel(Stop::AheadOfThePublish));
}

#[derive(Clone, Copy)]
enum HandBack {
    Production,
    VerdictsAheadOfTheSlots,
}

fn verdicts_ahead(
    mut worker: Worker<u32, Loom>,
    mut pass: impl FnMut(&BodyKeys, &Job<u32>) -> Verdict<u32>,
) {
    loop {
        let stopping = worker.shared.stop.load(Ordering::Acquire) != 0;
        match worker.jobs.take() {
            Some(job) => {
                let verdict = pass(&worker.keys.keys, &job);
                assert!(worker.verdicts.write(verdict).is_ok());
                worker.verdicts.publish();
                worker.jobs.release();
            }
            None if stopping => break,
            None => Loom::idle(),
        }
    }
}

fn second_push_kernel(hand_back: HandBack) {
    let datagram = sealed(&keyed(&KEY, 1), 1, &body(16));
    model(move || {
        let ring = keyed(&KEY, 1);
        let packets = two_packets(&datagram);
        let (mut checker, worker) =
            Checker::<PacketHold, u32, Loom>::threaded(1, &ring).expect("one slot");
        let read = packets.clone();
        let checking = thread::spawn(move || {
            let checked = |keys: &_, job: &Job<u32>| {
                // SAFETY: `read` keeps each packet's immutable bytes alive throughout `pass`.
                read[job.place as usize]
                    .custody
                    .with(|_| unsafe { pass(keys, job) })
            };
            match hand_back {
                HandBack::Production => worker.run(checked, Empty),
                HandBack::VerdictsAheadOfTheSlots => verdicts_ahead(worker, checked),
            }
        });
        for (place, packet) in (0..).zip(&packets) {
            let hold = PacketHold(Arc::clone(packet));
            let job =
                Job::new(place, PEER, 1, ENDPOINT, BODY_AT as u32, &hold).expect("a whole header");
            assert!(checker.push(hold, job).is_ok(), "no job slot for a push");
            checker.publish();
            let verdict = loop {
                match checker.take() {
                    Some(verdict) => break verdict,
                    None => Loom::idle(),
                }
            };
            assert_eq!(verdict.place, place);
        }
        drop(checker);
        checking.join().unwrap();
    });
}

#[test]
fn a_push_behind_a_taken_verdict_finds_its_job_slot_in_every_schedule() {
    second_push_kernel(HandBack::Production);
}

#[test]
#[should_panic(expected = "a verdict taken ahead of its job slot's release")]
fn negative_control_a_verdict_published_ahead_of_its_job_slot_s_release_refuses_the_next_push() {
    let named = "a verdict taken ahead of its job slot's release";
    control(named, &["no job slot for a push"], || {
        second_push_kernel(HandBack::VerdictsAheadOfTheSlots);
    });
}
