//! The store client's outcome tally and watermark alarm (MONITORS-OBSERVE): each tallied outcome counts once under
//! its record class, and the alarm keeps the first cause that withdrew the client.

use super::dynamo::{Dynamo, Exchange, Fault, text};
use super::sim::{Arm, MemLog, Recorder, Shared};
use super::{
    Alarm, Client, Key, Read, RecordClass, Regression, Relost, Resends, Store, StoreError, Tallied,
    Tally, Tracked, WatermarkLog,
};
use crate::failover::records::{
    CoveragePage, NamedCheckpoint, ShardRecord, VOLUME_MAX, VolumeId, VolumeRecord,
};
use crate::storage::store_tests::{advance, client, other_namespace, seeded, shard, withdrawn};

pub(crate) use super::client::tally_saturation_tests::totals;

/// The nonzero cells of `tally` in [`RecordClass::ALL`] then [`Tallied::ALL`] order.
pub(crate) fn nonzero(tally: Tally) -> Vec<(RecordClass, Tallied, u64)> {
    let mut cells = Vec::new();
    for class in RecordClass::ALL {
        for outcome in Tallied::ALL {
            let count = tally.get(class, outcome);
            if count != 0 {
                cells.push((class, outcome, count));
            }
        }
    }
    cells
}

fn page(at: u16) -> Key {
    Key::Page(shard(), at)
}

/// Reads `key` as `R` through `client` with the store's next read unavailable.
#[track_caller]
fn unavailable<R: Tracked, S: Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    store: &Shared,
    key: Key,
) {
    store.schedule(Arm::Unavailable);
    assert_eq!(
        client.read::<R>(key).map(drop),
        Err(StoreError::Unavailable),
        "{key:?}"
    );
}

/// A record the store double returns below the client's mark, at a lower version and `(g, E)`, reads `Regression`
/// and withdraws the client; the clean twin, the same version returned again, reads `Clear`.
#[test]
fn a_record_below_the_watermark_reads_regression() {
    let key = Key::Shard(shard());
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<ShardRecord>(key).unwrap();
    owner.bump(&read).unwrap();
    let again = owner.read::<ShardRecord>(key).unwrap();
    assert_eq!(again.version(), read.version().next().unwrap());
    assert_eq!(owner.alarm(), Alarm::Clear, "the same version read again");
    assert_eq!(owner.outcomes(), Tally::default());

    store.schedule(Arm::StaleCurrentRead);
    assert_eq!(
        owner.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(owner.alarm(), Alarm::Regression);
    withdrawn(&mut owner);
    assert_eq!(owner.alarm(), Alarm::Regression);
    assert_eq!(
        owner.outcomes(),
        Tally::default(),
        "a regression tallies nothing"
    );
}

/// A shard record whose checkpoint falls below the one adopted at its generation reads `Checkpoint`, while the
/// stale writer whose write committed at a version other than the one after its condition's reads `Regression`. The
/// clean twin, the adopted checkpoint read again by the client that adopted it, reads `Clear`.
#[test]
fn a_record_below_the_adopted_checkpoint_reads_checkpoint() {
    let key = Key::Shard(shard());
    let store = seeded();
    let (mut a, mut b) = (client(&store), client(&store));
    let (read_a, read_b) = (
        a.read::<ShardRecord>(key).unwrap(),
        b.read::<ShardRecord>(key).unwrap(),
    );
    let named = NamedCheckpoint {
        slot: 1,
        session: (3 << 32) | 2,
        capture: 1,
        units: 4,
    };
    a.replace(
        &read_a,
        ShardRecord {
            checkpoint: Some(named),
            ..*read_a.value()
        },
    )
    .unwrap();
    assert_eq!(a.alarm(), Alarm::Clear);
    let adopted = a.read::<ShardRecord>(key).unwrap();
    assert_eq!(adopted.value().checkpoint, Some(named));
    assert_eq!(a.alarm(), Alarm::Clear, "the adopted checkpoint read again");
    store.schedule(Arm::DoubleWin);
    let stale = *read_b.value();
    assert_eq!(
        b.replace(&read_b, stale).map(drop),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(b.alarm(), Alarm::Regression);
    assert_eq!(
        a.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Regression(Regression::Checkpoint(shard())))
    );
    assert_eq!(a.alarm(), Alarm::Checkpoint);
    withdrawn(&mut a);
}

/// A bump whose watermark log write fails reads `Log` and tallies one log failure under the shard class; the read
/// before it, whose log write succeeded, leaves the alarm `Clear` and the tally zero.
#[test]
fn a_failed_log_write_reads_log_and_is_tallied() {
    let key = Key::Shard(shard());
    let store = seeded();
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<ShardRecord>(key).unwrap();
    assert_eq!(
        (owner.alarm(), owner.outcomes()),
        (Alarm::Clear, Tally::default())
    );
    log.fail.set(true);
    assert_eq!(owner.bump(&read).map(drop), Err(StoreError::Log));
    assert_eq!(owner.alarm(), Alarm::Log);
    assert_eq!(
        nonzero(owner.outcomes()),
        [(RecordClass::Shard, Tallied::Log, 1)]
    );
    log.fail.set(false);
    withdrawn(&mut owner);
    assert_eq!(owner.alarm(), Alarm::Log);
}

/// A shard record that names another store instance reads `Namespace`, and the withdrawn client issues no further
/// request.
#[test]
fn a_record_of_another_store_instance_reads_namespace_and_stops_requests() {
    let key = Key::Shard(shard());
    let store = seeded();
    let recorder = Recorder::new(&store);
    let mut reader = Client::open(recorder.clone(), MemLog::default()).unwrap();
    reader.read::<ShardRecord>(key).unwrap();
    assert_eq!(reader.alarm(), Alarm::Clear);
    store.0.borrow_mut().namespace = other_namespace();
    assert_eq!(
        reader.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Namespace)
    );
    assert_eq!(reader.alarm(), Alarm::Namespace);
    assert_eq!(
        recorder.take(),
        [
            super::sim::Request::Read(key),
            super::sim::Request::Read(key)
        ],
        "the recorder saw the clean read and the read that withdrew the client"
    );
    assert_eq!(
        reader.read::<ShardRecord>(key).map(drop),
        Err(StoreError::Withdrawn)
    );
    assert_eq!(
        reader.read::<CoveragePage>(page(0)).map(drop),
        Err(StoreError::Withdrawn)
    );
    assert_eq!(
        recorder.take(),
        Vec::new(),
        "a withdrawn client issued a request"
    );
    assert_eq!(reader.alarm(), Alarm::Namespace);
}

