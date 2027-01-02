use super::tests::{Planted, commits, incarnation, incarnation_clocked, owner};
use super::{Decided, Fallback, HELD_WARM_ENDS, Held, Plant, Verdict, fall_back, verdict};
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

fn planted_verdicts() -> Result<(), String> {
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
        let fallen = fall_back(
            &gate,
            unbrought,
            &mut client(&store),
            given,
            &mut no_attempt(),
        );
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
        fall_back(
            &gate,
            unbrought,
            &mut client(&store),
            given,
            &mut no_attempt(),
        )
    });
    match dropped {
        Fallback::Dropped(_) => Ok(()),
        other => Err(format!("a stored drop over a holding account: {other:?}")),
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
    let gate = HostGate::qualified();
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    let mut status = no_attempt();
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    let fallen = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        fall_back(&gate, unbrought, &mut client(&store), given, &mut status)
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    let dropped = DROPPED;
    assert_eq!(status.fallen_back(), Some(dropped));
    status.start(RecoveryKind::Restart, 1_000);
    status.complete();
    let entry = cold_entry(world, status);
    assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
    assert_eq!(
        signal_on_entry("load-refused", entry),
        serde_json::json!("stale-write")
    );
    let carried = sealed(&store, Some(entry));
    assert_eq!(carried.len(), 1, "the sealed report carries the record");
    status.acknowledge(&carried[0]);
    status.start(RecoveryKind::Restart, 3_000);
    assert_eq!(
        status.fallen_back(),
        None,
        "the start behind the acknowledged entry retires the record"
    );
}

#[test]
fn the_dropped_load_s_record_outlives_a_completed_sequence_whose_bring_up_fails() {
    use crate::failover::report::Phase;
    use crate::host::link::{Link, Status};
    let gate = HostGate::qualified();
    let registry = own_holds();
    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    let mut status = no_attempt();
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    let fallen = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        fall_back(&gate, unbrought, &mut client(&store), given, &mut status)
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    assert_eq!(status.fallen_back(), Some(DROPPED));
    status.start(RecoveryKind::Restart, 1_000);
    status.complete();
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
    status.start(RecoveryKind::Restart, 2_000);
    assert_eq!(
        status.fallen_back(),
        Some(DROPPED),
        "a completed sequence with no owner entry keeps the record"
    );
    status.complete();
    let entry = cold_entry(world, status);
    let mut unacknowledged = status;
    unacknowledged.start(RecoveryKind::Restart, 3_000);
    assert_eq!(
        unacknowledged.fallen_back(),
        Some(DROPPED),
        "a start ahead of the acknowledgment keeps the record"
    );
    let shard = crate::storage::store_tests::shard();
    let run = crate::host::link::tests::run;
    let serving = |entry: crate::failover::report::VolumeEntry, pid| Status {
        entry: Some(entry),
        ..Status::idle(shard, entry.volume, run(pid), Phase::Serving)
    };
    let link = Link::default();
    assert!(link.status.publish(serving(entry, 4)), "the cold owner's");
    let mut row = link.status.take();
    let reported = (row.and_then(|kept| kept.entry)).and_then(|entry| entry.fell_back());
    assert_eq!(reported, Some(DROPPED), "the entry the cell held");
    let starting = Status::idle(shard, entry.volume, run(5), Phase::Starting);
    assert!(link.status.publish(starting), "the successor's status");
    row = link.status.take().or(row);
    let carried = sealed(&store, row.and_then(|kept| kept.entry));
    assert_eq!(carried, [], "the report seals the successor's row");
    status.start(RecoveryKind::Restart, 3_000);
    assert_eq!(
        status.fallen_back(),
        Some(DROPPED),
        "the start behind a take that no report sealed keeps the record"
    );
    status.complete();
    let later = cold_entry(world, status);
    assert!(link.status.publish(serving(later, 5)), "the cold owner's");
    row = link.status.take().or(row);
    let carried = sealed(&store, row.and_then(|kept| kept.entry));
    assert_eq!(carried.len(), 1, "the sealed report carries the record");
    status.acknowledge(&carried[0]);
    assert_eq!(
        status.fallen_back(),
        Some(DROPPED),
        "the acknowledged tenure keeps reporting the record"
    );
    status.start(RecoveryKind::Restart, 4_000);
    assert_eq!(
        status.fallen_back(),
        None,
        "the start behind the acknowledgment retires the record"
    );
}

