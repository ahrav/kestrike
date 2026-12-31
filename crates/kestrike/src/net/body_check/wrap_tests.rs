//! These tests exercise the checker across `u32` wraparound in its counters and ring positions.

use crate::net::auth::BodyKeys;
use crate::net::auth_tests::KEY;
use crate::net::packet::test_pool;
use crate::storage::{Crc32c, NicHold};

use super::checker::Checker;
use super::checker_tests::{BODY_AT, body, job, keyed, packet, sealed, within};
use super::job::{Job, Verdict, pass};
use super::runtime::Std;
use super::worker::Empty;

type Wide = Checker<NicHold<'static>, u32, Std>;

fn next(checker: &mut Wide) -> Verdict<u32> {
    let mut verdict = None;
    within("a verdict", || {
        verdict = checker.take();
        verdict.is_some()
    });
    verdict.expect("a verdict")
}

fn run_over(at: u32, capacity: u32, threaded: bool, jobs: u32) -> u32 {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(32, 1).unwrap();
    let crc = Crc32c::detect();
    let (mut checker, handle) = match threaded {
        true => {
            let (mut checker, mut worker) = Wide::threaded(capacity, &ring).expect("a capacity");
            checker.set_positions(Some(&mut worker), at);
            // SAFETY: `push` keeps each job's hold in the checker until `take` returns that job's verdict.
            let checked = |keys: &BodyKeys, job: &Job<u32>| unsafe { pass(keys, job) };
            let handle = std::thread::spawn(move || worker.run(checked, Empty));
            (checker, Some(handle))
        }
        false => {
            let mut checker = Wide::inline(capacity, &ring).expect("a capacity");
            checker.set_positions(None, at);
            (checker, None)
        }
    };
    let slots = capacity.max(1).next_power_of_two();
    let (mut place, mut full, mut burst) = (0u32, 0u32, 1u32);
    while place < jobs {
        let mut out = Vec::new();
        for _ in 0..burst {
            let len = 40 + (place as usize * 131) % 4000;
            let mut datagram = sealed(&ring, 1, &body(len));
            let wrong = place % 7 == 3;
            if wrong {
                datagram[BODY_AT + len / 2] ^= 0x20;
            }
            let (lease, hold) = packet(&pool, &datagram);
            let pushed = job(place, 1, &lease, &hold);
            let expected = crc.checksum(&datagram[BODY_AT..]);
            match checker.push(hold, pushed) {
                Ok(()) => {
                    out.push((place, !wrong, expected, len as u64, lease));
                    place += 1;
                }
                Err(refused) => {
                    assert_eq!(out.len() as u32, slots, "a refused push at {at:#x}");
                    assert!(checker.check_here(&refused).is_some());
                    full += 1;
                    break;
                }
            }
        }
        checker.publish();
        let owed: u64 = out.iter().map(|job| job.3).sum();
        let count = out.len() as u32;
        assert_eq!(
            (checker.out(), checker.owed()),
            (count, owed),
            "at {at:#x}, place {place}"
        );
        assert_eq!(checker.room(), count < slots);
        let mut left = owed;
        for (taken, (expected, passed, checksum, len, lease)) in (0..).zip(out) {
            let verdict = next(&mut checker);
            assert_eq!(
                (verdict.place, verdict.passed, verdict.checksum),
                (expected, passed, checksum),
                "at {at:#x}, capacity {capacity}, threaded {threaded}"
            );
            left -= len;
            assert_eq!((checker.out(), checker.owed()), (count - taken - 1, left));
            drop(lease);
        }
        assert!(checker.take().is_none());
        burst = burst % (slots + 1) + 1;
    }
    let (pushed, taken, tail, head) = checker.positions();
    let end = at.wrapping_add(place);
    assert_eq!((pushed, taken, tail), (end, end, end));
    assert!(tail.wrapping_sub(head) <= slots);
    assert!(checker.end().is_empty());
    if let Some(handle) = handle {
        handle.join().expect("the checking thread ends");
    }
    full
}

const STARTS: [u32; 7] = [
    u32::MAX - 2,
    u32::MAX - 1,
    u32::MAX,
    u32::MAX - 8,
    u32::MAX - 63,
    i32::MAX as u32 - 2,
    0,
];

#[test]
fn a_checker_s_counts_and_ring_positions_run_past_2_32_with_each_verdict_in_push_order() {
    let (mut past, mut full) = (0, 0);
    for threaded in [false, true] {
        for capacity in [1, 2, 3, 4, 8] {
            for at in STARTS {
                full += run_over(at, capacity, threaded, 96);
                past += u32::from(at.checked_add(96).is_none());
            }
        }
    }
    assert_eq!(past, 50, "the cells whose counts pass 2^32");
    assert!(full > 0, "premise: a push at a full ring");
}

#[test]
fn an_end_with_jobs_out_across_2_32_returns_each_verdict() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(16, 1).unwrap();
    for threaded in [false, true] {
        let (mut checker, handle) = match threaded {
            true => {
                let (mut checker, mut worker) = Wide::threaded(4, &ring).expect("a capacity");
                checker.set_positions(Some(&mut worker), u32::MAX - 1);
                // SAFETY: `push` keeps each job's hold in the checker until `take` returns that job's verdict.
                let checked = |keys: &BodyKeys, job: &Job<u32>| unsafe { pass(keys, job) };
                let handle = std::thread::spawn(move || worker.run(checked, Empty));
                (checker, Some(handle))
            }
            false => {
                let mut checker = Wide::inline(4, &ring).expect("a capacity");
                checker.set_positions(None, u32::MAX - 1);
                (checker, None)
            }
        };
        let mut leases = Vec::new();
        for place in 0..4 {
            let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(100 + place as usize)));
            let pushed = job(place, 1, &lease, &hold);
            assert!(checker.push(hold, pushed).is_ok());
            leases.push(lease);
        }
        assert_eq!(checker.out(), 4);
        let rest = checker.end();
        let places: Vec<u32> = rest.iter().map(|verdict| verdict.place).collect();
        assert_eq!(places, [0, 1, 2, 3], "threaded {threaded}");
        assert!(rest.iter().all(|verdict| verdict.passed));
        if let Some(handle) = handle {
            handle.join().expect("the checking thread ends");
        }
    }
}
