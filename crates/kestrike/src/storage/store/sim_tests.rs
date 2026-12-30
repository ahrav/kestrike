//! The per-actor request counts and latency charges of `Faulted` over one shared store double.

use std::cell::RefCell;
use std::rc::Rc;

use super::sim::{ActorFaults, Faulted, Sent, Shared};
use super::{Key, Outcome, Store, Write};
use crate::net::ownership::Shard;

fn reach(store: &Shared, actor: u32, faults: &Rc<RefCell<ActorFaults>>) -> Faulted<Shared> {
    Faulted {
        inner: store.clone(),
        actor,
        faults: faults.clone(),
    }
}

/// Each actor's reads and writes count by key as the actor sends them, the requests an outage window stops count as
/// stopped and never reach the store, and the store's count of a key equals the sum of the counts the actors' reaches passed on.
/// A count taken since an earlier count of its actor and key is each of its three fields less the earlier one's.
#[test]
fn each_actor_s_requests_count_by_key_and_the_store_counts_the_passed_sum() {
    let store = Shared::new();
    let faults = Rc::new(RefCell::new(ActorFaults::default()));
    let (mut one, mut two) = (reach(&store, 1, &faults), reach(&store, 2, &faults));
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    let other = Key::Shard(Shard::new(2).expect("a shard"));
    faults.borrow_mut().outage(Some(1), 5, 8);
    let create = Write::Create(vec![1]);
    assert_eq!(
        one.write(&key, &create),
        Outcome::Committed(super::Version::FIRST)
    );
    let _ = two.read(&key);
    let _ = two.read(&other);
    faults.borrow_mut().set_now(5);
    assert_eq!(one.read(&key), Err(super::Unavailable));
    assert_eq!(one.write(&key, &create), Outcome::Unknown);
    assert!(
        two.read(&key).is_ok(),
        "an outage of one actor leaves the other's requests"
    );
    let counts = faults.borrow();
    let sent = |reads, writes, stopped| Sent {
        reads,
        writes,
        stopped,
    };
    assert_eq!(counts.sent(1, &key), sent(1, 2, 2));
    assert_eq!(counts.sent(2, &key), sent(2, 0, 0));
    assert_eq!(counts.sent(2, &other), sent(1, 0, 0));
    assert_eq!(counts.sent(3, &key), Sent::default());
    for key in [key, other] {
        assert_eq!(
            store.0.borrow().requests(&key),
            counts.passed(&key),
            "{key:?}"
        );
    }
    assert_eq!(counts.passed(&key), 3);
    assert_eq!(counts.sent(2, &key).since(sent(1, 0, 0)), sent(1, 0, 0));
    // Actor 1's count stood at one read, one write and one stopped request after its stopped read, so the stopped
    // write alone is sent since then.
    assert_eq!(counts.sent(1, &key).since(sent(1, 1, 1)), sent(0, 1, 1));
}