/// A regression followed by a failed log write keeps `Regression`, the first cause: a batch reads page 0, which
/// raises a mark, then page 1 below its mark, and the log write that would record page 0's mark fails. Page 0's
/// result becomes `Log` and counts once; the regression counts nothing.
#[test]
fn a_regression_then_a_log_failure_keeps_the_first_cause() {
    let store = seeded();
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    let read = owner.read::<CoveragePage>(page(1)).unwrap();
    advance(&store, page(1));
    let raised = owner.read::<CoveragePage>(page(1)).unwrap();
    assert!(raised.version() > read.version());
    log.fail.set(true);
    store.schedule(Arm::Pass);
    store.schedule(Arm::StaleCurrentRead);
    let results: Vec<Result<(), StoreError>> = owner
        .read_all::<CoveragePage>(&[page(0), page(1)])
        .into_iter()
        .map(|result| result.map(drop))
        .collect();
    assert_eq!(
        results,
        vec![
            Err(StoreError::Log),
            Err(StoreError::Regression(Regression::Value(page(1))))
        ]
    );
    assert_eq!(owner.alarm(), Alarm::Regression);
    assert_eq!(
        nonzero(owner.outcomes()),
        [(RecordClass::Page, Tallied::Log, 1)]
    );
}

/// An unknown coverage page write, an unavailable volume read and a refused exact-version shard write each count
/// once under their own class and outcome, and none withdraws the client. The unknown page write counts under the
/// page class alone, so it reads as no shard-record write.
#[test]
fn each_tallied_outcome_counts_once_under_its_record_class() {
    let store = seeded();
    let mut owner = client(&store);
    let read: Read<CoveragePage> = owner.read(page(0)).unwrap();
    store.schedule(Arm::Timeout { commit: false });
    let fenced = CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    assert_eq!(
        owner.replace(&read, fenced).map(drop),
        Err(StoreError::Unknown)
    );
    assert_eq!(
        nonzero(owner.outcomes()),
        [(RecordClass::Page, Tallied::Unknown, 1)]
    );

    unavailable::<crate::failover::records::VolumeRecord, _, _>(
        &mut owner,
        &store,
        Key::Volume(VolumeId::new("vol-0a").unwrap()),
    );

    let key = Key::Shard(shard());
    let stale = owner.read::<ShardRecord>(key).unwrap();
    let mut other = client(&store);
    let current = other.read::<ShardRecord>(key).unwrap();
    other.bump(&current).unwrap();
    assert_eq!(
        owner.bump(&stale).map(drop),
        Err(StoreError::Refused(super::Refusal::Condition))
    );
    assert_eq!(
        nonzero(owner.outcomes()),
        [
            (RecordClass::Shard, Tallied::Refused, 1),
            (RecordClass::Volume, Tallied::Unavailable, 1),
            (RecordClass::Page, Tallied::Unknown, 1),
        ]
    );
    for (outcome, total) in [
        (Tallied::Unknown, 1),
        (Tallied::Unavailable, 1),
        (Tallied::Refused, 1),
        (Tallied::Log, 0),
    ] {
        assert_eq!(owner.outcomes().total(outcome), total, "{outcome:?}");
    }
    assert_eq!(owner.alarm(), Alarm::Clear);
    assert!(
        owner.read::<ShardRecord>(key).is_ok(),
        "the client stays admitted"
    );
    assert_eq!(other.outcomes(), Tally::default());
}

