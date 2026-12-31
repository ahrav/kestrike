use std::collections::VecDeque;

use crate::failover::records::{CoveragePage, Record, ShardRecord};
use crate::storage::store::sim::{Arm, Asking, MemLog, Shared};
use crate::storage::store::{
    Ask, Client, Key, Outcome, Pace, Read, RecordClass, Refusal, StoreError, Tallied, Version,
    Write,
};
use crate::storage::store_tests::{advance, overwrite, seeded, shard, stored};

fn key() -> Key {
    Key::Shard(shard())
}

fn page_key() -> Key {
    Key::Page(shard(), 0)
}

fn asking() -> (Shared, Asking, Client<Asking, MemLog>) {
    let store = seeded();
    let asking = Asking::over(&store);
    let client = Client::open(asking.clone(), MemLog::default()).unwrap();
    (store, asking, client)
}

fn step(client: &mut Client<Asking, MemLog>) -> Result<Read<ShardRecord>, StoreError> {
    let read = client.read::<ShardRecord>(key()).unwrap();
    let same = *read.value();
    client.asking(|client| client.replace(&read, same))
}

fn asks(asking: &Asking) -> Vec<(Ask, Pace)> {
    let asks = asking.asks.borrow();
    asks.iter().map(|&(_, ask, pace)| (ask, pace)).collect()
}

fn brisk() -> (Shared, Asking, Client<Asking, MemLog>) {
    let (store, asking, mut client) = asking();
    step(&mut client).expect("the first write commits");
    assert_eq!(asks(&asking), [(Ask::Full, Pace::Brisk)]);
    asking.asks.borrow_mut().clear();
    (store, asking, client)
}

fn arm(asking: &Asking, arms: impl IntoIterator<Item = Arm>) {
    asking.record.borrow_mut().extend(arms);
}

fn counts(client: &Client<Asking, MemLog>) -> (u64, u64, u64) {
    let tally = client.outcomes();
    (
        tally.get(RecordClass::Shard, Tallied::Unknown),
        tally.get(RecordClass::Shard, Tallied::Refused),
        client.silent(),
    )
}

const REFUSED: Outcome = Outcome::NotCommitted(Refusal::Condition);

#[test]
fn a_client_asks_under_the_full_deadline_until_a_brisk_commit_and_under_the_short_one_from_then() {
    let (store, asking, mut client) = asking();
    let (first, _) = stored(&store);
    for _ in 0..3 {
        step(&mut client).expect("each write commits");
    }
    assert_eq!(
        asks(&asking),
        [
            (Ask::Full, Pace::Brisk),
            (Ask::Short, Pace::Brisk),
            (Ask::Short, Pace::Brisk)
        ]
    );
    assert_eq!(stored(&store).0.get(), first.get() + 3);
    assert_eq!(counts(&client), (0, 0, 0));
}

#[test]
fn a_write_outside_the_scope_is_no_ask() {
    let (store, asking, mut client) = brisk();
    let read = client.read::<ShardRecord>(key()).unwrap();
    arm(&asking, [Arm::Hold]);
    let written = client.replace(&read, *read.value());
    assert_eq!(written.err(), Some(StoreError::Unknown));
    assert!(asks(&asking).is_empty(), "the write was sent as no ask");
    assert_eq!(store.0.borrow().parked().len(), 1);
    assert_eq!(counts(&client), (1, 0, 0));
}

#[test]
fn a_silent_ask_is_asked_once_more_and_lands_refused_behind_the_second_ask_s_commit() {
    let (store, asking, mut client) = brisk();
    let (before, value) = stored(&store);
    arm(&asking, [Arm::Hold]);
    let committed = step(&mut client).expect("the second ask commits");
    assert_eq!(committed.version(), before.next().unwrap());
    assert_eq!(
        asks(&asking),
        [(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Brisk)]
    );
    assert_eq!(
        counts(&client),
        (1, 0, 1),
        "one unknown outcome, one silent ask"
    );
    let again = Write::Exact {
        expect: before,
        value: value.encode(),
    };
    assert_eq!(
        store.0.borrow().parked().iter().collect::<Vec<_>>(),
        [&(key(), again)],
        "the parked ask is the write the second ask committed"
    );
    assert_eq!(store.release(), [REFUSED]);
    assert_eq!(stored(&store), (before.next().unwrap(), value));
    step(&mut client).expect("the write behind the silent ask commits");
    step(&mut client).expect("and the one behind it");
    assert_eq!(
        asks(&asking)[2..],
        [(Ask::Full, Pace::Brisk), (Ask::Short, Pace::Brisk)]
    );
}

