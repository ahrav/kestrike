use super::tests::{Planted, commits, incarnation, incarnation_clocked, owner};
use super::{Decided, Fallback, Held, Plant, Verdict, fall_back, verdict};
use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::failover::report::alarm_tests::{fired_on_entries, signal_on_entry};
use crate::failover::report::{FellBack, Observed, RecoveryKind, RecoveryStatus, RefusedLoad};
use crate::failover::restart::tests::shard_now;
use crate::host::HostGate;
use crate::host::recover::held_load_status;
use crate::host::recover_tests::own_holds;
use crate::host::serve::tests::{warm_volume, warm_volume_with};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::store_tests::client;
use crate::storage::{LoadCause, LoadRefusal, MetadataOutcome, Readiness};

fn no_attempt() -> RecoveryStatus {
    RecoveryStatus::NO_ATTEMPT
}

#[test]
fn fall_back_acts_on_the_stored_verdict_and_makes_no_second_decision() {
    assert_eq!(planted_verdicts(), Ok(()));
}

#[test]
fn negative_control_a_fall_back_that_decides_again_overrules_the_stored_verdict() {
    let _planted = Planted::new(Plant::DecidesAgain);
    let refused = planted_verdicts().expect_err("the plant overrules a stored verdict");
    assert!(
        refused.starts_with("a stored hold over a dropping account"),
        "{refused}"
    );
}

/// A stored hold over an account that drops ends held, and a stored drop over an account that holds for its cause
/// reaches the clear's writer, which refuses a load of the cause `Clock`. A second decision would end that one held.
fn planted_verdicts() -> Result<(), String> {
    use crate::failover::retire::Stale;
    use crate::storage::store::StoreError;
    let gate = HostGate::qualified();
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let before = shard_now(&store);
    let held = incarnation((&store, &registry, &media), |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let decided = unbrought.decided().expect("the bring-up's verdict");
        assert_eq!(decided.verdict, Verdict::Drop, "the load's own account");
        unbrought.decide(Decided {
            verdict: Verdict::Hold(Held::Root),
            ..decided
        });
        let at = commits(&store);
        let fallen = fall_back(&gate, unbrought, &mut client(&store), given);
        (fallen, commits(&store) - at)
    });
    let kept = shard_now(&store).checkpoint == before.checkpoint;
    if held != (Fallback::Held(Held::Root), 0) || !kept {
        return Err(format!("a stored hold over a dropping account: {held:?}"));
    }
    let (store, media) = warm_volume();
    let world = (&store, &registry, &media);
    let untrusted = ScriptedClock::untrusted();
    let dropped = incarnation_clocked(world, None, untrusted, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live under an untrusted clock");
        };
        let reason = owner(unbrought).open_reason().to_string();
        assert_eq!(
            reason,
            "LoadRefusal::Unrestorable cause=Clock reason=Other sub_reason=NoSnapshot"
        );
        let decided = unbrought.decided().expect("the bring-up's verdict");
        assert_eq!(
            decided.verdict,
            Verdict::Hold(Held::Cause),
            "the load's own account"
        );
        unbrought.decide(Decided {
            verdict: Verdict::Drop,
            ..decided
        });
        fall_back(&gate, unbrought, &mut client(&store), given)
    });
    let refused = Fallback::Refused(StoreError::Stale(Stale::Target));
    match dropped == refused && shard_now(&store).checkpoint.is_some() {
        true => Ok(()),
        false => Err(format!("a stored drop over a holding account: {dropped:?}")),
    }
}

#[test]
fn a_final_status_or_an_unpublished_one_changes_no_verdict() {
    assert_eq!(reports_beside_the_verdict(), Ok(()));
}

#[test]
fn negative_control_a_verdict_that_reads_the_unpublished_status_changes_with_it() {
    let _planted = Planted::new(Plant::CauseOfStatus);
    let refused = reports_beside_the_verdict().expect_err("the plant reads the status");
    assert!(
        refused.contains("beside a final status, against"),
        "{refused}"
    );
}