fn sealed(
    store: &crate::storage::store::sim::Shared,
    row: Option<crate::failover::report::VolumeEntry>,
) -> Vec<crate::failover::report::Carried> {
    let entries: Vec<_> = row.into_iter().collect();
    crate::failover::report::tests::carried(shard_now(store).owner, &entries)
}

/// The log's write fails at the clear alone, behind the store's acknowledged commit: the stored record is cleared,
/// the fallback returns the log's error with the client withdrawn, and the cold successor's entry carries the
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
    let mut status = no_attempt();
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    let log = MemLog::default();
    let mut clearing = Client::open(store.clone(), log.clone()).expect("the client opens");
    let (fallen, written) = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        let at = commits(&store);
        log.fail.set(true);
        let fallen = fall_back(&gate, unbrought, &mut clearing, given, &mut status);
        (fallen, commits(&store) - at)
    });
    assert_eq!(fallen, Fallback::Refused(StoreError::Log));
    assert_eq!(written, 1, "the store committed the clear");
    assert_eq!(shard_now(&store).checkpoint, None, "the record is cleared");
    assert_eq!(clearing.alarm(), Alarm::Log, "the client is withdrawn");
    assert_eq!(status.fallen_back(), Some(DROPPED));
    status.start(RecoveryKind::Restart, 1_000);
    status.complete();
    let entry = cold_entry(world, status);
    assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
    assert_eq!(
        signal_on_entry("load-refused", entry),
        serde_json::json!("stale-write")
    );
}

/// The entry of the incarnation that opens cold over `world` under the recovery status `status`, which carries the
/// cold-fallback record's refusal and cause beside an open volume and decodes to itself.
fn cold_entry(
    world: (
        &crate::storage::store::sim::Shared,
        &crate::storage::gate_fixture::Control,
        &crate::storage::device::sim::Media,
    ),
    status: RecoveryStatus,
) -> crate::failover::report::VolumeEntry {
    let dropped = status.fallen_back().expect("a cold-fallback record");
    let (entry, installed) = live_entry(world, status);
    assert_eq!(installed, 0, "the incarnation opens cold");
    let carried = (entry.metadata, entry.load_refusal, entry.load_cause);
    let open = Some(crate::failover::report::Metadata::Open);
    assert_eq!(carried, (open, Some(dropped.refusal), Some(dropped.cause)));
    assert!(!entry.held_load(), "the cold tenure is no held load");
    let encoded = entry.encode().expect("the entry encodes");
    let decoded = crate::failover::report::VolumeEntry::decode(&encoded);
    assert_eq!(decoded, Ok(entry));
    entry
}

/// The entry of the incarnation that reaches `Live` over `world` under the recovery status `status`, with the
/// count of entries its warm load installed.
fn live_entry(
    world: (
        &crate::storage::store::sim::Shared,
        &crate::storage::gate_fixture::Control,
        &crate::storage::device::sim::Media,
    ),
    status: RecoveryStatus,
) -> (crate::failover::report::VolumeEntry, u64) {
    let store = world.0;
    let entry = incarnation(world, |brought, _, _, _| {
        let Ok(owner) = brought else {
            panic!("the incarnation ended short of Live");
        };
        let opened = (owner.readiness(), owner.volume_metadata_outcome());
        assert_eq!(opened, (Readiness::Live, MetadataOutcome::Open));
        let installed = owner.recovery_report().warm.installed;
        let mut reads = client(store);
        let key = crate::storage::store::Key::Shard(shard_now(store).shard);
        let shard = reads.read::<ShardRecord>(key).expect("the shard record");
        let active = shard.value().active;
        let volume = reads.read::<VolumeRecord>(crate::storage::store::Key::Volume(active));
        owner.observe_shard_view(active, Some(&shard), volume.ok().as_ref(), None, 2_000);
        let observed = Observed {
            recovery: Some(status),
            ..Observed::UNAVAILABLE
        };
        (owner.report_entry(2_000, &observed), installed)
    });
    (entry.0.expect("the live owner's entry"), entry.1)
}