/// Two stacked reaches each count the requests they see. The outer reach hands the requests it passes to the inner
/// reach, so a key's `passed` sum is the store's count plus the inner actor's reads and writes. When both reaches arm
/// one write, the inner reach's arm applies and the outer arm is withdrawn untaken.
#[test]
fn stacked_reaches_count_a_request_once_a_layer_and_the_inner_arm_applies() {
    use super::sim::Arm;
    let store = Shared::new();
    let faults = Rc::new(RefCell::new(ActorFaults::default()));
    let mut stacked = Faulted {
        inner: reach(&store, 2, &faults),
        actor: 1,
        faults: faults.clone(),
    };
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    let first = super::Version::FIRST;
    assert_eq!(
        stacked.write(&key, &Write::Create(vec![1])),
        Outcome::Committed(first)
    );
    assert!(stacked.read(&key).is_ok());
    faults.borrow_mut().outage(Some(2), 5, 8);
    faults.borrow_mut().set_now(5);
    assert_eq!(
        stacked.read(&key),
        Err(super::Unavailable),
        "the inner outage"
    );
    let sent = |reads, writes, stopped| Sent {
        reads,
        writes,
        stopped,
    };
    {
        let counts = faults.borrow();
        assert_eq!(counts.sent(1, &key), sent(2, 1, 0));
        assert_eq!(counts.sent(2, &key), sent(2, 1, 1));
        let inner = counts.sent(2, &key);
        let requests = store.0.borrow().requests(&key);
        assert_eq!((requests, counts.passed(&key)), (2, 5));
        assert_eq!(counts.passed(&key) - (inner.reads + inner.writes), requests);
    }
    faults.borrow_mut().set_now(9);
    faults
        .borrow_mut()
        .arm_write(1, Arm::Timeout { commit: true });
    faults.borrow_mut().arm_write(2, Arm::LostWrite);
    let second = first.next().expect("a second version");
    let exact = Write::Exact {
        expect: first,
        value: vec![2],
    };
    // The inner kill arm acknowledges the write at the next version and drops it; the outer timeout, which would
    // apply it with an unknown reply, is taken from its queue and reaches no request.
    assert_eq!(stacked.write(&key, &exact), Outcome::Committed(second));
    let read = stacked.read(&key).expect("a read").map(|item| item.value);
    assert_eq!(read, Some(vec![1]));
    let counts = faults.borrow();
    assert_eq!((counts.queued(1), counts.queued(2)), (0, 0));
}

/// An outage of the outer of two stacked reaches stops a request at the outer reach. The outer actor counts the
/// request as stopped, and the inner actor and the store count nothing of it, so the key's `passed` sum stays the
/// store's count plus the inner actor's reads and writes.
#[test]
fn an_outage_of_the_outer_reach_stops_a_request_before_the_inner_reach_counts_it() {
    let store = Shared::new();
    let faults = Rc::new(RefCell::new(ActorFaults::default()));
    let mut stacked = Faulted {
        inner: reach(&store, 2, &faults),
        actor: 1,
        faults: faults.clone(),
    };
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    let first = super::Version::FIRST;
    assert_eq!(
        stacked.write(&key, &Write::Create(vec![1])),
        Outcome::Committed(first)
    );
    faults.borrow_mut().outage(Some(1), 5, 8);
    faults.borrow_mut().set_now(5);
    assert_eq!(stacked.read(&key), Err(super::Unavailable));
    let exact = Write::Exact {
        expect: first,
        value: vec![2],
    };
    assert_eq!(stacked.write(&key, &exact), Outcome::Unknown);
    let sent = |reads, writes, stopped| Sent {
        reads,
        writes,
        stopped,
    };
    let counts = faults.borrow();
    assert_eq!(counts.sent(1, &key), sent(1, 2, 2));
    assert_eq!(counts.sent(2, &key), sent(0, 1, 0));
    let inner = counts.sent(2, &key);
    let requests = store.0.borrow().requests(&key);
    assert_eq!((requests, counts.passed(&key)), (1, 2));
    assert_eq!(counts.passed(&key) - (inner.reads + inner.writes), requests);
    assert_eq!(store.0.borrow().commit_count(&key), 1);
}

/// A latency window charges each request of its actor inside the window its charge, once per request; `charge`
/// returns the sum and clears it, and a request of another actor or outside the window adds nothing. A request
/// inside two windows that reach its actor is charged the sum of both.
#[test]
fn a_latency_window_charges_each_of_its_actor_s_requests_and_charge_clears_the_sum() {
    let store = Shared::new();
    let faults = Rc::new(RefCell::new(ActorFaults::default()));
    let (mut one, mut two) = (reach(&store, 1, &faults), reach(&store, 2, &faults));
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    faults.borrow_mut().latency(Some(1), 2, 4, 3);
    let _ = one.read(&key);
    assert_eq!(faults.borrow_mut().charge(1), 0, "before the window");
    faults.borrow_mut().set_now(2);
    let _ = one.read(&key);
    let _ = one.write(&key, &Write::Create(vec![1]));
    let _ = two.read(&key);
    assert_eq!(faults.borrow_mut().charge(1), 6);
    assert_eq!(faults.borrow_mut().charge(1), 0);
    faults.borrow_mut().set_now(4);
    let _ = one.read(&key);
    assert_eq!(
        faults.borrow_mut().charge(1),
        0,
        "the window ends before its upper bound"
    );
    assert_eq!(
        faults.borrow_mut().charge(2),
        0,
        "a request inside another actor's window"
    );
    faults.borrow_mut().latency(None, 4, 5, 1);
    let _ = two.read(&key);
    assert_eq!(
        faults.borrow_mut().charge(2),
        1,
        "an unscoped window charges every actor"
    );
    faults.borrow_mut().latency(Some(2), 4, 5, 2);
    let _ = two.read(&key);
    assert_eq!(
        faults.borrow_mut().charge(2),
        3,
        "a request is charged every window in force"
    );
}