fn reports_beside_the_verdict() -> Result<(), String> {
    use crate::failover::restart::tests::host;
    use crate::failover::takeover::tests::holder_of;
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    incarnation((&store, &registry, &media), |brought, _, _, _| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let stored = unbrought.decided().expect("the bring-up's verdict");
        assert_eq!(stored.verdict, Verdict::Drop);
        let load = unbrought.refused_load().expect("the refused load");
        assert_eq!(load.cause, Some(LoadCause::Saved));
        let clocked = RefusedLoad {
            cause: Some(LoadCause::Clock),
            class: Some(crate::failover::report::ClockClass::WriterOrder),
            ..load
        };
        let place = (
            &holder_of(host()),
            crate::storage::store_tests::shard(),
            crate::host::link::tests::run(2),
        );
        let status = held_load_status(place, (&unbrought.exit, Some(clocked)), no_attempt(), 0)
            .expect("a held final status");
        let carried = status.entry.expect("the held status's entry");
        assert_eq!(carried.encode().map(|_| ()), Ok(()), "the entry encodes");
        let link = crate::host::link::Link::default();
        assert!(link.status.publish(status), "the cell takes the status");
        unbrought.unpublished = Some(Box::new(status));
        match verdict(unbrought) {
            Some(again) if again == stored => Ok(()),
            again => Err(format!(
                "{again:?} beside a final status, against {stored:?}"
            )),
        }
    })
}

const DROPPED: FellBack = FellBack {
    refusal: LoadRefusal::StaleWrite,
    cause: LoadCause::Saved,
};

#[test]
fn the_cold_tenure_behind_a_drop_reports_the_dropped_load_s_refusal_and_cause() {
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    clears_the_damaged_load(world);
    the_next_start_reads_the_dropped_load(world);
}

/// The account of a dropped load outlives a start whose bring-up fails, and each later cold start reports it, also
/// behind one that reported it already: only the next named checkpoint ends it.
#[test]
fn the_dropped_load_s_record_outlives_a_completed_sequence_whose_bring_up_fails() {
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    clears_the_damaged_load(world);
    let root_a = Some(0);
    let short = super::tests::incarnation_failing(world, root_a, |brought, _, _, _| {
        let Err(unbrought) = brought else {
            panic!("the bring-up over an unreadable root slot reached Live");
        };
        (unbrought.refused_load(), unbrought.unpublished.take())
    });
    assert_eq!(
        short,
        (None, None),
        "the failed bring-up hands over nothing"
    );
    for _ in 0..2 {
        the_next_start_reads_the_dropped_load(world);
    }
}

type World<'w> = (
    &'w crate::storage::store::sim::Shared,
    &'w crate::storage::gate_fixture::Control,
    &'w crate::storage::device::sim::Media,
);

/// The log's write fails at the clear alone, behind the store's acknowledged commit: the stored record is cleared,
/// the fallback returns the log's error with the client withdrawn, and the cold successor's entry names the
/// dropped load's refusal and cause and fires `load-refused`.
#[test]
fn a_clear_whose_log_write_fails_behind_the_commit_records_the_refusal_and_cause() {
    use crate::storage::store::sim::MemLog;
    use crate::storage::store::{Alarm, Client, StoreError};
    let gate = HostGate::qualified();
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    assert!(shard_now(&store).checkpoint.is_some(), "a named record");
    let log = MemLog::default();
    let mut clearing = Client::open(store.clone(), log.clone()).expect("the client opens");
    let (fallen, written) = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let at = commits(&store);
        log.fail.set(true);
        let fallen = fall_back(&gate, unbrought, &mut clearing, given);
        (fallen, commits(&store) - at)
    });
    assert_eq!(fallen, Fallback::Refused(StoreError::Log));
    assert_eq!(written, 1, "the store committed the clear");
    assert_eq!(shard_now(&store).checkpoint, None, "the record is cleared");
    assert_eq!(clearing.alarm(), Alarm::Log, "the client is withdrawn");
    the_next_start_reads_the_dropped_load(world);
}