/// A client whose tally holds an unknown, an unavailable and a refused outcome under the shard and page classes and
/// an unavailable read under the volume, census and receipt classes, built by failing calls that change no record
/// and no watermark mark. A run over it starts from the records and watermark a fresh client's run starts from. A
/// log failure withdraws the client, so the log cells stay zero and the alarm stays `Clear`.
pub(crate) fn preloaded<S: super::Store, L: WatermarkLog>(
    client: &mut Client<S, L>,
    store: &Shared,
) {
    let fresh = client.watermark().clone();
    let unrelated = crate::net::ownership::Shard::new(shard().get() + 1).unwrap();
    let other = ShardRecord {
        shard: unrelated,
        ..crate::storage::store_tests::record()
    };
    unavailable::<ShardRecord, _, _>(client, store, Key::Shard(unrelated));
    store.schedule(Arm::Timeout { commit: false });
    assert_eq!(
        client.create(Key::Shard(unrelated), other).map(drop),
        Err(StoreError::Unknown)
    );
    store.schedule(Arm::Timeout { commit: false });
    assert_eq!(
        client
            .create(Key::Page(unrelated, 0), CoveragePage::default())
            .map(drop),
        Err(StoreError::Unknown)
    );
    let current = crate::storage::store_tests::stored(store).1;
    assert_eq!(
        client.create(Key::Shard(shard()), current).map(drop),
        Err(StoreError::Refused(super::Refusal::Condition))
    );
    assert_eq!(
        client
            .create(Key::Page(shard(), 0), CoveragePage::default())
            .map(drop),
        Err(StoreError::Refused(super::Refusal::Condition))
    );
    unavailable::<CoveragePage, _, _>(client, store, Key::Page(unrelated, 0));
    unavailable::<crate::failover::standbys::Census, _, _>(
        client,
        store,
        Key::Standbys(crate::failover::standbys::Zone(3)),
    );
    unavailable::<crate::failover::loss::Receipt, _, _>(client, store, Key::Replacement(unrelated));
    unavailable::<crate::failover::records::VolumeRecord, _, _>(
        client,
        store,
        Key::Volume(VolumeId::new("vol-0f").unwrap()),
    );
    assert_eq!(
        nonzero(client.outcomes()),
        [
            (RecordClass::Shard, Tallied::Unknown, 1),
            (RecordClass::Shard, Tallied::Unavailable, 1),
            (RecordClass::Shard, Tallied::Refused, 1),
            (RecordClass::Volume, Tallied::Unavailable, 1),
            (RecordClass::Page, Tallied::Unknown, 1),
            (RecordClass::Page, Tallied::Unavailable, 1),
            (RecordClass::Page, Tallied::Refused, 1),
            (RecordClass::Census, Tallied::Unavailable, 1),
            (RecordClass::Receipt, Tallied::Unavailable, 1),
        ]
    );
    assert_eq!(client.alarm(), Alarm::Clear);
    assert_eq!(client.watermark(), &fresh, "the preload raised no mark");
}

/// An unavailable read of the standby census and of a replacement receipt counts under the census and receipt
/// classes, so each key variant reads its own class, and the unavailable total sums the two classes.
#[test]
fn census_and_receipt_reads_count_under_their_own_classes() {
    let store = seeded();
    let mut reader = client(&store);
    let zone = crate::failover::standbys::Zone(3);
    unavailable::<crate::failover::standbys::Census, _, _>(
        &mut reader,
        &store,
        Key::Standbys(zone),
    );
    assert_eq!(
        nonzero(reader.outcomes()),
        [(RecordClass::Census, Tallied::Unavailable, 1)],
        "the census read counts under the census class"
    );
    unavailable::<crate::failover::loss::Receipt, _, _>(
        &mut reader,
        &store,
        Key::Replacement(shard()),
    );
    assert_eq!(
        nonzero(reader.outcomes()),
        [
            (RecordClass::Census, Tallied::Unavailable, 1),
            (RecordClass::Receipt, Tallied::Unavailable, 1),
        ]
    );
    assert_eq!(reader.outcomes().total(Tallied::Unavailable), 2);
}