/// An unknown-reply window gives each write of its actor inside the window the window's arm, after any arm or write
/// arm the actor queued: a committed timeout applies the write and replies unknown, and a timeout that does not
/// commit replies unknown and leaves the key's commits as they were. Reads, writes outside the window
/// and writes of another actor pass, and a window with no actor reaches every actor.
#[test]
fn an_unknown_reply_window_times_out_its_actor_s_writes_inside_it_and_leaves_reads() {
    use super::sim::Arm;
    let store = Shared::new();
    let faults = Rc::new(RefCell::new(ActorFaults::default()));
    let (mut one, mut two) = (reach(&store, 1, &faults), reach(&store, 2, &faults));
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    let other = Key::Shard(Shard::new(2).expect("a shard"));
    let timeout = Arm::Timeout { commit: true };
    faults.borrow_mut().unknown(Some(1), 2, 4, timeout);
    let first = super::Version::FIRST;
    assert_eq!(
        one.write(&key, &Write::Create(vec![1])),
        Outcome::Committed(first),
        "before the window"
    );
    faults.borrow_mut().set_now(2);
    let exact = |expect, value| Write::Exact { expect, value };
    assert_eq!(one.write(&key, &exact(first, vec![2])), Outcome::Unknown);
    let read = one.read(&key).expect("a read inside the window");
    assert_eq!(
        read.map(|item| item.value),
        Some(vec![2]),
        "the timed-out write committed and the read passed"
    );
    assert_eq!(
        two.write(&other, &Write::Create(vec![3])),
        Outcome::Committed(first),
        "another actor's write passes"
    );
    faults.borrow_mut().arm(1, Arm::Failure { commit: false });
    let second = first.next().expect("a second version");
    assert_eq!(one.write(&key, &exact(second, vec![4])), Outcome::Unknown);
    assert_eq!(
        store.0.borrow().commit_count(&key),
        2,
        "the queued arm went first and did not commit"
    );
    faults.borrow_mut().arm_write(1, Arm::Pass);
    let third = second.next().expect("a third version");
    assert_eq!(
        one.write(&key, &exact(second, vec![5])),
        Outcome::Committed(third),
        "a queued write arm goes before the window's arm"
    );
    assert_eq!(one.write(&key, &exact(third, vec![6])), Outcome::Unknown);
    faults.borrow_mut().set_now(4);
    let fourth = third.next().expect("a fourth version");
    let fifth = fourth.next().expect("a fifth version");
    assert_eq!(
        one.write(&key, &exact(fourth, vec![7])),
        Outcome::Committed(fifth),
        "the window ends before its upper bound"
    );
    faults
        .borrow_mut()
        .unknown(None, 4, 5, Arm::Timeout { commit: false });
    assert_eq!(
        two.write(&other, &exact(first, vec![8])),
        Outcome::Unknown,
        "an unscoped window reaches every actor"
    );
    assert_eq!(
        store.0.borrow().commit_count(&other),
        1,
        "the window's timeout did not commit the write"
    );
}