fn clears_the_damaged_load(world: World<'_>) {
    let gate = HostGate::qualified();
    let fallen = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        fall_back(&gate, unbrought, &mut client(world.0), given)
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
}

/// The next start over `world` opens cold under a status of no attempt, and its entry reads the dropped load.
fn the_next_start_reads_the_dropped_load(world: World<'_>) {
    let (entry, installed) = live_entry(world, no_attempt());
    assert_eq!(installed, 0, "premise: the next start opens cold");
    assert!(!entry.held_load(), "the cold tenure is no held load");
    reads_the_dropped_load(entry);
    assert_eq!(
        signal_on_entry("load-refused", entry),
        serde_json::json!("stale-write")
    );
}

/// The entry of the incarnation that reaches `Live` over `world` under the recovery status `status`, with the
/// count of entries its warm load installed.
pub(crate) fn live_entry(
    world: World<'_>,
    status: RecoveryStatus,
) -> (crate::failover::report::VolumeEntry, u64) {
    let store = world.0;
    incarnation(world, |brought, _, _, _| {
        let Ok(owner) = brought else {
            panic!("the incarnation ended short of Live");
        };
        let opened = (owner.readiness(), owner.volume_metadata_outcome());
        assert_eq!(opened, (Readiness::Live, MetadataOutcome::Open));
        let installed = owner.recovery_report().warm.installed;
        (observed_entry(store, owner, 2_000, status), installed)
    })
}

/// The entry of the live `owner` at `now_us` under the recovery status `status`, behind a view of the records that
/// `store` holds.
fn observed_entry<'a>(
    store: &crate::storage::store::sim::Shared,
    owner: &mut crate::net::Owner<
        '_,
        'a,
        '_,
        crate::storage::test_platform::TestPlatform,
        crate::storage::gate_fixture::Reserving,
        crate::net::owner_tests::Mux<'a>,
    >,
    now_us: u64,
    status: RecoveryStatus,
) -> crate::failover::report::VolumeEntry {
    let mut reads = client(store);
    let key = crate::storage::store::Key::Shard(shard_now(store).shard);
    let shard = reads.read::<ShardRecord>(key).expect("the shard record");
    let active = shard.value().active;
    let volume = reads.read::<VolumeRecord>(crate::storage::store::Key::Volume(active));
    owner.observe_shard_view(active, Some(&shard), volume.ok().as_ref(), None, now_us);
    let observed = Observed {
        recovery: Some(status),
        ..Observed::UNAVAILABLE
    };
    (owner.report_entry(now_us, &observed)).expect("the live owner's entry")
}

/// An entry names a dropped load only where its start opened cold over a record with an account. A warm open names
/// none, one that installs no entry included, and so do a cold open behind no drop and a warm open behind the
/// checkpoint that ended an account. `load-refused` stays quiet on each.
#[test]
fn the_cold_fallback_record_reaches_only_the_entries_of_a_cold_open_behind_its_drop() {
    use crate::failover::records::Ancestry;
    use crate::failover::report::Metadata;
    use crate::failover::takeover::tests::rewrite;
    let registry = own_holds();
    let reads_no_load = |world: World<'_>, row: &str| {
        let (entry, installed) = live_entry(world, no_attempt());
        assert_eq!(
            (entry.metadata, entry.load_refusal, entry.load_cause),
            (Some(Metadata::Open), None, None),
            "{row}"
        );
        assert_eq!(fired_on_entries("load-refused", &[entry]), 0, "{row}");
        (entry.checkpoint, installed)
    };
    let capturing = crate::storage::session_at(3, 0);
    let (empty, _) = crate::storage::warm_sim::tenure_replacing(capturing, 0, |_| Vec::new(), None);
    let store = crate::storage::warm_sim::shard_store_with(empty.named, false, 4, (0, &[]));
    let world = (&store, &registry, &empty.media);
    assert_eq!(
        reads_no_load(world, "a warm open that installs no entry"),
        (Some(empty.named), 0)
    );

    let (store, media) = warm_volume();
    let world = (&store, &registry, &media);
    let seeded = shard_now(&store);
    let (_, installed) = reads_no_load(world, "a warm open");
    assert!(installed > 0, "premise: the start loads the checkpoint");
    let unnamed = |ancestry| {
        rewrite(&store, |record| ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry,
            ..record
        });
    };
    unnamed(Ancestry::default());
    assert_eq!(
        reads_no_load(world, "a cold open behind no drop"),
        (None, 0)
    );
    unnamed(Ancestry::accounting(DROPPED).expect("a dropping cause"));
    the_next_start_reads_the_dropped_load(world);
    rewrite(&store, |record| ShardRecord {
        checkpoint: seeded.checkpoint,
        cut: seeded.cut,
        ancestry: seeded.ancestry,
        ..record
    });
    let (_, installed) = reads_no_load(world, "a warm open behind the next named checkpoint");
    assert!(installed > 0, "premise: the start loads the checkpoint");
}

