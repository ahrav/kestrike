//! Crash cases at the shard-record writes. A crash drops the client and keeps the store and the host's durable
//! watermark log; the next process opens a client on that log and derives `g` and `E` from the shard record alone.
//! The cases check three conditions, each in some of the cases: no two attempts adopt one `(g, n)` (`NoEpochReuse`),
//! at most one flip of a generation commits (`OneFlipPerGeneration`, read from the store's flip ledger), and no
//! client adopts a value from a write whose outcome was unknown. `create_shard_repeats_after_partial_create` and
//! `restart_enforces_the_recorded_watermark` assert none of the three: they check a repeated creation and the
//! regression alarm. `flip_ledger_counts_a_double_won_flip` shows the ledger counting a second flip of one
//! generation. A flip in these cases is the store client's write, `Client::flip`, which `Reconciler::flip` issues
//! behind its own checks.

use std::panic::AssertUnwindSafe;

use super::store::sim::{Arm, MemLog, Shared};
use super::store::{Client, Key, Outcome, Refusal, Regression, StoreError, Version, WatermarkLog};
use super::store_tests::{
    OWNER, SPARE, UNKNOWN, attempt, client, committed, record, reuses, seeded, shard, stored,
    withdrawn,
};
use crate::failover::flip::FlipRefusal;
use crate::failover::records::{CoveragePage, ShardRecord};

#[path = "marklog_replay_tests.rs"]
mod marklog_replay;

/// A new process of the host: a client that starts at the watermark in the host's durable `log`.
fn process(store: &Shared, log: &MemLog) -> Client<Shared, MemLog> {
    Client::open(store.clone(), log.clone()).unwrap()
}

/// The source generation of every committed flip, in commit order, so a second flip of one generation appears
/// twice.
fn flips(store: &Shared) -> Vec<u64> {
    store.0.borrow().flips.clone()
}

#[track_caller]
fn nothing_adopted(
    case: &str,
    writer: &Client<Shared, MemLog>,
    log: &MemLog,
    behind: Option<(Version, ShardRecord)>,
) {
    let mark = behind.map(|(version, item)| (version, (item.generation.get(), item.attempts)));
    let logged = log.held();
    assert_eq!(
        logged.shard_mark(shard()),
        mark,
        "{case}: nothing adopted: the shard mark of the writer's log and the mark behind its read"
    );
    assert_eq!(
        writer.watermark(),
        &logged,
        "{case}: nothing adopted: the writer's watermark and its log's"
    );
}

/// The reconciler's flip, which the case makes by the store write `Client::flip` alone, is acknowledged and the
/// reconciler crashes. Its next process finds the flip committed and no spare to flip to; the spare host's attempt
/// takes `E = 0` of the next generation, and the old owner's attempt refuses on the record.
#[test]
fn flip_acknowledged_then_crash() {
    let store = seeded();
    let log = MemLog::default();
    let mut reconciler = process(&store, &log);
    let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let flipped = reconciler.flip(&read).unwrap();
    drop(reconciler);

    let mut reconciler = process(&store, &log);
    assert_eq!(
        log.held().shard_mark(shard()).map(|mark| mark.1),
        Some((flipped.generation().get(), 0))
    );
    let again = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    assert_eq!(
        reconciler.flip(&again),
        Err(StoreError::Flip(FlipRefusal::NoSpare))
    );
    let spare = attempt(&mut client(&store), SPARE).unwrap();
    assert_eq!(
        (spare.generation(), spare.attempt()),
        (flipped.generation(), 0)
    );
    assert_eq!(
        attempt(&mut client(&store), OWNER).map(|_| ()),
        Err(StoreError::Refused(Refusal::Condition))
    );
    assert_eq!(flips(&store), vec![3]);
}