/// The store double records, for each key, the commit position of each version whose write returned an acknowledged
/// commit to its caller: a passed write, and a duplicated write's first application. A commit whose reply timed out,
/// a write acknowledged with no commit and a write the store did not commit record none, and neither does a held
/// write that commits inside the request of a write acknowledged with no commit, nor a parked write that `release`
/// applies.
#[test]
fn the_store_double_records_the_commit_each_acknowledged_reply_belongs_to() {
    use super::Version;
    use super::sim::Arm;
    let store = Shared::new();
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    let other = Key::Shard(Shard::new(2).expect("a shard"));
    let mut writer = store.clone();
    let first = Version::FIRST;
    let at = |n: u64| (1..n).fold(first, |version, _| version.next().expect("a next version"));
    let exact = |expect: u64, value: u8| Write::Exact {
        expect: at(expect),
        value: vec![value],
    };
    assert_eq!(
        writer.write(&key, &Write::Create(vec![1])),
        Outcome::Committed(first)
    );
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(writer.write(&key, &exact(1, 2)), Outcome::Unknown);
    store.schedule(Arm::Timeout { commit: false });
    assert_eq!(writer.write(&key, &exact(2, 3)), Outcome::Unknown);
    store.schedule(Arm::LostWrite);
    assert_eq!(writer.write(&key, &exact(2, 4)), Outcome::Committed(at(3)));
    assert_eq!(writer.write(&key, &exact(2, 5)), Outcome::Committed(at(3)));
    assert!(matches!(
        writer.write(&key, &exact(1, 6)),
        Outcome::NotCommitted(_)
    ));
    store.schedule(Arm::Duplicate);
    assert_eq!(writer.write(&key, &exact(3, 7)), Outcome::Committed(at(4)));
    let _ = writer.read(&key);
    assert_eq!(
        writer.write(&other, &Write::Create(vec![8])),
        Outcome::Committed(first)
    );
    // The held write commits inside the lost write's request, at the position before the one that reply names.
    store.schedule(Arm::Delay);
    assert_eq!(writer.write(&key, &exact(4, 9)), Outcome::Unknown);
    store.schedule(Arm::LostWrite);
    assert_eq!(writer.write(&key, &exact(4, 10)), Outcome::Committed(at(6)));
    {
        let sim = store.0.borrow();
        assert_eq!(sim.commit_count(&key), 5);
        assert_eq!(
            sim.acknowledged(&key),
            [1, 3, 4],
            "the held write's commit belongs to no acknowledged reply"
        );
    }
    // A parked write's reply was unknown, and its release commits it outside any request.
    store.schedule(Arm::Hold);
    assert_eq!(writer.write(&key, &exact(5, 11)), Outcome::Unknown);
    assert_eq!(store.release(), [Outcome::Committed(at(6))]);
    let sim = store.0.borrow();
    assert_eq!(sim.commit_count(&key), 6);
    assert_eq!(
        sim.acknowledged(&key),
        [1, 3, 4],
        "the released write's commit belongs to no acknowledged reply"
    );
    assert_eq!(
        sim.replied.get(&key),
        Some(&5),
        "each lost write's reply counts and holds no position"
    );
    assert_eq!(sim.acknowledged(&other), [1]);
    assert_eq!(
        sim.acknowledged(&Key::Shard(Shard::new(3).expect("a shard"))),
        [0usize; 0]
    );
}

/// The store double lists the writes of a key it has yet to apply, the held ones ahead of the parked ones: a delayed
/// write until the next request that holds nothing applies it, and a parked write until its release. It lists none
/// under a key no such write names.
#[test]
fn the_store_double_lists_a_key_s_held_and_parked_writes_until_each_applies() {
    use super::sim::Arm;
    let store = Shared::new();
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    let other = Key::Shard(Shard::new(2).expect("a shard"));
    let mut writer = store.clone();
    let deferred = |of: &Key| -> Vec<Write> { store.0.borrow().deferred(of).cloned().collect() };
    let (parked, held) = (Write::Create(vec![1]), Write::Create(vec![2]));
    store.schedule(Arm::Hold);
    assert_eq!(writer.write(&key, &parked), Outcome::Unknown);
    store.schedule(Arm::Delay);
    assert_eq!(writer.write(&key, &held), Outcome::Unknown);
    assert_eq!(deferred(&key), [held, parked.clone()]);
    assert_eq!(deferred(&other), []);
    let _ = writer.read(&other);
    assert_eq!(deferred(&key), [parked], "the read applied the held write");
    store.release();
    assert_eq!(deferred(&key), []);
}