#[test]
fn two_asks_with_no_reply_return_unknown_and_land_refused_behind_the_next_commit() {
    let (store, asking, mut client) = brisk();
    let (before, value) = stored(&store);
    arm(&asking, [Arm::Hold, Arm::Hold]);
    assert_eq!(step(&mut client).err(), Some(StoreError::Unknown));
    assert_eq!(
        asks(&asking),
        [(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Slow)]
    );
    assert_eq!(counts(&client), (2, 0, 1));
    assert_eq!(stored(&store), (before, value), "neither write has landed");
    let next = step(&mut client).expect("the next write commits");
    assert_eq!(next.version(), before.next().unwrap());
    assert_eq!(asks(&asking)[2], (Ask::Full, Pace::Brisk));
    assert_eq!(store.release(), [REFUSED, REFUSED]);
    assert_eq!(stored(&store), (before.next().unwrap(), value));
}

#[test]
fn behind_a_silent_ask_a_refused_second_ask_returns_unknown() {
    for own in [false, true] {
        let (store, asking, mut client) = brisk();
        let (before, value) = stored(&store);
        let other = ShardRecord {
            attempts: value.attempts + 1,
            ..value
        };
        match own {
            true => arm(&asking, [Arm::Takes { us: 300_000 }]),
            false => {
                arm(&asking, [Arm::Hold]);
                let read = client.read::<ShardRecord>(key()).unwrap();
                let between = store.clone();
                let landed = Box::new(move || overwrite(&between, &read, &other));
                *asking.rest.borrow_mut() = Some(landed as Box<dyn FnOnce()>);
            }
        }
        assert_eq!(
            step(&mut client).err(),
            Some(StoreError::Unknown),
            "own {own}"
        );
        assert_eq!(
            asks(&asking),
            [(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Brisk)],
            "own {own}"
        );
        assert_eq!(
            counts(&client),
            (1, 1, 1),
            "own {own}: the second ask counts refused"
        );
        let holds = match own {
            true => value,
            false => other,
        };
        assert_eq!(stored(&store), (before.next().unwrap(), holds), "own {own}");
        let landed = match own {
            true => vec![],
            false => vec![REFUSED],
        };
        assert_eq!(store.release(), landed, "own {own}");
    }
}

#[test]
fn a_store_that_answers_each_write_late_commits_each_write_of_a_new_client_with_one_ask() {
    const MINUTE_US: u64 = 60_000_000;
    let cases = [
        (260_000, MINUTE_US),
        (300_000, MINUTE_US),
        (500_000, 60 * MINUTE_US),
        (900_000, 60 * MINUTE_US),
    ];
    for (us, span_us) in cases {
        let writes = (span_us / us) as usize;
        let (store, asking, mut client) = asking();
        let (before, _) = stored(&store);
        for _ in 0..writes {
            arm(&asking, [Arm::Takes { us }]);
            step(&mut client).unwrap_or_else(|error| panic!("{us} us: {error:?}"));
        }
        assert!(
            asks(&asking) == vec![(Ask::Full, Pace::Slow); writes],
            "{us} us: a write left as another ask than one under the full deadline"
        );
        assert_eq!(
            stored(&store).0.get(),
            before.get() + writes as u64,
            "{us} us"
        );
        assert_eq!(counts(&client), (0, 0, 0), "{us} us");
    }
}

#[test]
fn a_store_that_turns_slow_costs_one_write_and_every_later_write_commits_with_one_ask() {
    for us in [260_000, 300_000, 500_000, 900_000] {
        let (store, asking, mut client) = brisk();
        let (before, _) = stored(&store);
        arm(&asking, [Arm::Takes { us }, Arm::Takes { us }]);
        assert_eq!(
            step(&mut client).err(),
            Some(StoreError::Unknown),
            "{us} us"
        );
        assert_eq!(
            asks(&asking),
            [(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Slow)],
            "{us} us"
        );
        for _ in 0..59 {
            arm(&asking, [Arm::Takes { us }]);
            step(&mut client).unwrap_or_else(|error| panic!("{us} us: {error:?}"));
        }
        assert_eq!(asks(&asking)[2..], [(Ask::Full, Pace::Slow); 59], "{us} us");
        assert_eq!(
            stored(&store).0.get(),
            before.get() + 60,
            "{us} us: the silent ask's commit and fifty-nine more"
        );
        assert_eq!(client.silent(), 1, "{us} us");
    }
}