/// The reconciler's flip, which the case makes by the store write `Client::flip` alone, times out or fails, in the
/// arm that commits and the one that does not, and the reconciler crashes. Its next process re-reads: a committed
/// flip leaves no spare to flip to, an uncommitted one is flipped again and acknowledged. Either way exactly one
/// flip of the generation commits.
#[test]
fn flip_unacknowledged_then_crash() {
    for arm in UNKNOWN {
        let store = seeded();
        let log = MemLog::default();
        let mut reconciler = process(&store, &log);
        let read = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let behind = Some(stored(&store));
        store.schedule(arm);
        assert_eq!(reconciler.flip(&read), Err(StoreError::Unknown), "{arm:?}");
        nothing_adopted(&format!("{arm:?}"), &reconciler, &log, behind);
        drop(reconciler);

        let mut reconciler = process(&store, &log);
        let again = reconciler.read::<ShardRecord>(Key::Shard(shard())).unwrap();
        let committed = committed(arm);
        assert_eq!(again.value().spare.is_none(), committed, "{arm:?}");
        let expected = match committed {
            true => Err(StoreError::Flip(FlipRefusal::NoSpare)),
            false => Ok(4),
        };
        assert_eq!(
            reconciler.flip(&again).map(|flip| flip.generation().get()),
            expected,
            "{arm:?}"
        );
        assert_eq!(flips(&store), vec![3], "{arm:?}");
        let (_, now) = stored(&store);
        assert_eq!((now.generation.get(), now.owner.get()), (4, SPARE));
    }
}

/// Four shard-record writes of the store client, each under every arm of `UNKNOWN` and followed by a crash of the
/// writer: the shard's creation, an `E` bump, a currency proof and a flip. The crashed writer's watermark
/// keeps its read. The next process calls `create_shard` again after a creation, derives `g` and `E` from the shard
/// record and adopts only from its own acknowledged bump, so each attempt adopts a distinct `(g, n)` and at most one
/// flip commits.
#[test]
fn shard_write_unknown_then_crash() {
    type Write = fn(&mut Client<Shared, MemLog>) -> Result<(), StoreError>;
    let writes: [(&str, Write); 4] = [
        ("create", |client| client.create_shard(record()).map(|_| ())),
        ("bump", |client| attempt(client, OWNER).map(|_| ())),
        ("proof", |client| {
            let read = client.read::<ShardRecord>(Key::Shard(shard()))?;
            client.replace(&read, *read.value()).map(|_| ())
        }),
        ("flip", |client| {
            let read = client.read::<ShardRecord>(Key::Shard(shard()))?;
            client.flip(&read).map(|_| ())
        }),
    ];
    for (name, write) in writes {
        for arm in UNKNOWN {
            let (create, committed) = (name == "create", committed(arm));
            let store = match create {
                true => Shared::new(),
                false => seeded(),
            };
            let log = MemLog::default();
            let mut adopted = Vec::new();
            let mut writer = process(&store, &log);
            if !create && name != "bump" {
                let witness = attempt(&mut writer, OWNER).unwrap();
                adopted.push((witness.generation(), witness.attempt()));
            }
            let behind = (!create).then(|| stored(&store));
            match create {
                true => (0..record().pages.get()).for_each(|_| store.schedule(Arm::Pass)),
                false => store.schedule(Arm::Pass),
            }
            store.schedule(arm);
            assert_eq!(
                write(&mut writer),
                Err(StoreError::Unknown),
                "{name} {arm:?}"
            );
            nothing_adopted(&format!("{name} {arm:?}"), &writer, &log, behind);
            drop(writer);

            let mut next = process(&store, &log);
            if create {
                let expected = match committed {
                    true => Err(StoreError::Refused(Refusal::Condition)),
                    false => Ok(()),
                };
                let created = next.create_shard(record()).map(|_| ());
                assert_eq!(created, expected, "{name} {arm:?}");
            }
            let read = next.read::<ShardRecord>(Key::Shard(shard())).unwrap();
            if name == "proof" {
                let advanced = read.version().get() - behind.unwrap().0.get();
                assert_eq!(advanced, u64::from(committed), "{arm:?}");
            }
            if name == "flip" {
                let restarted = read.value().attempts == 0;
                assert_eq!(restarted, committed, "{arm:?}: a flip starts at E 0");
            }
            let host = read.value().owner.get();
            let witness = next.bump(&read).unwrap();
            assert_eq!(
                witness.attempt(),
                read.value().attempts,
                "{name} {arm:?}: n is the read record's E"
            );
            adopted.push((witness.generation(), witness.attempt()));
            let again = attempt(&mut process(&store, &log), host).unwrap();
            adopted.push((again.generation(), again.attempt()));
            assert!(!reuses(&adopted), "{name} {arm:?}: {adopted:?}");
            let flipped = usize::from(name == "flip" && committed);
            assert_eq!(flips(&store).len(), flipped, "{name} {arm:?}");
        }
    }
}