/// The cold-fallback record belongs to the attach that opened cold behind the drop. An incarnation of the dropping
/// host that loads a checkpoint warm under a status that still holds the record, as behind another tenure's new
/// capture, reports no refusal and no cause, and `load-refused` stays quiet; so does a cold open under a record
/// of another generation, of another owner, or of a tenure at or above its own `E`.
#[test]
fn the_cold_fallback_record_reaches_only_the_entries_of_a_cold_open_behind_its_drop() {
    use crate::failover::report::Metadata;
    use crate::failover::retire::Target;
    let gate = HostGate::qualified();
    let registry = own_holds();
    let (store, media) = warm_volume();
    let world = (&store, &registry, &media);
    let earlier = Target::of(&shard_now(&store));
    let mut status = no_attempt();
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    status.fell_back(DROPPED.refusal, DROPPED.cause, earlier);
    status.start(RecoveryKind::Restart, 1_000);
    status.complete();
    let (entry, installed) = live_entry(world, status);
    assert!(installed > 0, "the incarnation loads the checkpoint warm");
    assert_eq!(
        (entry.metadata, entry.load_refusal, entry.load_cause),
        (Some(Metadata::Open), None, None),
        "a warm open reports no cold-fallback record"
    );
    assert_eq!(entry.fell_back(), None);
    assert_eq!(fired_on_entries("load-refused", &[entry]), 0);

    let capturing = crate::storage::session_at(3, 0);
    let (empty, _) = crate::storage::warm_sim::tenure_replacing(capturing, 0, |_| Vec::new(), None);
    let store = crate::storage::warm_sim::shard_store_with(empty.named, false, 4, (0, &[]));
    let world = (&store, &registry, &empty.media);
    let mut pending = no_attempt();
    pending.fell_back(
        DROPPED.refusal,
        DROPPED.cause,
        Target::of(&shard_now(&store)),
    );
    let (entry, installed) = live_entry(world, pending);
    assert_eq!(installed, 0, "the named checkpoint holds no entry");
    assert_eq!(
        entry.checkpoint,
        Some(empty.named),
        "the load of the named checkpoint"
    );
    assert_eq!(
        (entry.metadata, entry.load_refusal, entry.load_cause),
        (Some(Metadata::Open), None, None),
        "a warm open that installs no entry reports no cold-fallback record"
    );

    let (store, media, _) = warm_volume_with(true);
    let world = (&store, &registry, &media);
    let mut status = no_attempt();
    status.start(RecoveryKind::Restart, 0);
    status.complete();
    let fallen = incarnation(world, |brought, _, _, given| {
        let Err(unbrought) = brought else {
            panic!("the damaged load reached Live");
        };
        fall_back(&gate, unbrought, &mut client(&store), given, &mut status)
    });
    assert!(matches!(fallen, Fallback::Dropped(_)), "{fallen:?}");
    let dropped = Target::of(&shard_now(&store));
    let elsewhere = [
        Target {
            generation: crate::net::ownership::ShardGeneration::new(dropped.generation.get() + 1)
                .expect("a generation"),
            ..dropped
        },
        Target {
            owner: crate::failover::takeover::tests::c_host(),
            ..dropped
        },
        Target {
            attempts: dropped.attempts + 10,
            ..dropped
        },
    ];
    let activates = Target {
        attempts: dropped.attempts + 1,
        ..dropped
    };
    let mut planted = no_attempt();
    planted.fell_back(DROPPED.refusal, DROPPED.cause, activates);
    let (entry, installed) = live_entry(world, planted);
    assert_eq!(installed, 0, "the incarnation opens cold");
    assert_eq!(
        entry.tenure.map(|(_, epoch)| epoch.get() / 2),
        Some(activates.attempts),
        "the restart activates the planted drop's E"
    );
    assert_eq!(
        (entry.load_refusal, entry.load_cause),
        (None, None),
        "a cold open at the E of the record's drop"
    );
    for other in elsewhere {
        let mut unbound = no_attempt();
        unbound.fell_back(DROPPED.refusal, DROPPED.cause, other);
        let (entry, installed) = live_entry(world, unbound);
        assert_eq!(installed, 0, "{other:?}: the incarnation opens cold");
        assert_eq!(
            (entry.load_refusal, entry.load_cause),
            (None, None),
            "{other:?}: a cold open that is not behind the record's drop"
        );
    }
    // A record of the cause `clock` is none: the fallback drops behind `saved` and `limit` alone, so the recorder
    // keeps nothing of it and the cold successor's entry names no refusal and encodes.
    let mut clocked = no_attempt();
    clocked.fell_back(LoadRefusal::Unrestorable, LoadCause::Clock, dropped);
    let (entry, installed) = live_entry(world, clocked);
    assert_eq!(installed, 0, "the incarnation opens cold");
    assert_eq!(
        (entry.load_refusal, entry.load_cause, entry.clock_class),
        (None, None, None),
        "a cold open behind a recording of the cause clock"
    );
    assert_eq!(entry.encode().map(|_| ()), Ok(()));
    let mut limited = no_attempt();
    limited.fell_back(LoadRefusal::Limits, LoadCause::Limit, dropped);
    let (entry, _) = live_entry(world, limited);
    assert_eq!(
        (entry.load_refusal, entry.load_cause, entry.clock_class),
        (Some(LoadRefusal::Limits), Some(LoadCause::Limit), None),
        "control: a record of the cause limit behind the same drop reaches the entry"
    );
    assert_eq!(entry.encode().map(|_| ()), Ok(()));
    let entry = cold_entry(world, status);
    assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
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
    super::tests::incarnation_linked(world, &link, &mut clearing, |brought, clearing, given| {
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
        let mut status = no_attempt();
        let status = &mut status;
        let sent = store.0.borrow().requests(&key);
        let mut first = || fall_back(&gate, unbrought, clearing, given, status);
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
                let again = fall_back(&gate, unbrought, clearing, given, status);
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
        let again = fall_back(&gate, unbrought, clearing, given, status);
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
            recorded: status.fallen_back(),
            named: shard_now(&store).checkpoint.is_some(),
        }
    })
}