/// A cold open over a record that holds the account of a dropped load reports the account from its first entry, and
/// goes on behind its tenure's first checkpoint, which ends the account in the store. The store is planted: each
/// account here is a raw write with no clear behind it, so two stand in turn with no checkpoint between them.
#[test]
fn a_cold_open_over_a_record_with_an_account_reports_it_for_the_whole_attach() {
    use crate::failover::records::{Ancestry, NamedCheckpoint};
    use crate::failover::report::{Metadata, VolumeEntry};
    use crate::failover::takeover::tests::rewrite;
    let reads_the_account = |entry: VolumeEntry, (refusal, cause), row: &str| {
        let encoded = entry.encode().expect("the entry encodes");
        let entry = VolumeEntry::decode(&encoded).expect("the entry decodes");
        let read = (entry.metadata, entry.load_refusal, entry.load_cause);
        assert_eq!(
            read,
            (Some(Metadata::Open), Some(refusal), Some(cause)),
            "{row}"
        );
        assert_eq!(fired_on_entries("load-refused", &[entry]), 1, "{row}");
    };
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    let stores = |refusal, cause| {
        let account = FellBack { refusal, cause };
        rewrite(&store, |record| ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::accounting(account).expect("a dropping cause"),
            ..record
        });
    };
    let limit = (LoadRefusal::OtherEncoding, LoadCause::Limit);
    let saved = (LoadRefusal::StaleWrite, LoadCause::Saved);
    for (row, account) in [("another stored pair", limit), ("the damaged load", saved)] {
        stores(account.0, account.1);
        let (entry, installed) = live_entry(world, no_attempt());
        assert_eq!(installed, 0, "premise: {row}: the incarnation opens cold");
        reads_the_account(entry, account, row);
    }
    let (first, later) = incarnation(world, |brought, _, _, _| {
        let Ok(owner) = brought else {
            panic!("the cold incarnation ended short of Live");
        };
        let first = observed_entry(&store, owner, 2_000, no_attempt());
        let session = owner.tenure().get();
        rewrite(&store, |record| ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                slot: 0,
                session,
                capture: 1,
                units: 1,
            }),
            ancestry: Ancestry::default(),
            ..record
        });
        (first, observed_entry(&store, owner, 3_000, no_attempt()))
    });
    assert_eq!(first.checkpoint, None);
    reads_the_account(first, saved, "ahead of the first checkpoint");
    assert!(later.checkpoint.is_some(), "premise: the shard names one");
    reads_the_account(later, saved, "behind the first checkpoint");
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attempt {
    OddEpoch,
    DeniedWrite,
    Withdrawn,
    Unanswered { commit: bool },
    LogFails,
    LogUnwinds,
    ClientWithdrawn,
    NoRead,
    Regression,
    Commits,
}

struct Ended {
    fallen: Fallback,
    cell: Option<crate::host::link::Status>,
    target: crate::failover::retire::Target,
    recorded: Option<FellBack>,
    named: bool,
}

