//! `Checkers::start` starts one checker per selected CPU or one inline checker when `cpus` is empty.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::net::auth::BodyKeys;
use crate::net::auth_tests::KEY;
use crate::net::packet::test_pool;
use crate::storage::{CpuSet, Crc32c};

use super::checker::Checker;
use super::checker_tests::{body, job, keyed, packet, sealed, within};
use super::checkers::{BodyCheckers, Checkers};
use super::job::{Job, Verdict};
use super::worker::Empty;

fn last_two() -> Vec<usize> {
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpus: Vec<usize> = permitted.cpus().collect();
    cpus[cpus.len().saturating_sub(2)..].to_vec()
}

fn owes(set: &BodyCheckers<'static, u32>) -> Vec<u64> {
    set.owes().collect()
}

#[test]
fn a_push_goes_to_the_checker_that_owes_the_fewer_bytes_and_each_place_comes_back_once() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(8, 1).unwrap();
    for cpus in [last_two(), Vec::new()] {
        let threads = cpus.len();
        let mut set: BodyCheckers<'static, u32> =
            Checkers::start(4, &cpus, &ring).expect("the set starts");
        let mut leases = Vec::new();
        for (place, len) in [(0, 8192), (1, 100), (2, 100), (3, 4096)] {
            let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(len)));
            let pushed = job(place, 1, &lease, &hold);
            leases.push((lease, len));
            assert!(set.push(hold, pushed).is_ok(), "place {place}");
            if place == 2 && threads == 0 {
                assert_eq!(owes(&set), [8392]);
            }
        }
        set.publish();
        assert_eq!((set.out(), set.owed()), (4, 8192 + 200 + 4096));
        let mut places = Vec::new();
        within("four verdicts", || {
            if let Some(verdict) = set.take() {
                let (_, len) = leases[verdict.place as usize];
                let crc = Crc32c::detect().checksum(&body(len));
                assert_eq!((verdict.passed, verdict.checksum), (true, crc));
                places.push(verdict.place);
            }
            places.len() == 4
        });
        places.sort_unstable();
        assert_eq!(places, [0, 1, 2, 3], "{threads} threads");
        assert_eq!(
            (set.out(), set.owed(), set.take().map(|_| ())),
            (0, 0, None)
        );
        assert!(set.end().is_empty());
    }
}

#[test]
fn two_inline_checkers_share_the_bytes_by_what_each_owes() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(8, 1).unwrap();
    let one = || Checker::start(1, None, &ring).expect("an inline checker starts");
    let mut set: BodyCheckers<'static, u32> = Checkers::over(vec![one(), one()]);
    let mut refused = None;
    for (place, len, expected) in [
        (0, 8192, [8192, 0]),
        (1, 100, [8192, 100]),
        (2, 100, [8192, 100]),
    ] {
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(len)));
        let pushed = job(place, 1, &lease, &hold);
        refused = set.push(hold, pushed).err();
        assert_eq!(owes(&set), expected, "behind place {place}");
    }
    let refused = refused.expect("both checkers of one slot hold a job");
    set.publish();
    assert_eq!(set.check_here(&refused).map(|here| here.place), Some(2));
    assert_eq!(set.take().map(|verdict| verdict.place), Some(0));
    let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(2048)));
    let pushed = job(3, 1, &lease, &hold);
    assert!(set.push(hold, pushed).is_ok());
    set.publish();
    assert_eq!(owes(&set), [2048, 100], "the first checker owed nothing");
    assert_eq!(set.take().map(|verdict| verdict.place), Some(1));
    assert_eq!(set.take().map(|verdict| verdict.place), Some(3));
    assert_eq!(set.take().map(|verdict| verdict.place), None);
}

/// The second checker owes the fewest bytes and has both slots taken, so place 3 goes past it to the first. A set that tried the checker with the fewest bytes alone would hand it back.
#[test]
fn a_push_passes_over_a_full_checker_that_owes_the_fewest_bytes() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(8, 1).unwrap();
    let one = || Checker::start(2, None, &ring).expect("an inline checker starts");
    let mut set: BodyCheckers<'static, u32> = Checkers::over(vec![one(), one()]);
    for (place, len, expected) in [
        (0, 8192, Some([8192, 0])),
        (1, 100, Some([8192, 100])),
        (2, 100, Some([8192, 200])),
        (3, 100, Some([8292, 200])),
        (4, 100, None),
    ] {
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(len)));
        let pushed = job(place, 1, &lease, &hold);
        let accepted = set.push(hold, pushed).is_ok();
        assert_eq!(
            accepted.then(|| owes(&set)),
            expected.map(Vec::from),
            "place {place}"
        );
    }
    set.publish();
    let places: Vec<u32> = set.end().iter().map(|verdict| verdict.place).collect();
    assert_eq!(places, [0, 3, 1, 2]);
}

