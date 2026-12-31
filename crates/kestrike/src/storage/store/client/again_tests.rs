use crate::failover::records::{CoveragePage, Record, ShardRecord};
use crate::storage::store::sim::{Arm, Asking, FULL_US, MemLog, Shared};
use crate::storage::store::{
    Ask, Client, Key, Pace, Read, RecordClass, StoreError, Tallied, Version, Write,
};
use crate::storage::store_tests::{advance, seeded, shard, stored};

const HOLDS: (u64, u64) = (1_000, 100_000);

fn key() -> Key {
    Key::Shard(shard())
}

fn page_key() -> Key {
    Key::Page(shard(), 0)
}

fn opened(asking: Asking) -> (Asking, Client<Asking, MemLog>) {
    let client = Client::open(asking.clone(), MemLog::default()).unwrap();
    (asking, client)
}

fn clocked() -> (Shared, Asking, Client<Asking, MemLog>) {
    let store = seeded();
    let (asking, client) = opened(Asking::over(&store).clocked());
    (store, asking, client)
}

fn written(
    client: &mut Client<Asking, MemLog>,
    holds: (u64, u64),
) -> Result<Read<ShardRecord>, StoreError> {
    let read = client.read::<ShardRecord>(key()).unwrap();
    let same = *read.value();
    client.again(holds, |client| client.replace(&read, same))
}

fn asks(asking: &Asking) -> Vec<Ask> {
    let asks = asking.asks.borrow();
    asks.iter().map(|&(_, ask, _)| ask).collect()
}

fn unknown(client: &Client<Asking, MemLog>) -> u64 {
    client.outcomes().get(RecordClass::Shard, Tallied::Unknown)
}

fn version(store: &Shared) -> Version {
    stored(store).0
}

fn rewrite(store: &Shared) -> Write {
    let (expect, record) = stored(store);
    Write::Exact {
        expect,
        value: record.encode(),
    }
}

#[test]
fn a_silent_ask_that_landed_and_a_throttled_second_ask_end_unknown_with_no_third_ask() {
    let (store, asking, mut client) = clocked();
    let read = client.read::<ShardRecord>(key()).unwrap();
    let same = *read.value();
    client
        .asking(|client| client.replace(&read, same))
        .expect("a brisk commit, so the next ask is short");
    asking.asks.borrow_mut().clear();
    let before = version(&store);
    asking
        .record
        .borrow_mut()
        .extend([Arm::Takes { us: 300_000 }, Arm::Throttled { commit: false }]);
    let read = client.read::<ShardRecord>(key()).unwrap();
    let stepped = client.again(HOLDS, |client| {
        client.asking(|client| client.replace(&read, same))
    });
    assert_eq!(stepped.err(), Some(StoreError::Unknown));
    let asked = asking.asks.borrow();
    let paces: Vec<(Ask, Pace)> = asked.iter().map(|&(_, ask, pace)| (ask, pace)).collect();
    assert_eq!(
        paces,
        [(Ask::Short, Pace::Silent), (Ask::Rest, Pace::Slow)],
        "the wrong form asks a third time and meets its own commit as a failed condition"
    );
    assert_eq!(asking.clock.get(), Some(0));
    assert_eq!(
        version(&store),
        before.next().unwrap(),
        "the silent ask landed"
    );
    let found = client.read::<ShardRecord>(key()).unwrap();
    assert_eq!(found.version(), before.next().unwrap());
    assert_eq!(
        found.value(),
        &same,
        "the read finds the caller's own record"
    );
}

#[test]
fn a_write_answered_throttled_once_is_asked_again_and_commits_once() {
    let (store, asking, mut client) = clocked();
    let before = version(&store);
    let first = rewrite(&store);
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: false });
    let committed = written(&mut client, HOLDS).expect("the second ask commits");
    assert_eq!(committed.version(), before.next().unwrap());
    assert_eq!(version(&store), before.next().unwrap());
    assert_eq!(asks(&asking), [Ask::Full, Ask::Rest]);
    assert_eq!(*asking.leads.borrow(), [first.clone(), first]);
    assert_eq!(asking.clock.get(), Some(HOLDS.0));
    assert_eq!(unknown(&client), 1);
}