/// A rerun of [`Client::create_shard`] after an unknown page create counts each store request: the refused page
/// create counts as refused though the call continues over the empty page it finds, and an unavailable reread of a
/// refused page counts as unavailable under the page class. A create over a page another writer changed counts its
/// refused page create once, though the call returns that refusal.
#[test]
fn a_create_shard_rerun_counts_its_refused_page_create_and_its_page_reread() {
    let store = Shared::new();
    let mut creator = client(&store);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        creator
            .create_shard(crate::storage::store_tests::record())
            .map(drop),
        Err(StoreError::Unknown)
    );
    assert!(
        creator
            .create_shard(crate::storage::store_tests::record())
            .is_ok()
    );
    assert_eq!(
        nonzero(creator.outcomes()),
        [
            (RecordClass::Page, Tallied::Unknown, 1),
            (RecordClass::Page, Tallied::Refused, 1),
        ]
    );
    let store = Shared::new();
    let mut creator = client(&store);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        creator
            .create_shard(crate::storage::store_tests::record())
            .map(drop),
        Err(StoreError::Unknown)
    );
    store.schedule(Arm::Pass);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        creator
            .create_shard(crate::storage::store_tests::record())
            .map(drop),
        Err(StoreError::Unavailable)
    );
    assert_eq!(
        nonzero(creator.outcomes()),
        [
            (RecordClass::Page, Tallied::Unknown, 1),
            (RecordClass::Page, Tallied::Unavailable, 1),
            (RecordClass::Page, Tallied::Refused, 1),
        ]
    );

    let store = seeded();
    advance(&store, page(0));
    let mut creator = client(&store);
    assert_eq!(
        creator
            .create_shard(crate::storage::store_tests::record())
            .map(drop),
        Err(StoreError::Refused(super::Refusal::Condition))
    );
    assert_eq!(
        nonzero(creator.outcomes()),
        [(RecordClass::Page, Tallied::Refused, 1)]
    );
}

/// A batch whose one log write fails counts `Log` once for each result the failure turned into `Log`: two pages
/// that each raised a mark count two, and so does one page that raised a mark read twice beside a page whose mark
/// was already durable, which returns its value and counts nothing.
#[test]
fn a_failed_batch_log_write_counts_each_result_it_turned_into_log() {
    let store = seeded();
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    owner.read::<CoveragePage>(page(1)).unwrap();
    log.fail.set(true);
    let results: Vec<Result<(), StoreError>> = owner
        .read_all::<CoveragePage>(&[page(0), page(0), page(1)])
        .into_iter()
        .map(|result| result.map(drop))
        .collect();
    assert_eq!(
        results,
        vec![Err(StoreError::Log), Err(StoreError::Log), Ok(())]
    );
    assert_eq!(
        nonzero(owner.outcomes()),
        [(RecordClass::Page, Tallied::Log, 2)]
    );
    assert_eq!(owner.alarm(), Alarm::Log);

    let store = seeded();
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    log.fail.set(true);
    let results: Vec<Result<(), StoreError>> = owner
        .read_all::<CoveragePage>(&[page(0), page(1)])
        .into_iter()
        .map(|result| result.map(drop))
        .collect();
    assert_eq!(results, vec![Err(StoreError::Log), Err(StoreError::Log)]);
    assert_eq!(
        nonzero(owner.outcomes()),
        [(RecordClass::Page, Tallied::Log, 2)]
    );
    assert_eq!(owner.alarm(), Alarm::Log);
}

/// If the caller's iterator unwinds before the first batch request, the commit count stays unchanged and the client
/// withdraws with `Log`. A client that an earlier regression withdrew keeps `Regression` through such an unwind.
#[test]
fn a_batch_that_unwinds_issues_no_request_and_keeps_an_earlier_cause() {
    let store = seeded();
    let unwinding = |owner: &mut Client<Shared, MemLog>, read: &Read<CoveragePage>| {
        let next = read.value().clone();
        let unwound =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                owner
                    .replace_all([Some((read, next))].into_iter().chain([None]).map(|pair| {
                        pair.unwrap_or_else(|| panic!("the caller's iterator unwinds"))
                    }))
                    .len()
            }));
        let payload = unwound.expect_err("the iterator unwound");
        assert_eq!(
            payload.downcast_ref::<&str>(),
            Some(&"the caller's iterator unwinds")
        );
    };
    let mut clean = client(&store);
    let read = clean.read::<CoveragePage>(page(1)).unwrap();
    let commits = store.0.borrow().commit_count(&page(1));
    unwinding(&mut clean, &read);
    assert_eq!(store.0.borrow().commit_count(&page(1)), commits);
    assert_eq!(clean.alarm(), Alarm::Log);

    let mut owner = client(&store);
    let read = owner.read::<CoveragePage>(page(0)).unwrap();
    let next = CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    advance(&store, page(0));
    store.schedule(Arm::DoubleWin);
    assert_eq!(
        owner.replace(&read, next).map(drop),
        Err(StoreError::Regression(Regression::Value(page(0))))
    );
    unwinding(&mut owner, &read);
    assert_eq!(owner.alarm(), Alarm::Regression);
    withdrawn(&mut owner);
}