#[test]
fn an_upload_s_fragment_goes_to_the_checker_that_owes_the_fewest_bytes_of_hits_and_uploads() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(8, 1).unwrap();
    let one = || Checker::start(4, None, &ring).expect("an inline checker starts");
    let mut set: BodyCheckers<'static, u32> = Checkers::over(vec![one(), one()]);
    set.hits_owe([1_000, 0].into_iter());
    for (place, len, expected) in [
        (0, 600, [0, 600]),
        (1, 500, [0, 1_100]),
        (2, 300, [300, 1_100]),
    ] {
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(len)));
        let pushed = job(place, 1, &lease, &hold);
        assert!(set.push(hold, pushed).is_ok(), "place {place}");
        assert_eq!(owes(&set), expected, "behind place {place}");
    }
    assert_eq!(set.owed(), 1_400, "the hits' bytes are no upload's");
}

/// With two checkers, each owes two 8,192-byte jobs, so `end` must collect verdicts from both to return all four.
#[test]
fn the_end_of_two_threads_returns_the_verdict_of_every_job_out() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(8, 1).unwrap();
    let cpus = last_two();
    let mut set: BodyCheckers<'static, u32> =
        Checkers::start(4, &cpus, &ring).expect("the set starts");
    assert_eq!(set.threads(), cpus.len());
    let mut leases = Vec::new();
    for place in 0..4 {
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(8192)));
        let pushed = job(place, 1, &lease, &hold);
        leases.push(lease);
        assert!(set.push(hold, pushed).is_ok(), "place {place}");
    }
    if cpus.len() == 2 {
        assert_eq!(owes(&set), [2 * 8192, 2 * 8192]);
    }
    let rest = set.end();
    assert!(rest.iter().all(|verdict| verdict.passed));
    let mut places: Vec<u32> = rest.iter().map(|verdict| verdict.place).collect();
    places.sort_unstable();
    assert_eq!(places, [0, 1, 2, 3]);
    drop(leases);
    assert_eq!(pool.report().free, 8);
}

#[test]
fn a_thread_of_two_that_panics_fails_the_set_and_resumes_its_panic_in_take() {
    let ring = keyed(&KEY, 1);
    let pool = test_pool(4, 1).unwrap();
    let cpu = *last_two().last().expect("a permitted CPU");
    let planted = |_: &BodyKeys, _: &Job<u32>| -> Verdict<u32> { panic!("planted in the pass") };
    let first = Checker::start(4, Some(cpu), &ring).expect("the first starts");
    let second = Checker::started(4, cpu, &ring, planted, Empty).expect("the second starts");
    let mut set: BodyCheckers<'static, u32> = Checkers::over(vec![first, second]);
    let mut leases = Vec::new();
    let mut push = |set: &mut BodyCheckers<'static, u32>, place: u32, len: usize| {
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(len)));
        let pushed = job(place, 1, &lease, &hold);
        leases.push(lease);
        assert!(set.push(hold, pushed).is_ok(), "place {place}");
        set.publish();
    };
    push(&mut set, 0, 100);
    let mut back = None;
    within("the first thread's verdict", || {
        back = set.take().map(|verdict| verdict.place);
        back.is_some()
    });
    assert_eq!(back, Some(0));
    push(&mut set, 1, 8192);
    push(&mut set, 2, 100);
    assert_eq!(owes(&set), [8192, 100]);
    within("the second thread's end", || set.failed());
    let resumed = catch_unwind(AssertUnwindSafe(|| set.take().map(|verdict| verdict.place)));
    let payload = resumed.expect_err("a take that reaches the ended thread with its job out");
    assert_eq!(payload.downcast_ref(), Some(&"planted in the pass"));
    assert_eq!(set.out(), 2);
    drop(set);
    drop(leases);
    assert_eq!(pool.report().free, 4);
}

#[test]
fn each_checking_thread_of_an_owner_s_thread_carries_that_owner_s_index_in_its_name() {
    let named = |calling: &str| {
        let started = || {
            let cpus = last_two();
            let ring = keyed(&KEY, 1);
            let set: BodyCheckers<'static, u32> =
                Checkers::start(4, &cpus, &ring).expect("the set starts");
            let names = std::fs::read_dir("/proc/self/task").expect("the process's tasks");
            let names = names
                .filter_map(|task| std::fs::read_to_string(task.ok()?.path().join("comm")).ok());
            let names: Vec<String> = names.map(|name| name.trim_end().to_owned()).collect();
            assert!(set.end().is_empty());
            (names, cpus.len())
        };
        let thread = std::thread::Builder::new().name(calling.to_owned());
        thread
            .spawn(started)
            .expect("the thread starts")
            .join()
            .expect("it ends")
    };
    for owner in ["2", "3"] {
        let (names, threads) = named(&format!("owner-{owner}"));
        let own = format!("body-check-{owner}");
        assert_eq!(
            names.iter().filter(|name| **name == own).count(),
            threads,
            "{names:?}"
        );
    }
    let (names, threads) = named("main-of-one");
    let plain = names.iter().filter(|name| *name == "body-check").count();
    assert!(
        plain >= threads,
        "one owner's threads keep their name: {names:?}"
    );
}