fn attempt_behind_a_verdict_of_drop(attempt: Attempt) -> Ended {
    use crate::failover::serving::{Cause, Event};
    use crate::failover::takeover::tests::rewrite;
    use crate::host::recover::hand_over;
    use crate::host::serve::Custody;
    use crate::storage::store::Client;
    use crate::storage::store::sim::{Arm, MemLog};
    let gate = HostGate::qualified();
    let registry = own_holds();
    let (store, media) = match attempt {
        Attempt::OddEpoch => {
            let (store, media) = warm_volume();
            rewrite(&store, |record| {
                let named = record.checkpoint.expect("the record names a checkpoint");
                let odd = crate::failover::records::NamedCheckpoint {
                    session: named.session + 1,
                    ..named
                };
                ShardRecord {
                    checkpoint: Some(odd),
                    ..record
                }
            });
            (store, media)
        }
        _ => {
            let (store, media, _) = warm_volume_with(true);
            (store, media)
        }
    };
    let link = crate::host::link::Link::default();
    let log = MemLog::default();
    let key = crate::storage::store::Key::Shard(shard_now(&store).shard);
    let mut clearing = Client::open(store.clone(), log.clone()).expect("the client opens");
    let world = (&store, &registry, &media);
    let ended = super::tests::incarnation_linked(
        world,
        &link,
        &mut clearing,
        |brought, clearing, given| {
            let Err(unbrought) = brought else {
                panic!("{attempt:?}: the load reached Live");
            };
            assert_eq!(unbrought.verdict(), Some(Verdict::Drop), "{attempt:?}");
            let ahead = (link.status.take(), unbrought.unpublished.take());
            assert_eq!(ahead, (None, None), "{attempt:?}: nothing goes out ahead");
            let crate::host::Exit::Held { recovery } = unbrought.exit else {
                panic!("{attempt:?}: {:?}", unbrought.exit);
            };
            match attempt {
                Attempt::DeniedWrite => rewrite(&store, |record| ShardRecord {
                    standby: None,
                    ..record
                }),
                Attempt::Withdrawn => {
                    let Custody::Owner(owner) = &mut unbrought.custody else {
                        panic!("the bring-up returns its owner");
                    };
                    let _ = owner.authority_event(Event::Withdraw(Cause::RecordedHolder), 500_000);
                }
                Attempt::Unanswered { commit } => store.schedule(Arm::Timeout { commit }),
                Attempt::LogFails => log.fail.set(true),
                Attempt::LogUnwinds => log.unwind.set(true),
                Attempt::ClientWithdrawn => {
                    rewrite(&store, |record| ShardRecord {
                        standby: None,
                        ..record
                    });
                    log.fail.set(true);
                    let read = clearing.read::<ShardRecord>(key);
                    assert_eq!(read.err(), Some(crate::storage::store::StoreError::Log));
                    log.fail.set(false);
                    assert!(clearing.withdrawn(), "the store client is withdrawn");
                }
                Attempt::NoRead => {
                    let Custody::Owner(owner) = &mut unbrought.custody else {
                        panic!("the bring-up returns its owner");
                    };
                    let taken = crate::host::serve::take_named(owner);
                    assert!(taken.is_some(), "the owner held its read");
                }
                Attempt::Regression => {
                    rewrite(&store, |record| record);
                    store.schedule(Arm::DoubleWin);
                }
                Attempt::OddEpoch | Attempt::Commits => {}
            }
            let sent = store.0.borrow().requests(&key);
            let mut first = || fall_back(&gate, unbrought, clearing, given);
            let fallen = match attempt {
                Attempt::LogUnwinds => {
                    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(first));
                    assert!(
                        unwound.is_err(),
                        "the log's write unwinds behind the commit"
                    );
                    log.unwind.set(false);
                    assert_eq!(shard_now(&store).checkpoint, None, "the clear committed");
                    let at = store.0.borrow().requests(&key);
                    let again = fall_back(&gate, unbrought, clearing, given);
                    assert_eq!(store.0.borrow().requests(&key), at, "no second request");
                    again
                }
                _ => first(),
            };
            let (at, held) = (
                store.0.borrow().requests(&key),
                unbrought.unpublished.clone(),
            );
            if matches!(attempt, Attempt::ClientWithdrawn | Attempt::NoRead) {
                let unsent = store.0.borrow().requests(&key);
                assert_eq!(unsent, sent, "{attempt:?}: no request");
            }
            let again = fall_back(&gate, unbrought, clearing, given);
            assert_eq!(again, Fallback::Kept, "{attempt:?}: a second call");
            let after = (
                store.0.borrow().requests(&key),
                unbrought.unpublished.clone(),
            );
            assert_eq!(
                after,
                (at, held),
                "{attempt:?}: no request and no second status"
            );
            // The supervisor hands over a status the incarnation returns as not handed over.
            if let Some(status) = unbrought.unpublished.take() {
                hand_over(&link.status, *status, 1).expect("the cell takes the status");
            }
            Ended {
                fallen,
                cell: link.status.take(),
                target: recovery,
                recorded: shard_now(&store).ancestry.account(),
                named: shard_now(&store).checkpoint.is_some(),
            }
        },
    );
    if !ended.named {
        the_next_start_reads_the_dropped_load(world);
    }
    ended
}