/// A creation whose second page create times out uncommitted, followed by a crash, completes when the next process
/// calls `create_shard` again: the first page's create refuses on its condition, and the second page and the shard
/// record commit.
#[test]
fn create_shard_repeats_after_partial_create() {
    let store = Shared::new();
    let log = MemLog::default();
    store.schedule(Arm::Pass);
    store.schedule(Arm::Timeout { commit: false });
    assert_eq!(
        process(&store, &log).create_shard(record()).map(|_| ()),
        Err(StoreError::Unknown)
    );
    let created = process(&store, &log).create_shard(record()).unwrap();
    assert_eq!(created.value(), &record());
    assert_eq!(stored(&store), (created.version(), record()));
    for page in 0..record().pages.get() {
        assert!(
            store
                .0
                .borrow()
                .current(&Key::Page(shard(), page))
                .is_some()
        );
    }
}

/// The owner's bump is parked at the store with its outcome unknown, and the owner crashes. Its next process
/// re-reads, finds `E` unchanged and bumps it by its own acknowledged write; the parked bump, released after that
/// commit, fails its condition. `E` ends one past the successor's attempt, and the two processes adopt one
/// `(g, n)` between them.
#[test]
fn parked_bump_across_restart_fails_its_condition() {
    let store = seeded();
    let log = MemLog::default();
    let mut owner = process(&store, &log);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    store.schedule(Arm::Hold);
    assert_eq!(owner.bump(&read), Err(StoreError::Unknown));
    drop(owner);

    let successor = attempt(&mut process(&store, &log), OWNER).unwrap();
    assert_eq!(successor.attempt(), 0);
    assert_eq!(store.release(), [Outcome::NotCommitted(Refusal::Condition)]);
    assert_eq!(stored(&store).1.attempts, successor.attempt() + 1);
    assert_eq!(flips(&store), Vec::<u64>::new());
}