/// Behind a verdict of drop the bring-up hands over no final status. Where the one fallback attempt then ends with
/// the clear not committed (the drop writer's refusal before any request, a write the store denies, a hold behind
/// the verdict), the held load's final status comes back as not handed over, and the status cell then holds the
/// load's refusal and cause at the held target. A clear that commits leaves the cell empty, and so do an unanswered
/// write and a log write that fails behind the commit, whose ends show no definite non-commit.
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
        assert_eq!(ended.recorded, None, "{attempt:?}: no refusal and cause");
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
        let (cleared, recorded) = match attempt {
            Attempt::Unanswered { commit } => (commit, None),
            Attempt::Regression => (true, None),
            _ => (true, Some(DROPPED)),
        };
        assert_eq!(ended.named, !cleared, "{attempt:?}: the stored record");
        assert_eq!(ended.recorded, recorded, "{attempt:?}: the recorded pair");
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
}

/// HELD-WARM-PARK reads the shard record and nothing of the load's account. One held load, refused for the
/// recovery clock, is settled under each hold the fallback can store, over a record one attempt under the count
/// and over a record at it. The fixtures' record stands three attempts past the tenure of its checkpoint and
/// the restart's bump adds the fourth; a record raised by one beforehand stands at five. The fallback returns the
/// stored hold in every row of a hold, and the exit parks exactly at the count, at the tenure of the bring-up. The
/// last rows store a verdict of drop. A load that was given no checkpoint asks the store for no drop, so the count
/// judges that end as it judges a hold. A drop the store refuses, since another write moved the record's version
/// behind the tenure's read and kept its manifest, and a drop that was never sent leave the exit as the bring-up
/// returned it on either side of the count. A decision that parked for some holds alone, that chose its count by
/// the verdict, or that parked every drop that did not commit fails a row.
#[test]
fn every_stored_hold_parks_at_the_count_and_none_one_attempt_under_it() {
    use crate::failover::retire::{Stale, Target};
    use crate::failover::takeover::tests::rewrite;
    use crate::host::{Exit, Refusal};
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Refusal as Denial, StoreError};
    assert_eq!(HELD_WARM_ENDS, 5, "the count the rows are worked for");
    let gate = HostGate::qualified();
    let holds = [
        Held::Outcome,
        Held::Cause,
        Held::Unread,
        Held::Authority,
        Held::Identity,
        Held::Coverage,
        Held::Root,
        Held::Spent,
    ];
    let held = holds.map(|held| (Verdict::Hold(held), "stored", Fallback::Held(held)));
    let ungiven = Fallback::Refused(StoreError::Stale(Stale::Target));
    let refused = |denial| Fallback::Refused(StoreError::Refused(denial));
    let drops = [
        (Verdict::Drop, "ungiven", ungiven),
        (Verdict::Drop, "denied", refused(Denial::Condition)),
        (Verdict::Drop, "unsent", refused(Denial::Unsent)),
    ];
    for (verdict, drop, expected) in held.into_iter().chain(drops) {
        for past in [4, 5] {
            let (store, media) = warm_volume();
            let registry = own_holds();
            rewrite(&store, |record| ShardRecord {
                attempts: record.attempts + past - 4,
                ..record
            });
            let world = (&store, &registry, &media);
            let untrusted = ScriptedClock::untrusted();
            let settled = incarnation_clocked(world, None, untrusted, |brought, read, _, given| {
                let Err(unbrought) = brought else {
                    panic!("the load reached Live under an untrusted clock");
                };
                let decided = unbrought.decided().expect("the bring-up's verdict");
                unbrought.decide(Decided { verdict, ..decided });
                if drop == "denied" {
                    rewrite(&store, |record| record);
                }
                if drop == "unsent" {
                    store.schedule(Arm::Unsent);
                }
                let given = given.filter(|_| drop != "ungiven");
                let fallen = fall_back(
                    &gate,
                    unbrought,
                    &mut client(&store),
                    given,
                    &mut no_attempt(),
                );
                let named = read.expect("the tenure's read").value();
                (fallen, unbrought.exit.clone(), Target::of(named))
            });
            let (fallen, exit, target) = settled;
            let row = format!("{verdict:?} {drop}, {past} attempts past the manifest");
            assert_eq!(fallen, expected, "{row}");
            let parks = Exit::Refused(Refusal::WarmLoad(target));
            let reruns = Exit::Held { recovery: target };
            let asked = matches!(drop, "denied" | "unsent");
            let expected = if past == 5 && !asked { parks } else { reruns };
            assert_eq!(exit, expected, "{row}");
            let record = shard_now(&store);
            assert!(
                record.checkpoint.is_some(),
                "{row}: the checkpoint is named"
            );
            assert_eq!(record.attempts_past_manifest(), past, "{row}");
        }
    }
}