#[test]
fn a_throttled_write_that_committed_returns_unknown_at_the_second_ask_s_failed_condition() {
    let (store, asking, mut client) = clocked();
    let before = version(&store);
    let first = rewrite(&store);
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: true });
    assert_eq!(
        written(&mut client, HOLDS).err(),
        Some(StoreError::Unknown),
        "the wrong form reports the second ask's failed condition as another writer's commit"
    );
    assert_eq!(asks(&asking), [Ask::Full, Ask::Rest]);
    assert_eq!(
        *asking.leads.borrow(),
        [first.clone(), first],
        "the wrong form builds the second ask from the record the store holds by then"
    );
    assert_eq!(
        version(&store),
        before.next().unwrap(),
        "the throttled ask committed and the second ask committed nothing"
    );
    let found = client.read::<ShardRecord>(key()).unwrap();
    assert_eq!(found.version(), before.next().unwrap());
}

#[test]
fn a_write_throttled_at_every_ask_ends_unknown_after_the_longest_hold() {
    let (store, asking, mut client) = clocked();
    let before = version(&store);
    let first = rewrite(&store);
    asking.every.set(Some(Arm::Throttled { commit: false }));
    assert_eq!(written(&mut client, HOLDS).err(), Some(StoreError::Unknown));
    let holds = [1_000, 2_000, 4_000, 8_000, 16_000, 32_000, 64_000, 100_000];
    assert_eq!(asks(&asking).len(), 1 + holds.len());
    assert_eq!(asks(&asking)[1..], [Ask::Rest; 8]);
    assert_eq!(*asking.leads.borrow(), vec![first; 1 + holds.len()]);
    assert_eq!(asking.clock.get(), Some(holds.iter().sum()));
    assert_eq!(unknown(&client), 1 + holds.len() as u64);
    assert_eq!(version(&store), before);
}

#[test]
fn a_pause_that_would_reach_the_first_ask_s_deadline_is_not_taken_and_the_asks_end() {
    let (store, asking, mut client) = clocked();
    let before = version(&store);
    asking.every.set(Some(Arm::Throttled { commit: false }));
    let sent = store.0.borrow().requests(&key());
    assert_eq!(
        written(&mut client, (250_000, 4_000_000)).err(),
        Some(StoreError::Unknown)
    );
    assert_eq!(
        asks(&asking),
        [Ask::Full, Ask::Rest, Ask::Rest],
        "asks at 0, 250 and 750 ms; the wrong form pauses 1,000 ms more and asks at 1,750 ms"
    );
    assert_eq!(
        asking.clock.get(),
        Some(750_000),
        "the call ends inside the first ask's deadline of 1 s"
    );
    let read = 1;
    assert_eq!(store.0.borrow().requests(&key()), sent + read + 3);
    assert_eq!(unknown(&client), 3);
    assert_eq!(version(&store), before);
}

#[test]
fn a_pause_is_taken_where_it_ends_ahead_of_the_deadline_and_refused_where_it_ends_at_it() {
    for (hold, asked, clock) in [
        (FULL_US - 1, vec![Ask::Full, Ask::Rest], FULL_US - 1),
        (FULL_US, vec![Ask::Full], 0),
    ] {
        let (_, asking, mut client) = clocked();
        asking.every.set(Some(Arm::Throttled { commit: false }));
        assert_eq!(
            written(&mut client, (hold, hold)).err(),
            Some(StoreError::Unknown)
        );
        assert_eq!(asks(&asking), asked, "a pause of {hold} us");
        assert_eq!(asking.clock.get(), Some(clock), "a pause of {hold} us");
    }
}

#[test]
fn an_ask_whose_turn_comes_at_the_first_ask_s_deadline_is_not_sent() {
    let (store, asking, mut client) = clocked();
    asking.every.set(Some(Arm::Throttled { commit: false }));
    let sent = store.0.borrow().requests(&key());
    let clock = asking.clock.clone();
    *asking.rest.borrow_mut() = Some(Box::new(move || clock.set(Some(FULL_US))));
    assert_eq!(written(&mut client, HOLDS).err(), Some(StoreError::Unknown));
    assert_eq!(asks(&asking), [Ask::Full, Ask::Rest]);
    let read = 1;
    assert_eq!(
        store.0.borrow().requests(&key()),
        sent + read + 1,
        "the store sends the first ask alone"
    );
}