/// A tally whose outcomes span the record classes, with a different total for each: the preload's two unknown
/// creates (shard and page), five unavailable reads (shard, volume, page, census and receipt) and two refused creates
/// (shard and page), one more refused shard create, and last one failed watermark log write, which withdraws the
/// client.
pub(crate) fn distinct() -> Tally {
    let store = seeded();
    let log = MemLog::default();
    let mut owner = Client::open(store.clone(), log.clone()).unwrap();
    preloaded(&mut owner, &store);
    let current = crate::storage::store_tests::stored(&store).1;
    assert_eq!(
        owner.create(Key::Shard(shard()), current).map(drop),
        Err(StoreError::Refused(super::Refusal::Condition))
    );
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    log.fail.set(true);
    assert_eq!(owner.bump(&read).map(drop), Err(StoreError::Log));
    owner.outcomes()
}

/// A tally's gain over an earlier tally of the same client counts only the outcomes tallied between the two: a
/// baseline taken after an unavailable read leaves that read out of the gain and keeps a later unknown write.
#[test]
fn a_tally_since_a_baseline_counts_only_the_outcomes_after_it() {
    let store = seeded();
    let mut owner = client(&store);
    unavailable::<ShardRecord, _, _>(&mut owner, &store, Key::Shard(shard()));
    let baseline = owner.outcomes();
    assert_eq!(baseline.since(&baseline), Tally::default());
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    store.schedule(Arm::Timeout { commit: false });
    assert_eq!(owner.bump(&read).map(drop), Err(StoreError::Unknown));
    assert_eq!(
        nonzero(owner.outcomes().since(&baseline)),
        [(RecordClass::Shard, Tallied::Unknown, 1)]
    );
    assert_eq!(
        nonzero(owner.outcomes()),
        [
            (RecordClass::Shard, Tallied::Unknown, 1),
            (RecordClass::Shard, Tallied::Unavailable, 1)
        ]
    );
}

/// A store that records the size of each [`Store::write_all`] call it receives.
struct Calls(Shared, std::rc::Rc<std::cell::RefCell<Vec<usize>>>);