/// The store acknowledges a bump under the lost-write arm and keeps the older record, and the owner crashes. The
/// owner's next process opens at the watermark its log recorded, so its read of the older record returns the
/// regression alarm and withdraws the client.
#[test]
fn restart_enforces_the_recorded_watermark() {
    let key = Key::Shard(shard());
    let store = seeded();
    let log = MemLog::default();
    let mut owner = process(&store, &log);
    let read = owner.read::<ShardRecord>(key).unwrap();
    store.schedule(Arm::LostWrite);
    owner.bump(&read).unwrap();
    drop(owner);

    let mut restarted = process(&store, &log);
    assert_eq!(
        restarted.read::<ShardRecord>(key).map(|_| ()),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    assert_eq!(
        restarted.read::<ShardRecord>(key).map(|_| ()),
        Err(StoreError::Withdrawn)
    );
}

/// A second flip of one generation that the store applies over its failed condition appears twice in the flip
/// ledger, and its writer's exact-version commit at the wrong version raises the regression alarm.
#[test]
fn flip_ledger_counts_a_double_won_flip() {
    let store = seeded();
    let (mut a, mut b) = (client(&store), client(&store));
    let key = Key::Shard(shard());
    let (read_a, read_b) = (
        a.read::<ShardRecord>(key).unwrap(),
        b.read::<ShardRecord>(key).unwrap(),
    );
    a.flip(&read_a).unwrap();
    store.schedule(Arm::DoubleWin);
    assert_eq!(
        b.flip(&read_b).map(|_| ()),
        Err(StoreError::Regression(Regression::Value(key)))
    );
    withdrawn(&mut b);
    assert_eq!(flips(&store), vec![3, 3]);
}

/// The control of the third condition. `nothing_adopted` is the comparison that `flip_unacknowledged_then_crash` and
/// `shard_write_unknown_then_crash` make behind a write of unknown outcome and ahead of the writer's drop: the shard
/// mark of the writer's log is the mark of the record the store held at the writer's read, or absent where the store
/// held none, and the writer's own watermark is its log's. Here a flip times out in the arm that commits, and the
/// comparison holds. It fails on the log's shard mark where the mark it is given differs from the log's in its
/// version, its generation or its attempts alone, and where it is given none. Three plants at the log then fail it,
/// each by one comparison's text, and each is made through the log's own `record`. The writer reads a page and then
/// the flipped record, and each read raises its watermark and its log's. Behind the page's read the log is set back
/// to the watermark it held ahead of that read, and behind the record's read to the one the page's read left: the
/// writer's watermark stands above its log's, first in the page's mark alone and then in the shard's mark alone, as a
/// writer that adopted in memory alone would hold it, and the comparison fails on the writer's watermark both times.
/// The log is then made to hold the writer's watermark, and with it the mark of the flip, as a writer that adopted
/// from the flip and recorded would leave it, and the comparison fails on the log's shard mark.
#[test]
fn an_adoption_in_memory_or_in_the_log_fails_nothing_adopted() {
    let key = Key::Shard(shard());
    let store = seeded();
    let log = MemLog::default();
    let mut writer = process(&store, &log);
    let read = writer.read::<ShardRecord>(key).unwrap();
    let (version, item) = stored(&store);
    let behind = Some((version, item));
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(writer.flip(&read), Err(StoreError::Unknown));
    nothing_adopted("unplanted", &writer, &log, behind);

    let (flipped_version, flipped) = stored(&store);
    let regenerated = ShardRecord {
        generation: flipped.generation,
        ..item
    };
    let attempted = ShardRecord {
        attempts: item.attempts + 1,
        ..item
    };
    let apart = [
        ("version", Some((flipped_version, item))),
        ("generation", Some((version, regenerated))),
        ("attempts", Some((version, attempted))),
        ("absent", None),
    ];
    for (case, given) in apart {
        let unequal = AssertUnwindSafe(|| nothing_adopted(case, &writer, &log, given));
        let message = marklog_replay::failure(unequal);
        let expected = format!("{case}: nothing adopted: the shard mark of the writer's log");
        assert!(message.contains(&expected), "{message}");
    }

    let saved = log.held();
    writer.read::<CoveragePage>(Key::Page(shard(), 0)).unwrap();
    let page_marked = log.held();
    log.clone().record(&saved).unwrap();
    assert_eq!(log.held(), saved);
    assert_eq!(
        writer.watermark().shard_mark(shard()),
        saved.shard_mark(shard())
    );
    let paged = AssertUnwindSafe(|| nothing_adopted("paged", &writer, &log, behind));
    let message = marklog_replay::failure(paged);
    let expected = "paged: nothing adopted: the writer's watermark and its log's";
    assert!(message.contains(expected), "{message}");

    writer.read::<ShardRecord>(key).unwrap();
    assert!(!writer.withdrawn());
    log.clone().record(&page_marked).unwrap();
    assert_eq!(log.held(), page_marked);
    let ahead = AssertUnwindSafe(|| nothing_adopted("ahead", &writer, &log, behind));
    let message = marklog_replay::failure(ahead);
    let expected = "ahead: nothing adopted: the writer's watermark and its log's";
    assert!(message.contains(expected), "{message}");

    log.clone().record(writer.watermark()).unwrap();
    let planted = AssertUnwindSafe(|| nothing_adopted("planted", &writer, &log, behind));
    let message = marklog_replay::failure(planted);
    let expected = "planted: nothing adopted: the shard mark of the writer's log";
    assert!(message.contains(expected), "{message}");
}