/// Behind a verdict of drop the bring-up hands over no final status. Where the one fallback attempt then ends with
/// the clear not committed (the drop writer's refusal before any request, a write the store denies, a hold behind
/// the verdict), the held load's final status comes back as not handed over, and the status cell then holds the
/// load's refusal and cause at the held target. A clear that commits leaves the cell empty, and so do an unanswered
/// write and a log write that fails behind the commit, whose ends show no definite non-commit. Each end whose clear
/// committed leaves the load's account in the record, whatever the client answered, and the next start reports it; each
/// other end leaves a record with its checkpoint and no account.
#[test]
fn a_clear_that_did_not_commit_behind_a_verdict_of_drop_puts_the_held_status_in_the_cell() {
    use crate::failover::report::{Ended, Metadata, Phase};
    use crate::failover::retire::Stale;
    use crate::storage::store::{Refusal, StoreError};
    let held = [
        (
            Attempt::OddEpoch,
            Fallback::Refused(StoreError::Stale(Stale::Target)),
        ),
        (
            Attempt::DeniedWrite,
            Fallback::Refused(StoreError::Refused(Refusal::Condition)),
        ),
        (Attempt::Withdrawn, Fallback::Held(Held::Authority)),
        (
            Attempt::ClientWithdrawn,
            Fallback::Refused(StoreError::Withdrawn),
        ),
        (Attempt::NoRead, Fallback::Kept),
    ];
    for (attempt, expected) in held {
        let ended = attempt_behind_a_verdict_of_drop(attempt);
        let (fallen, status, target) = (ended.fallen, ended.cell, ended.target);
        assert_eq!(fallen, expected, "{attempt:?}");
        assert!(ended.named, "{attempt:?}: the record keeps its checkpoint");
        assert_eq!(ended.recorded, None, "{attempt:?}: no account");
        let status = status.unwrap_or_else(|| panic!("{attempt:?}: the cell holds no status"));
        assert_eq!(
            (status.phase, status.tenure, status.target, status.ended),
            (Phase::Held, None, Some(target), Some(Ended::Held)),
            "{attempt:?}"
        );
        let entry = status.entry.expect("the final status's entry");
        assert!(entry.held_load(), "{attempt:?}");
        assert_eq!(
            (entry.metadata, entry.load_refusal, entry.load_cause),
            (
                Some(Metadata::Unloadable),
                Some(DROPPED.refusal),
                Some(DROPPED.cause)
            ),
            "{attempt:?}"
        );
        assert_eq!(fired_on_entries("load-refused", &[entry]), 1, "{attempt:?}");
    }
    let apart = [
        Attempt::Commits,
        Attempt::Unanswered { commit: false },
        Attempt::Unanswered { commit: true },
        Attempt::LogFails,
        Attempt::Regression,
    ];
    for attempt in apart {
        let ended = attempt_behind_a_verdict_of_drop(attempt);
        let (fallen, status) = (ended.fallen, ended.cell);
        let key = crate::storage::store::Key::Shard(crate::storage::store_tests::shard());
        let regression = crate::storage::store::Regression::Value(key);
        let expected = match attempt {
            Attempt::Commits => matches!(fallen, Fallback::Dropped(_)),
            Attempt::LogFails => fallen == Fallback::Refused(StoreError::Log),
            Attempt::Regression => fallen == Fallback::Refused(StoreError::Regression(regression)),
            _ => fallen == Fallback::Refused(StoreError::Unknown),
        };
        assert!(expected, "{attempt:?}: {fallen:?}");
        assert_eq!(status, None, "{attempt:?}: the cell stays empty");
        let cleared = attempt != Attempt::Unanswered { commit: false };
        assert_eq!(ended.named, !cleared, "{attempt:?}: the stored record");
        let recorded = cleared.then_some(DROPPED);
        assert_eq!(ended.recorded, recorded, "{attempt:?}: the stored account");
    }
}