impl Store for Calls {
    fn read(&mut self, key: &Key) -> Result<Option<super::Item>, super::Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &super::Write) -> super::Outcome {
        self.0.write(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, super::Write)]) -> Vec<super::Outcome> {
        self.1.borrow_mut().push(writes.len());
        self.0.write_all(writes)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

/// A batch of two page writes reaches the store as one `write_all` call of two writes. Page 0's write is stale and
/// the store double commits it past the version after its condition's, which is a regression and withdraws the
/// client. Page 1's write, issued in the same call, commits at the store; the client reports it `Unknown`, counts
/// it once, and keeps page 1's mark at the version it read. A client that issues the pairs one `write` at a time
/// fails the call count, and one that adopts a commit judged behind the withdrawal fails the result and the mark.
#[test]
fn a_batch_reaches_the_store_as_one_call_and_adopts_nothing_behind_a_withdrawal() {
    let store = seeded();
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let counted = Calls(store.clone(), std::rc::Rc::clone(&calls));
    let mut owner = Client::open(counted, MemLog::default()).unwrap();
    let reads = [0, 1].map(|at| owner.read::<CoveragePage>(page(at)).unwrap());
    let next = |read: &Read<CoveragePage>| CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    advance(&store, page(0));
    store.schedule(Arm::DoubleWin);
    let commits = store.0.borrow().commit_count(&page(1));
    let results: Vec<Result<(), StoreError>> = owner
        .replace_all(reads.iter().map(|read| (read, next(read))))
        .into_iter()
        .map(|result| result.map(drop))
        .collect();
    assert_eq!(*calls.borrow(), [2]);
    assert_eq!(
        results,
        [
            Err(StoreError::Regression(Regression::Value(page(0)))),
            Err(StoreError::Unknown)
        ]
    );
    assert_eq!(store.0.borrow().commit_count(&page(1)), commits + 1);
    assert_eq!(owner.watermark().held(&page(1)), Some(reads[1].version()));
    assert_eq!(owner.alarm(), Alarm::Regression);
    assert_eq!(
        nonzero(owner.outcomes()),
        [(RecordClass::Page, Tallied::Unknown, 1)]
    );
}

struct Short(Shared);

impl Store for Short {
    fn read(&mut self, key: &Key) -> Result<Option<super::Item>, super::Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &super::Write) -> super::Outcome {
        self.0.write(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, super::Write)]) -> Vec<super::Outcome> {
        self.0.write_all(writes).split_off(1)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

#[test]
fn a_store_that_returns_fewer_outcomes_than_writes_leaves_every_write_of_the_call_unknown() {
    let store = seeded();
    let mut owner = Client::open(Short(store.clone()), MemLog::default()).unwrap();
    let reads = [0, 1].map(|at| owner.read::<CoveragePage>(page(at)).unwrap());
    let next = |read: &Read<CoveragePage>| CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    let results: Vec<Result<(), StoreError>> = owner
        .replace_all(reads.iter().map(|read| (read, next(read))))
        .into_iter()
        .map(|result| result.map(drop))
        .collect();
    assert_eq!(
        results,
        [Err(StoreError::Unknown), Err(StoreError::Unknown)]
    );
    for (at, read) in reads.iter().enumerate() {
        assert_eq!(
            owner.watermark().held(&page(at as u16)),
            Some(read.version())
        );
    }
    assert_eq!(owner.alarm(), Alarm::Clear);
}

#[test]
fn a_throttled_reply_is_throttled_to_a_batch_and_unknown_to_every_other_write() {
    let store = seeded();
    let mut owner = client(&store);
    let read = owner.read::<CoveragePage>(page(0)).unwrap();
    let next = || CoveragePage {
        fence: 9,
        ..read.value().clone()
    };
    store.schedule(Arm::Throttled { commit: false });
    let batch: Vec<Result<(), StoreError>> = owner
        .replace_all([(&read, next())])
        .into_iter()
        .map(|result| result.map(drop))
        .collect();
    assert_eq!(batch, [Err(StoreError::Throttled)]);
    assert!(StoreError::Throttled.may_commit());
    store.schedule(Arm::Throttled { commit: false });
    assert_eq!(
        owner.replace(&read, next()).map(drop),
        Err(StoreError::Unknown)
    );
    let record = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    store.schedule(Arm::Throttled { commit: false });
    assert_eq!(owner.bump(&record).map(drop), Err(StoreError::Unknown));
    assert_eq!(
        nonzero(owner.outcomes()),
        [
            (RecordClass::Shard, Tallied::Unknown, 1),
            (RecordClass::Page, Tallied::Unknown, 2),
        ]
    );
    assert_eq!(owner.alarm(), Alarm::Clear);
}

struct Replies {
    replies: std::collections::VecDeque<Vec<Result<Option<super::Item>, Fault>>>,
    calls: std::rc::Rc<std::cell::RefCell<Vec<Vec<String>>>>,
}

impl Exchange for Replies {
    fn get(&mut self, key: &str) -> Result<Option<super::Item>, Fault> {
        let mut read = self.get_all(&[key.to_owned()]);
        read.pop().unwrap_or(Err(Fault::Transport))
    }

    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<super::Item>, Fault>> {
        self.calls.borrow_mut().push(keys.to_vec());
        self.replies.pop_front().unwrap_or_default()
    }

    fn write(&mut self, _: &str, _: &super::Write) -> Result<super::Version, Fault> {
        Err(Fault::Unsent)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        super::sim::NAMESPACE
    }

    fn request_us(&self) -> Option<u64> {
        None
    }
}

#[test]
fn a_read_of_several_keys_sends_a_lost_key_once_more_and_a_refused_key_once() {
    let volumes = ["vol-0a", "vol-0b", "vol-0c"].map(|name| VolumeId::new(name).unwrap());
    let keys = volumes.map(Key::Volume);
    let named = keys.map(|key| text(&key)).to_vec();
    let throttled = "com.amazonaws.dynamodb.v20120810#ProvisionedThroughputExceededException";
    let first = vec![
        Err(Fault::Transport),
        Err(Fault::Error(throttled.to_owned())),
        Ok(None),
    ];
    let lost = vec![Err(Fault::Unsent), Ok(None), Ok(None)];
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let replies = Replies {
        replies: [first, vec![Ok(None)], lost].into(),
        calls: std::rc::Rc::clone(&calls),
    };
    let mut client = Client::open(Dynamo(replies), MemLog::default()).unwrap();
    let mut clock = || None;
    let mut resends = Resends::timed(16, (0, 10_000_000), &mut clock);
    let read = client.read_all_resent::<VolumeRecord>(&keys, VOLUME_MAX, &mut resends);
    let read: Vec<Result<(), StoreError>> = read.into_iter().map(|read| read.map(drop)).collect();
    assert_eq!(
        read,
        [
            Err(StoreError::Absent),
            Err(StoreError::Unavailable),
            Err(StoreError::Absent)
        ],
        "the lost key answers at its second send, and the throttled key keeps its one refusal"
    );
    assert_eq!(resends.left(), 15);
    assert_eq!(*calls.borrow(), [named.clone(), named[..1].to_vec()]);
    assert_eq!(
        nonzero(client.outcomes()),
        [(RecordClass::Volume, Tallied::Unavailable, 2)],
        "the lost first send and the refused read"
    );
    let read = client.read_all::<VolumeRecord>(&keys);
    let failed = read
        .iter()
        .filter(|read| read.as_ref().err() == Some(&StoreError::Unavailable));
    assert_eq!(
        failed.count(),
        1,
        "a read with no second sends fails at its lost send"
    );
    assert_eq!(calls.borrow().len(), 3);
}

const TICK_US: u64 = 10_000_000;

fn volume_keys() -> [Key; 2] {
    ["vol-0a", "vol-0b"].map(|name| Key::Volume(VolumeId::new(name).unwrap()))
}

type ScriptedCalls = std::rc::Rc<std::cell::RefCell<Vec<Vec<String>>>>;

fn scripted(
    replies: Vec<Vec<Result<Option<super::Item>, Fault>>>,
) -> (Client<Dynamo<Replies>, MemLog>, ScriptedCalls) {
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let replies = Replies {
        replies: replies.into(),
        calls: std::rc::Rc::clone(&calls),
    };
    let client = Client::open(Dynamo(replies), MemLog::default()).unwrap();
    (client, calls)
}

#[test]
fn a_call_of_second_sends_passes_over_a_key_lost_in_the_tick_before_and_sends_the_other() {
    let [free, held] = volume_keys();
    let lost = || Err(Fault::Transport);
    let (mut client, calls) = scripted(vec![
        vec![lost()],
        vec![lost()],
        vec![lost(), lost()],
        vec![Ok(None)],
        vec![lost()],
        vec![lost()],
        vec![Ok(None)],
    ]);
    let mut relost = Relost::default();
    let mut tick = |keys: &[Key], times: [u64; 3]| {
        relost.turn();
        let mut times = times.into_iter();
        let mut clock = move || times.next();
        let mut resends = Resends::timed(16, (0, TICK_US), &mut clock).over(&mut relost);
        let read = client.read_all_resent::<VolumeRecord>(keys, VOLUME_MAX, &mut resends);
        let read: Vec<Result<(), StoreError>> =
            read.into_iter().map(|read| read.map(drop)).collect();
        (read, resends.left())
    };
    let (unavailable, absent) = (Err(StoreError::Unavailable), Err(StoreError::Absent));
    assert_eq!(
        tick(&[held], [0, 1, 2]),
        (vec![unavailable], 15),
        "premise: the key is lost at both sends of the first tick"
    );
    assert_eq!(
        tick(&[free, held], [8_500_000, 9_500_000, 9_600_000]),
        (vec![absent, unavailable], 15),
        "both keys are lost at 9.5 s of a tick of 10 s, 1 s behind the call's start: the second send carries the \
         key that the tick before read"
    );
    assert_eq!(
        tick(&[held], [8_500_000, 9_500_000, 9_600_000]),
        (vec![unavailable], 16),
        "a key passed over stays held for the tick behind it"
    );
    assert_eq!(
        tick(&[held], [0, 1_000_000, 1_100_000]),
        (vec![absent], 15),
        "a second send that ends inside the tick is made"
    );
    let [free, held] = [free, held].map(|key| text(&key));
    let sent = [
        vec![held.clone()],
        vec![held.clone()],
        vec![free.clone(), held.clone()],
        vec![free],
        vec![held.clone()],
        vec![held.clone()],
        vec![held],
    ];
    assert_eq!(*calls.borrow(), sent);
}

#[test]
fn a_single_read_lost_in_the_tick_before_is_sent_once_where_its_second_send_would_pass_the_tick() {
    let [free, held] = volume_keys();
    let lost = || Err(Fault::Transport);
    let (mut client, calls) = scripted(vec![
        vec![lost()],
        vec![lost()],
        vec![lost()],
        vec![lost()],
        vec![Ok(None)],
    ]);
    let mut relost = Relost::default();
    let mut read = |key: Key, times: [u64; 3], relost: &mut Relost| {
        let mut times = times.into_iter();
        let mut clock = move || times.next();
        let mut resends = Resends::timed(16, (0, TICK_US), &mut clock).over(relost);
        let read = client.read_resent::<VolumeRecord>(key, &mut resends);
        (read.map(drop), resends.left())
    };
    let late = [8_500_000, 9_500_000, 9_600_000];
    assert_eq!(
        read(held, [0, 1, 2], &mut relost),
        (Err(StoreError::Unavailable), 15),
        "premise: the key is lost at both sends of the first tick"
    );
    relost.turn();
    assert_eq!(
        read(held, late, &mut relost),
        (Err(StoreError::Unavailable), 16),
        "the held key takes no second send"
    );
    assert_eq!(
        read(free, late, &mut relost),
        (Err(StoreError::Absent), 15),
        "a key that the tick before read answers at its second send"
    );
    let [free, held] = [free, held].map(|key| text(&key));
    let sent = [
        vec![held.clone()],
        vec![held.clone()],
        vec![held],
        vec![free.clone()],
        vec![free],
    ];
    assert_eq!(*calls.borrow(), sent);
}

/// The answers of one call of an exchange.
type Reply = Vec<Result<Option<super::Item>, Fault>>;

/// The keys of each call of an exchange, as a case shares them with the exchange.
type Sent = std::rc::Rc<std::cell::RefCell<Vec<Vec<String>>>>;

/// A client over an exchange that answers each call with the next of `replies` and logs each call's keys.
fn replying(replies: Vec<Reply>) -> (Client<Dynamo<Replies>, MemLog>, Sent) {
    let calls = Sent::default();
    let replies = Replies {
        replies: replies.into(),
        calls: std::rc::Rc::clone(&calls),
    };
    let client = Client::open(Dynamo(replies), MemLog::default()).unwrap();
    (client, calls)
}

/// REPORT-OPAQUE: a typed read of a host report's key is turned down ahead of any request, whatever record the
/// caller names: no call reaches the store, nothing is tallied and the client stands. A client that fetches the
/// item and hands it to the record's codec sends a request for each of these reads.
#[test]
fn a_typed_read_of_a_report_key_is_turned_down_ahead_of_any_request() {
    use crate::failover::records::{CodecError, Host};
    let (mut client, calls) = replying(Vec::new());
    let key = Key::Report(Host::new(7).unwrap());
    let refused = Err(StoreError::Codec(CodecError::Field));
    assert_eq!(client.read::<ShardRecord>(key).map(drop), refused);
    assert_eq!(client.read::<VolumeRecord>(key).map(drop), refused);
    assert_eq!(client.read::<CoveragePage>(key).map(drop), refused);
    assert_eq!(client.read_census(key, &None).map(drop), refused);
    assert_eq!(*calls.borrow(), Vec::<Vec<String>>::new());
    assert_eq!(nonzero(client.outcomes()), []);
    assert_eq!(client.alarm(), Alarm::Clear);
}

/// REPORT-OPAQUE among other keys: a typed read of several keys turns a report's key down at its place, with no
/// request for it, and reads the keys on both sides of it. A client that sends the whole list sends the
/// report's key in the first call.
#[test]
fn a_typed_read_of_keys_turns_a_report_key_down_and_reads_the_others() {
    use crate::failover::records::{CodecError, Host};
    let (mut client, calls) = replying(vec![vec![Ok(None)], vec![Ok(None)]]);
    let volumes = ["vol-0a", "vol-0b"].map(|name| VolumeId::new(name).unwrap());
    let report = Key::Report(Host::new(7).unwrap());
    let keys = [
        Key::Volume(volumes[0]),
        report,
        Key::Volume(volumes[1]),
        report,
    ];
    let read = client.read_all::<VolumeRecord>(&keys);
    let read: Vec<Result<(), StoreError>> = read.into_iter().map(|read| read.map(drop)).collect();
    let refused = Err(StoreError::Codec(CodecError::Field));
    let absent = Err(StoreError::Absent);
    assert_eq!(read, [absent, refused, absent, refused]);
    let sent = [vec![text(&keys[0])], vec![text(&keys[2])]];
    assert_eq!(*calls.borrow(), sent);
    assert_eq!(nonzero(client.outcomes()), []);
    assert_eq!(client.alarm(), Alarm::Clear);
}