#[test]
fn a_pause_shorter_than_the_deadline_is_refused_where_it_would_cross_it() {
    let (store, asking, mut client) = clocked();
    asking.every.set(Some(Arm::Throttled { commit: false }));
    let sent = store.0.borrow().requests(&key());
    assert_eq!(
        written(&mut client, (400_000, 800_000)).err(),
        Some(StoreError::Unknown)
    );
    assert_eq!(
        asks(&asking),
        [Ask::Full, Ask::Rest],
        "asks at 0 and 400 ms; the wrong form counts the deadline from the pause's start and pauses to 1,200 ms"
    );
    assert_eq!(asking.clock.get(), Some(400_000));
    let read = 1;
    assert_eq!(store.0.borrow().requests(&key()), sent + read + 2);
}

#[test]
fn a_zero_pause_behind_a_spent_deadline_reads_the_clock() {
    let (_, asking, mut client) = clocked();
    asking.every.set(Some(Arm::Throttled { commit: false }));
    assert_eq!(
        written(&mut client, (FULL_US, FULL_US)).err(),
        Some(StoreError::Unknown)
    );
    asking.clock.set(Some(FULL_US));
    assert_eq!(
        client.pause(0),
        Some(FULL_US),
        "the wrong form refuses a zero pause and the caller reads no clock"
    );
}

#[test]
fn a_store_with_no_clock_is_asked_once() {
    let store = seeded();
    let (asking, mut client) = opened(Asking::over(&store));
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: false });
    assert_eq!(written(&mut client, HOLDS).err(), Some(StoreError::Unknown));
    assert_eq!(asks(&asking), [Ask::Full]);
    assert_eq!(unknown(&client), 1);
}

#[test]
fn a_write_outside_the_scope_is_asked_once() {
    let (store, asking, mut client) = clocked();
    let before = version(&store);
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: false });
    let read = client.read::<ShardRecord>(key()).unwrap();
    let same = *read.value();
    assert_eq!(client.replace(&read, same).err(), Some(StoreError::Unknown));
    assert!(asks(&asking).is_empty());
    assert_eq!(asking.clock.get(), Some(0));
    assert_eq!(version(&store), before);
}

#[test]
fn a_throttled_write_behind_a_held_page_is_asked_again_alone_and_the_page_is_sent_once() {
    let (store, asking, mut client) = clocked();
    let before = version(&store);
    let first = rewrite(&store);
    let page = client.read::<CoveragePage>(page_key()).unwrap();
    let read = client.read::<ShardRecord>(key()).unwrap();
    let paged = store.0.borrow().requests(&page_key());
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: false });
    let next = CoveragePage {
        fence: page.value().fence + (1 << 32),
        ..page.value().clone()
    };
    let (pages, led) = client.replace_beside([(&page, next.clone())], |client| {
        client.again(HOLDS, |client| client.replace(&read, *read.value()))
    });
    let written = pages[0].as_ref().expect("the page's write committed");
    assert_eq!(
        (written.version(), written.value()),
        (page.version().next().unwrap(), &next)
    );
    assert_eq!(led.unwrap().version(), before.next().unwrap());
    let calls: Vec<_> = (asking.asks.borrow().iter())
        .map(|(keys, ask, _)| (keys.clone(), *ask))
        .collect();
    assert_eq!(
        calls,
        [
            (vec![page_key(), key()], Ask::Full),
            (vec![key()], Ask::Rest)
        ]
    );
    assert_eq!(*asking.leads.borrow(), [first.clone(), first]);
    assert_eq!(
        store.0.borrow().requests(&page_key()),
        paged + 1,
        "one write of the page"
    );
}

#[test]
fn a_client_that_a_page_s_commit_withdrew_sends_no_ask_behind_a_throttled_one() {
    let (store, asking, mut client) = clocked();
    let page = client.read::<CoveragePage>(page_key()).unwrap();
    let read = client.read::<ShardRecord>(key()).unwrap();
    advance(&store, page_key());
    let record = store.0.borrow().requests(&key());
    store.schedule(Arm::DoubleWin);
    asking
        .record
        .borrow_mut()
        .push_back(Arm::Throttled { commit: false });
    let (pages, led) = client.replace_beside([(&page, page.value().clone())], |client| {
        client.again(HOLDS, |client| client.replace(&read, *read.value()))
    });
    assert!(
        matches!(pages[0], Err(StoreError::Regression(_))),
        "{pages:?}"
    );
    assert_eq!(led.err(), Some(StoreError::Unknown));
    assert!(client.withdrawn());
    assert_eq!(asks(&asking), [Ask::Full]);
    assert_eq!(
        asking.clock.get(),
        Some(0),
        "no pause behind the withdrawal"
    );
    assert_eq!(
        store.0.borrow().requests(&key()),
        record + 1,
        "one write of the record"
    );
}