#[test]
fn a_second_call_behind_a_log_write_that_unwound_releases_no_status_for_the_cleared_checkpoint() {
    let ended = attempt_behind_a_verdict_of_drop(Attempt::LogUnwinds);
    assert_eq!(ended.fallen, Fallback::Kept, "the second call");
    assert_eq!(
        ended.cell, None,
        "neither the result nor the cell holds a status"
    );
    assert!(!ended.named, "the clear committed");
    assert_eq!(ended.recorded, Some(DROPPED), "with the load's account");
}

/// A lost reply: the store commits the clear and its reply is lost, and the next incarnation of the same owner opens
/// cold. Its decoded entry reads the metadata `open` beside the refusal and the cause of the planted damage, and
/// `load-refused` fires once. `handed` gives the recovery status the next incarnation starts from, from the status
/// the clearing incarnation leaves. That status is made here, as one completed restart: the clear marks none.
fn the_next_cold_entry_behind_a_lost_reply_reads_the_dropped_load(
    handed: fn(RecoveryStatus) -> RecoveryStatus,
) {
    use crate::storage::store::StoreError;
    use crate::storage::store::sim::Arm;
    let gate = HostGate::qualified();
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    assert!(shard_now(&store).checkpoint.is_some(), "a named record");
    let mut status = no_attempt();
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    let fallen = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        store.schedule(Arm::Timeout { commit: true });
        fall_back(&gate, unbrought, &mut client(&store), given)
    });
    assert_eq!(fallen, Fallback::Refused(StoreError::Unknown), "premise");
    assert_eq!(
        shard_now(&store).checkpoint,
        None,
        "premise: the clear committed"
    );
    let mut next = handed(status);
    next.start(RecoveryKind::Restart, 1_000);
    next.complete();
    let (entry, installed) = live_entry(world, next);
    assert_eq!(installed, 0, "premise: the next incarnation opens cold");
    reads_the_dropped_load(entry);
}

/// Holds `entry`, decoded from its own encoding, to the dropped load's refusal and cause beside an open volume, and
/// to one firing of `load-refused`.
fn reads_the_dropped_load(entry: crate::failover::report::VolumeEntry) {
    use crate::failover::report::{Metadata, VolumeEntry};
    let encoded = entry.encode().expect("the entry encodes");
    let entry = VolumeEntry::decode(&encoded).expect("the entry decodes");
    assert_eq!(
        (entry.metadata, entry.load_refusal, entry.load_cause),
        (
            Some(Metadata::Open),
            Some(DROPPED.refusal),
            Some(DROPPED.cause)
        ),
        "the decoded entry of the cold open"
    );
    assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
}

#[test]
fn a_cold_open_behind_a_clear_whose_reply_was_lost_reports_the_dropped_load_under_the_status_the_clear_left()
 {
    the_next_cold_entry_behind_a_lost_reply_reads_the_dropped_load(|left| left);
}

#[test]
fn a_cold_open_behind_a_clear_whose_reply_was_lost_reports_the_dropped_load_under_a_status_of_no_attempt()
 {
    the_next_cold_entry_behind_a_lost_reply_reads_the_dropped_load(|_| no_attempt());
}