/// A clone of the store double shares its source's tables until one of the two changes one. What the clone commits,
/// parks and counts stays out of the source, and the source's later commit stays out of the clone: each store ends
/// with the first version and its own second, the serials one and two as their writers and the positions one and
/// two acknowledged, and the clone alone holds a parked write, its third request, and a third version behind its
/// release. A store that wrote through a share fails the source's readings, and one that refused a change while a
/// clone holds a share fails the clone's commit.
#[test]
fn what_a_clone_commits_parks_and_counts_stays_out_of_its_source() {
    use super::sim::{Arm, SimStore};
    use super::{Item, Version};
    let key = Key::Shard(Shard::new(1).expect("a shard"));
    let second = Version::FIRST.next().expect("a second version");
    let third = second.next().expect("a third version");
    let exact = |expect, value: u8| Write::Exact {
        expect,
        value: vec![value],
    };
    let item = |version, value: u8| Item {
        version,
        value: vec![value],
    };
    let mut source = SimStore::new();
    assert_eq!(
        source.write(&key, &Write::Create(vec![1])),
        Outcome::Committed(Version::FIRST)
    );
    let mut clone = source.clone();
    assert_eq!(
        clone.write(&key, &exact(Version::FIRST, 2)),
        Outcome::Committed(second)
    );
    clone.schedule(Arm::Hold);
    assert_eq!(clone.write(&key, &exact(second, 4)), Outcome::Unknown);
    assert_eq!(source.versions(&key), [item(Version::FIRST, 1)]);
    assert_eq!(source.acknowledged(&key), [1]);
    assert_eq!(source.writer(&key, 1), None);
    assert_eq!(
        source.write(&key, &exact(Version::FIRST, 3)),
        Outcome::Committed(second)
    );
    assert_eq!(
        clone.versions(&key),
        [item(Version::FIRST, 1), item(second, 2)]
    );
    assert_eq!(
        source.versions(&key),
        [item(Version::FIRST, 1), item(second, 3)]
    );
    for store in [&source, &clone] {
        assert_eq!(store.acknowledged(&key), [1, 2]);
        assert_eq!(
            (store.writer(&key, 0), store.writer(&key, 1)),
            (Some(1), Some(2))
        );
        assert_eq!(store.replied.get(&key), Some(&2));
    }
    assert_eq!((source.requests(&key), clone.requests(&key)), (2, 3));
    assert_eq!((source.parked().len(), clone.parked().len()), (0, 1));
    assert_eq!(clone.release(), [Outcome::Committed(third)]);
    assert_eq!(clone.writer(&key, 2), Some(3));
    assert_eq!(
        (source.commit_count(&key), clone.commit_count(&key)),
        (2, 3)
    );
}

/// The store double counts each key's requests through a run on one key, a change of key and a return: two reads of
/// one key, one of another and a third of the first count three and one, four in all, and a key that received none
/// counts none. A count that dropped a key's requests at the change, or that summed a key once for each of its
/// runs, fails the case.
#[test]
fn the_store_double_counts_each_key_s_requests_across_a_change_of_key() {
    use super::sim::SimStore;
    let [one, other, none] = [1, 2, 3].map(|shard| Key::Shard(Shard::new(shard).expect("a shard")));
    let mut store = SimStore::new();
    for key in [one, one, other, one] {
        let _ = store.read(&key);
    }
    let counts = |store: &SimStore| [one, other, none].map(|key| store.requests(&key));
    assert_eq!(counts(&store), [3, 1, 0]);
    assert_eq!(store.asked(), 4);
    let mut clone = store.clone();
    let _ = clone.read(&other);
    assert_eq!((counts(&store), store.asked()), ([3, 1, 0], 4));
    assert_eq!((counts(&clone), clone.asked()), ([3, 2, 0], 5));
}
