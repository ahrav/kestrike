//! A rekey through the handle's lock over real threads and the production timer: its place among the requests asked around it, its wake of a parked polling thread, its caller's return at the deadline with no polling side and with a claim left undecided, and the wake of its caller by a close, a stop and a containment.
//!
//! Every wait is bounded as the module's other cases bound theirs: a deadline far above a case's run time stands where a wake must come first.

use super::*;
use crate::net::driver::rekey_slot::{Decided, Rekey, Rekeyed};

const NEW_KEY: [u8; 32] = [0x5D; 32];

fn rekey(lock: &Lock, key_epoch: u32, wait_us: u64) -> Rekeyed {
    lock.rekey(Rekey::new(key_epoch, NEW_KEY), lock.now_us() + wait_us)
}

fn unclaimed(cause: Refusal) -> Rekeyed {
    Rekeyed::Refused {
        cause,
        live: None,
        decision: None,
    }
}

/// A caller on a thread of its own, whose rekey holds the table's one place when this returns: a second rekey, whose deadline has come, reads `Expired` while the place is free and is refused `Busy` from the first one's ask on. Where the caller has returned ahead of that, its own deadline having come first, the place is free again and this returns with nothing held.
fn asking(lock: &Lock, key_epoch: u32, wait_us: u64) -> JoinHandle<Rekeyed> {
    let caller = {
        let lock = Arc::clone(lock);
        thread::spawn(move || rekey(&lock, key_epoch, wait_us))
    };
    let began = Instant::now();
    while !caller.is_finished() && rekey(lock, key_epoch, 0) == Rekeyed::Expired {
        assert!(
            began.elapsed() < PROMPT,
            "the caller's rekey takes its place"
        );
        thread::yield_now();
    }
    caller
}

/// The caller's answer, which a lost wake keeps past the case's bound.
fn answered(caller: JoinHandle<Rekeyed>) -> Rekeyed {
    let began = Instant::now();
    while !caller.is_finished() {
        assert!(began.elapsed() < PROMPT, "the rekey's caller is woken");
        thread::yield_now();
    }
    caller.join().expect("the caller returned")
}

fn counts(lock: &Lock) -> (u32, u64) {
    let counters = lock.counters();
    (counters.key_epoch, counters.rekeys_decided)
}

/// ORDERED WITH THE SUBMITS, under the lock: a get asked ahead of the rekey is handed to the turn ahead of it and one asked behind it behind it, and the caller reads the turn's decision with its number. A second caller meanwhile is refused `Busy` with no claim.
#[test]
fn a_rekey_stands_between_the_gets_asked_around_it_and_its_caller_reads_the_turn_s_decision() {
    let lock = lock(2);
    let earlier = get(&lock, 1, FAR_US).unwrap();
    let caller = asking(&lock, 2, FAR_US);
    assert_eq!(rekey(&lock, 3, FAR_US), unclaimed(Refusal::Busy));
    let later = get(&lock, 2, FAR_US).unwrap();
    let mut work = Vec::with_capacity(4);
    let (_, closed) = lock.drain(&mut work);
    let order: Vec<_> = (work.iter())
        .map(|work| match work {
            Work::Start { started, .. } => Some(started.entry),
            Work::Rekey(rekey) => {
                assert_eq!((rekey.key_epoch(), rekey.key()), (2, &NEW_KEY));
                None
            }
            other => panic!("the turn takes two starts and the rekey: {other:?}"),
        })
        .collect();
    assert_eq!(order, [Some(earlier.entry), None, Some(later.entry)]);
    assert!(!closed);
    assert_eq!(counts(&lock), (0, 0), "the decision is not finished");
    lock.decide_rekey(Decided::Done);
    assert_eq!(answered(caller), Rekeyed::Done { decision: 1 });
    assert_eq!(counts(&lock), (2, 1));
    assert_eq!(lock.counters().busy, 0, "a refused rekey is no Busy call");
}

