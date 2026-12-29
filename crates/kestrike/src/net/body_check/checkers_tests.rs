//! `Checkers::start` starts one checker per selected CPU or one inline checker when `cpus` is empty.

use crate::net::auth_tests::KEY;
use crate::net::packet::test_pool;
use crate::storage::{CpuSet, Crc32c};

use super::checker::Checker;
use super::checker_tests::{body, job, keyed, packet, sealed, within};
use super::checkers::{BodyCheckers, Checkers};

fn last_two() -> Vec<usize> {
    let permitted = CpuSet::current().expect("the thread's affinity reads");
    let cpus: Vec<usize> = permitted.cpus().collect();
    cpus[cpus.len().saturating_sub(2)..].to_vec()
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
                assert_eq!(set.owes(), [8392]);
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
    for (place, len, owes) in [
        (0, 8192, [8192, 0]),
        (1, 100, [8192, 100]),
        (2, 100, [8192, 100]),
    ] {
        let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(len)));
        let pushed = job(place, 1, &lease, &hold);
        refused = set.push(hold, pushed).err();
        assert_eq!(set.owes(), owes, "behind place {place}");
    }
    let refused = refused.expect("both checkers of one slot hold a job");
    set.publish();
    assert_eq!(set.check_here(&refused).map(|here| here.place), Some(2));
    assert_eq!(set.take().map(|verdict| verdict.place), Some(0));
    let (lease, hold) = packet(&pool, &sealed(&ring, 1, &body(2048)));
    let pushed = job(3, 1, &lease, &hold);
    assert!(set.push(hold, pushed).is_ok());
    set.publish();
    assert_eq!(set.owes(), [2048, 100], "the first checker owed nothing");
    assert_eq!(set.take().map(|verdict| verdict.place), Some(1));
    assert_eq!(set.take().map(|verdict| verdict.place), Some(3));
    assert_eq!(set.take().map(|verdict| verdict.place), None);
}