/// The count judges an end of the bring-up that is a hold at its tenure or a turn that unwound, and no other.
/// Over a record at the count, with the hold of a load refused for the recovery clock stored, the fallback is
/// called under each exit a bring-up returns with its owner in custody. A hold at the tenure and an unwound
/// turn come back as the park at that tenure; a stop, a rerun for the volume's metadata, a rerun behind a cold
/// open that zeroed a unit, a hold at a later
/// tenure, a deposed end, a request to retire, a refused device and a fault each stand as they were returned. A hold at the tenure
/// and an unwound turn stand as well over a stored read of the same checkpoint and figure that names another
/// tenure or another active volume than the owner's, and a hold at the tenure stands over a record that names
/// no checkpoint, whose figure counts from the generation's start. A decision that
/// read the record alone would give the request to retire the warm load's park, which publishes no request,
/// one that took the count of any stored read would park a start on another tenure's record, and one that
/// judged the figure alone would park a cold start.
#[test]
fn at_the_count_no_exit_but_a_hold_at_the_tenure_and_an_unwound_turn_parks() {
    use crate::failover::records::VolumeId;
    use crate::failover::retire::Target;
    use crate::failover::takeover::tests::rewrite;
    use crate::host::{Exit, Refusal, Rerun};
    use crate::storage::store::Key;
    let gate = HostGate::qualified();
    let (store, media) = warm_volume();
    let registry = own_holds();
    rewrite(&store, |record| ShardRecord {
        attempts: record.attempts + 1,
        ..record
    });
    let world = (&store, &registry, &media);
    let untrusted = ScriptedClock::untrusted();
    incarnation_clocked(world, None, untrusted, |brought, read, _, given| {
        let Err(unbrought) = brought else {
            panic!("the load reached Live under an untrusted clock");
        };
        let read = read.expect("the tenure's read");
        assert_eq!(read.value().attempts_past_manifest(), 5, "premise");
        let target = Target::of(read.value());
        let decided = unbrought.decided().expect("the bring-up's verdict");
        let later = Target {
            attempts: target.attempts + 1,
            ..target
        };
        let parks = Exit::Refused(Refusal::WarmLoad(target));
        let rows = [
            (Exit::Held { recovery: target }, true),
            (Exit::Rerun(Rerun::Unwound), true),
            (Exit::Stopped, false),
            (Exit::Rerun(Rerun::Metadata), false),
            (Exit::Rerun(Rerun::Cleared), false),
            (Exit::Held { recovery: later }, false),
            (Exit::Deposed, false),
            (Exit::Retire(target), false),
            (
                Exit::Refused(Refusal::Device {
                    outcome: MetadataOutcome::OtherDevice,
                    tenure: target,
                }),
                false,
            ),
            (Exit::Fault(String::new()), false),
        ];
        for (exit, parked) in rows {
            unbrought.exit = exit.clone();
            unbrought.name(read.clone());
            unbrought.decide(decided.clone());
            let _ = fall_back(
                &gate,
                unbrought,
                &mut client(&store),
                given,
                &mut no_attempt(),
            );
            let expected = if parked { &parks } else { &exit };
            assert_eq!(&unbrought.exit, expected, "{exit:?}");
        }
        let own = *read.value();
        let elsewhere = |edit: fn(ShardRecord) -> ShardRecord| {
            let (other, _) = warm_volume();
            rewrite(&other, |_| edit(own));
            let read = client(&other).read::<ShardRecord>(Key::Shard(own.shard));
            read.expect("the edited record")
        };
        let later = elsewhere(|record| ShardRecord {
            attempts: record.attempts + 1,
            ..record
        });
        let moved = elsewhere(|record| ShardRecord {
            active: VolumeId::new("vol-0c").unwrap(),
            ..record
        });
        for foreign in [later, moved] {
            let record = *foreign.value();
            assert!(record.checkpoint.is_some());
            assert!(record.attempts_past_manifest() >= HELD_WARM_ENDS);
            for exit in [Exit::Held { recovery: target }, Exit::Rerun(Rerun::Unwound)] {
                unbrought.exit = exit.clone();
                unbrought.name(foreign.clone());
                unbrought.decide(decided.clone());
                let _ = fall_back(
                    &gate,
                    unbrought,
                    &mut client(&store),
                    given,
                    &mut no_attempt(),
                );
                assert_eq!(unbrought.exit, exit, "over {record:?}");
            }
        }
        // The owner's own tenure over a record that names no checkpoint, as a cold start reads it: the figure
        // counts from the generation's start and stands past the bound, and the hold is not judged.
        let cold = elsewhere(|record| ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: crate::failover::records::Ancestry::default(),
            ..record
        });
        assert!(cold.value().attempts_past_manifest() >= HELD_WARM_ENDS);
        let held = Exit::Held { recovery: target };
        unbrought.exit = held.clone();
        unbrought.name(cold);
        unbrought.decide(decided.clone());
        let _ = fall_back(
            &gate,
            unbrought,
            &mut client(&store),
            given,
            &mut no_attempt(),
        );
        assert_eq!(
            unbrought.exit, held,
            "over a record that names no checkpoint"
        );
    });
}