/// NO LOST WAKE for the polling thread: a rekey asked while that thread is parked, a minute from its next turn, is claimed and decided at once.
#[test]
fn a_rekey_wakes_the_parked_polling_thread() {
    let lock = lock(1);
    let polling = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || {
            let mut work = Vec::with_capacity(2);
            loop {
                let (now_us, closed) = lock.drain(&mut work);
                for work in work.drain(..) {
                    assert!(
                        matches!(work, Work::Rekey(_)),
                        "the case asks a rekey alone"
                    );
                    lock.decide_rekey(Decided::SameEpoch);
                }
                if closed {
                    break;
                }
                lock.idle(now_us + FAR_US);
            }
        })
    };
    let began = Instant::now();
    while !lock.sleepers(0).0 {
        assert!(began.elapsed() < PROMPT, "the polling thread parks");
        thread::yield_now();
    }
    let caller = {
        let lock = Arc::clone(&lock);
        thread::spawn(move || rekey(&lock, 2, FAR_US))
    };
    assert_eq!(answered(caller), Rekeyed::SameEpoch { decision: 1 });
    lock.close();
    polling
        .join()
        .expect("the polling thread ends at the close");
}

/// THE DEADLINE IS THE CALLER'S: with no polling side a rekey returns `Expired` at its deadline and a later turn is handed nothing; one a turn claimed and left undecided returns `Unknown` at its deadline, keeps the table's place until the turn decides it, and is counted then.
#[test]
fn a_rekey_returns_at_its_deadline_unclaimed_as_expired_and_claimed_as_unknown() {
    let lock = lock(1);
    let began_us = lock.now_us();
    assert_eq!(rekey(&lock, 2, 20_000), Rekeyed::Expired);
    let waited_us = lock.now_us() - began_us;
    assert!((20_000..OVERDUE_US).contains(&waited_us), "{waited_us}");
    let mut work = Vec::with_capacity(2);
    lock.drain(&mut work);
    assert!(work.is_empty(), "an expired rekey never starts");
    // A thread held off the processor can reach its drain behind the rekey's deadline. The drain then claims nothing, which is the case's premise failing and no fault of the lock: the caller reads `Expired`, and the claim is tried again with the wait doubled. The case fails at the bound alone.
    let mut wait_us = 100_000;
    let caller = loop {
        let caller = asking(&lock, 2, wait_us);
        lock.drain(&mut work);
        if matches!(work[..], [Work::Rekey(_)]) {
            break caller;
        }
        assert!(work.is_empty(), "the turn is handed the rekey or nothing");
        assert_eq!(
            answered(caller),
            Rekeyed::Expired,
            "a rekey no turn claimed"
        );
        wait_us *= 2;
        assert!(
            wait_us <= 12_800_000,
            "a turn claims a rekey ahead of its deadline"
        );
    };
    assert_eq!(answered(caller), Rekeyed::Unknown { decision: 1 });
    assert_eq!(counts(&lock), (0, 0), "below the decision: not published");
    assert_eq!(rekey(&lock, 3, FAR_US), unclaimed(Refusal::Busy));
    lock.decide_rekey(Decided::Done);
    assert_eq!(counts(&lock), (2, 1), "at the decision: its epoch in force");
    assert_eq!(rekey(&lock, 3, 0), Rekeyed::Expired, "the place is free");
}

/// NO LOST WAKE for the rekey's caller: a close, a stop and a containment each wake a caller whose rekey no turn claimed, with their cause, and a containment wakes one whose rekey a turn holds, which reads `Unknown`.
#[test]
fn a_close_a_stop_and_a_containment_each_wake_a_rekey_s_caller() {
    let close: fn(&Lock) = |lock| lock.close();
    let stop: fn(&Lock) = |lock| lock.stop();
    let contain: fn(&Lock) = |lock| lock.contain();
    let ends = [
        (close, Refusal::Stopped),
        (stop, Refusal::Stopped),
        (contain, Refusal::Contained),
    ];
    for (end, cause) in ends {
        let lock = lock(1);
        let caller = asking(&lock, 2, FAR_US);
        end(&lock);
        assert_eq!(answered(caller), unclaimed(cause));
        assert_eq!(rekey(&lock, 2, FAR_US), unclaimed(cause));
    }
    let lock = lock(1);
    let caller = asking(&lock, 2, FAR_US);
    let mut work = Vec::with_capacity(2);
    lock.drain(&mut work);
    assert!(matches!(work[..], [Work::Rekey(_)]), "the turn claims it");
    lock.contain();
    assert_eq!(answered(caller), Rekeyed::Unknown { decision: 1 });
    assert_eq!(counts(&lock), (0, 0));
}