#[test]
fn a_reply_that_came_is_not_asked_again() {
    let cases = [
        (Arm::Failure { commit: false }, StoreError::Unknown),
        (Arm::Unavailable, StoreError::Unknown),
        (Arm::Throttled { commit: false }, StoreError::Unknown),
        (Arm::Unsent, StoreError::Refused(Refusal::Unsent)),
    ];
    for (armed, error) in cases {
        let (_, asking, mut client) = brisk();
        arm(&asking, [armed]);
        assert_eq!(step(&mut client).err(), Some(error), "{armed:?}");
        assert_eq!(asks(&asking).len(), 1, "{armed:?}");
        assert_eq!(asks(&asking)[0].0, Ask::Short, "{armed:?}");
        assert_eq!(client.silent(), 0, "{armed:?}");
    }
    let (store, asking, mut client) = brisk();
    let read = client.read::<ShardRecord>(key()).unwrap();
    overwrite(&store, &read, read.value());
    let outpaced = client.asking(|client| client.replace(&read, *read.value()));
    assert_eq!(
        outpaced.err(),
        Some(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(asks(&asking), [(Ask::Short, Pace::Brisk)]);
}

#[test]
fn a_page_write_beside_a_silent_ask_keeps_its_answer_and_is_sent_once() {
    let (store, asking, mut client) = brisk();
    let (before, _) = stored(&store);
    let page = client.read::<CoveragePage>(page_key()).unwrap();
    let read = client.read::<ShardRecord>(key()).unwrap();
    let paged = store.0.borrow().requests(&page_key());
    arm(&asking, [Arm::Hold]);
    let next = CoveragePage {
        fence: page.value().fence + (1 << 32),
        ..page.value().clone()
    };
    let (pages, led) = client.replace_beside([(&page, next.clone())], |client| {
        client.asking(|client| client.replace(&read, *read.value()))
    });
    let written = pages[0].as_ref().expect("the page's write committed");
    assert_eq!(
        (written.version(), written.value()),
        (page.version().next().unwrap(), &next)
    );
    assert_eq!(led.unwrap().version(), before.next().unwrap());
    let calls: Vec<_> = (asking.asks.borrow().iter())
        .map(|(keys, ask, pace)| (keys.clone(), *ask, *pace))
        .collect();
    assert_eq!(
        calls,
        [
            (vec![page_key(), key()], Ask::Short, Pace::Silent),
            (vec![key()], Ask::Rest, Pace::Brisk)
        ]
    );
    assert_eq!(
        store.0.borrow().requests(&page_key()),
        paged + 1,
        "one write of the page"
    );
    assert_eq!(store.release(), [REFUSED]);
}

#[test]
fn a_client_that_a_page_s_commit_withdrew_sends_no_second_ask() {
    let (store, asking, mut client) = brisk();
    let page = client.read::<CoveragePage>(page_key()).unwrap();
    let read = client.read::<ShardRecord>(key()).unwrap();
    advance(&store, page_key());
    let record = store.0.borrow().requests(&key());
    store.schedule(Arm::DoubleWin);
    arm(&asking, [Arm::Hold]);
    let (pages, led) = client.replace_beside([(&page, page.value().clone())], |client| {
        client.asking(|client| client.replace(&read, *read.value()))
    });
    assert!(
        matches!(pages[0], Err(StoreError::Regression(_))),
        "{pages:?}"
    );
    assert_eq!(led.err(), Some(StoreError::Unknown));
    assert!(client.withdrawn());
    assert_eq!(asks(&asking), [(Ask::Short, Pace::Silent)]);
    assert_eq!(
        store.0.borrow().requests(&key()),
        record + 1,
        "one write of the record"
    );
    assert_eq!(client.silent(), 1);
}

#[test]
fn two_asks_of_one_write_commit_at_most_once_under_each_pair_of_arms() {
    let firsts = [
        Arm::Hold,
        Arm::Delay,
        Arm::Timeout { commit: true },
        Arm::Timeout { commit: false },
        Arm::Takes { us: 400_000 },
    ];
    let seconds = [
        Arm::Pass,
        Arm::Hold,
        Arm::Timeout { commit: true },
        Arm::Failure { commit: true },
        Arm::Takes { us: 800_000 },
    ];
    for first in firsts {
        for second in seconds {
            let (store, asking, mut client) = brisk();
            let (before, value) = stored(&store);
            arm(&asking, VecDeque::from([first, second]));
            let stepped = step(&mut client);
            store.0.borrow_mut().delay_parked();
            let after: Version = client.read::<ShardRecord>(key()).unwrap().version();
            let (holds, record) = stored(&store);
            assert_eq!(record, value, "{first:?} then {second:?}");
            assert_eq!(holds, after, "{first:?} then {second:?}");
            assert!(
                after == before || Some(after) == before.next(),
                "{first:?} then {second:?}: {before:?} to {after:?}"
            );
            if let Ok(committed) = stepped {
                assert_eq!(
                    (second, committed.version()),
                    (Arm::Pass, after),
                    "{first:?} then {second:?}: only an acknowledged commit of the second ask is a result"
                );
            }
            assert_eq!(asks(&asking).len(), 2, "{first:?} then {second:?}");
        }
    }
}
