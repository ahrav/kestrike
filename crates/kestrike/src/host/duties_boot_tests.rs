use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::Open;
use super::capture::Pass;
use super::capture_tests::{
    capture_duties_under, fresh_store, gets_over, load_counts, policy, policy_every, published,
    shard_record,
};
use super::tests::{Filling, fill_bytes_until};
use crate::host::fallback::{Fallback, fall_back};
use crate::host::serve::Custody;
use crate::host::serve::loop_tests::{
    BOOTED, REFUSED, Short, Stage, TRUSTED, staged_fresh_reading, staged_reading_over,
};
use crate::host::serve::tests::content;
use crate::host::{Exit, HostGate};
use crate::net::Outcome as Fetched;
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::Control;
use crate::storage::portable::boot_tests::{BOOT, HOST, here, witness};
use crate::storage::portable::{BootWitness, Reading, Trust, Untrusted};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::client;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::{object_key, row_unit, storage, storage_sampled};
use crate::storage::{CapturePolicy, IO_UNIT, LoadRefusal, MetadataOutcome, Storage, WorkBudget};

const UNTRUSTED: Reading = Reading {
    trust: Trust::Untrusted(Untrusted::UnorderedWriter),
    ..TRUSTED
};

const NEVER: u64 = u64::MAX;
const SOON: u64 = 2_500_000_000;
const PAST: u64 = 3_000_000_000;

const UNRESTORABLE: MetadataOutcome = MetadataOutcome::Unloadable(LoadRefusal::Unrestorable);

struct Booted;

impl Booted {
    fn on(witness: Option<BootWitness>) -> Self {
        BOOTED.with(|booted| booted.set(witness));
        Self
    }
}

impl Drop for Booted {
    fn drop(&mut self) {
        BOOTED.with(|booted| booted.set(None));
    }
}

struct Left {
    volume: (Shared, Media),
    registry: Control,
    after: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Until {
    Cut,
    Suffix,
}

fn live<'w>(staged: Result<Stage<'w>, Short>) -> Stage<'w> {
    staged.unwrap_or_else(|short| panic!("the bring-up ended short of Live: {short:?}"))
}

fn tenure(
    stage: &mut Stage<'_>,
    fills: &[(u8, u64)],
    removed: &[u8],
    (policy, until): (CapturePolicy, Until),
) -> Left {
    let mut duties = capture_duties_under(stage, policy);
    let storage = stage.storage;
    let mut filling: Filling<'_> = None;
    let (mut filled, mut invalidated, mut published_at) = (0, 0, 0);
    let ended = Cell::new(false);
    let (served, _) = stage.serve_until(
        |_, _, stop| {
            if ended.get() {
                stop.store(true, Ordering::Release);
            }
        },
        |owner, now| {
            let exit = duties.turn(owner, now);
            if duties.open == Open::Opened && filled < fills.len() {
                let (n, expires) = fills[filled];
                let payload = content(n, n);
                match fill_bytes_until(owner, storage, &mut filling, (n, &payload), expires) {
                    Some(Ok(())) => {
                        filled += 1;
                        published_at = published(&duties);
                    }
                    Some(Err(error)) => panic!("the FILL of object {n} is refused: {error:?}"),
                    None => {}
                }
            }
            if filled == fills.len() && invalidated < removed.len() {
                let mut budget = WorkBudget::new(1 << 20);
                let key = object_key(removed[invalidated]);
                assert!(owner.invalidate(&key, 4, &mut budget).is_ok());
                invalidated += 1;
            }
            let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
            let pass_idle = matches!(duties.capture.as_ref().unwrap().pass, Pass::Idle);
            let after = published(&duties) - published_at;
            let done = until == Until::Suffix || (after >= 2 && pass_idle);
            let changed = filled == fills.len() && invalidated == removed.len();
            let opened = duties.open == Open::Opened;
            ended.set(opened && changed && done && idle);
            exit
        },
    );
    assert_eq!(served.exit, Exit::Stopped);
    Left {
        volume: (stage.store.clone(), stage.media.clone()),
        registry: stage.registry.clone(),
        after: published(&duties) - published_at,
    }
}

fn first_tenure(fills: &[(u8, u64)], removed: &[u8]) -> Left {
    staged_fresh_reading(fresh_store(), UNTRUSTED, |staged| {
        tenure(&mut live(staged), fills, removed, (policy(), Until::Cut))
    })
}

type Served = Vec<(u8, Fetched, Vec<u8>)>;
type Restart = Result<(Served, (u64, u64, u64)), (Short, String)>;

fn hit(n: u8) -> (u8, Fetched, Vec<u8>) {
    (n, Fetched::Complete, content(n, n))
}

fn miss(n: u8) -> (u8, Fetched, Vec<u8>) {
    (n, Fetched::Missing, Vec::new())
}

fn restarted(
    left: Left,
    (make, reading): (fn() -> Storage<TestPlatform>, Reading),
    keys: &[u8],
) -> Restart {
    struct Unobserved;
    impl Drop for Unobserved {
        fn drop(&mut self) {
            REFUSED.with(|observer| observer.replace(None));
        }
    }
    let _unobserved = Unobserved;
    let reason = Rc::new(RefCell::new(String::new()));
    let seen = Rc::clone(&reason);
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |unbrought, _| {
            let text = match &unbrought.custody {
                Custody::Owner(owner) => owner.open_reason().to_string(),
                Custody::Driver { .. } | Custody::Volume { .. } => "no owner".to_owned(),
            };
            seen.replace(text);
        })));
    });
    let served = staged_reading_over(left.volume, left.registry, (make, reading), |staged| {
        staged.map(|mut stage| {
            let counts = load_counts(&stage);
            (gets_over(&mut stage, keys, || ()).0, counts)
        })
    });
    served.map_err(|short| (short, reason.take()))
}

fn refused_on_the_clock(restart: Restart, case: &str) {
    let ((exit, outcome), reason) = match restart {
        Ok(served) => panic!("{case}: the restart opened and served {served:?}"),
        Err(short) => short,
    };
    assert!(matches!(exit, Exit::Held { .. }), "{case}: {exit:?}");
    assert_eq!(outcome, Some(UNRESTORABLE), "{case}");
    assert!(
        reason.starts_with("LoadRefusal::Unrestorable cause=Clock"),
        "{case}: {reason}"
    );
}

#[test]
fn a_restart_on_its_own_boot_under_a_reader_that_trusts_no_reading_opens_warm_and_serves_what_it_held()
 {
    let _booted = Booted::on(Some(here()));
    let a = first_tenure(&[(9, NEVER), (10, SOON), (11, NEVER)], &[11]);
    assert!(a.after >= 2, "a cut of tenure A holds its FILLs");
    let (served, (installed, omitted, _)) =
        restarted(a, (|| storage_sampled(PAST), UNTRUSTED), &[9, 10, 11])
            .unwrap_or_else(|short| panic!("{short:?}"));
    assert_eq!(
        served,
        [hit(9), miss(10), miss(11)],
        "object 10's second has passed and object 11 was invalidated"
    );
    assert_eq!(
        (installed, omitted),
        (2, 0),
        "the second that passed stays installed"
    );
}

#[test]
fn a_restart_on_its_own_boot_serves_an_entry_until_its_saved_second_and_no_longer() {
    const EDGE: u64 = 3_000_000_000;
    let before: fn() -> Storage<TestPlatform> = || storage_sampled(EDGE - 1);
    let at: fn() -> Storage<TestPlatform> = || storage_sampled(EDGE);
    for (make, served) in [(before, hit(10)), (at, miss(10))] {
        let _booted = Booted::on(Some(here()));
        let a = first_tenure(&[(10, EDGE)], &[]);
        let (gets, (installed, omitted, _)) =
            restarted(a, (make, UNTRUSTED), &[10]).unwrap_or_else(|short| panic!("{short:?}"));
        assert_eq!(gets, [served]);
        assert_eq!((installed, omitted), (1, 0));
    }
}

#[test]
fn the_same_restart_on_another_boot_or_host_or_behind_a_disruption_loads_by_the_portable_pair_alone()
 {
    let other_boot = "ffffffff-0000-4000-8000-000000000001";
    let elsewhere = [
        ("no witness", None),
        (
            "another boot",
            Some(witness(HOST, other_boot, 7, (100, 200))),
        ),
        (
            "another host",
            Some(witness("i-0fedcba9876543210", BOOT, 7, (100, 200))),
        ),
        ("another marker", Some(witness(HOST, BOOT, 8, (100, 200)))),
        (
            "a higher boot offset",
            Some(witness(HOST, BOOT, 7, (201, 300))),
        ),
    ];
    for (case, later) in elsewhere {
        for trusted in [false, true] {
            let _booted = Booted::on(Some(here()));
            let a = first_tenure(&[(9, NEVER)], &[]);
            BOOTED.with(|booted| booted.set(later));
            let case = format!("{case}, a trusted reading: {trusted}");
            if !trusted {
                let restart = restarted(a, (|| storage(1), UNTRUSTED), &[9]);
                refused_on_the_clock(restart, &case);
                continue;
            }
            let (served, (installed, omitted, _)) = restarted(a, (|| storage(1), TRUSTED), &[9])
                .unwrap_or_else(|short| panic!("{case}: {short:?}"));
            assert_eq!(served, [miss(9)], "{case}");
            assert_eq!((installed, omitted), (0, 1), "{case}");
        }
    }
}

#[test]
fn a_tenure_with_no_witness_writes_no_stamp_and_its_restart_on_the_same_boot_loads_by_the_portable_pair_alone()
 {
    for trusted in [false, true] {
        let a = {
            let _unbooted = Booted::on(None);
            first_tenure(&[(9, NEVER)], &[])
        };
        let _booted = Booted::on(Some(here()));
        let case = format!("a trusted reading: {trusted}");
        if !trusted {
            let restart = restarted(a, (|| storage(1), UNTRUSTED), &[9]);
            refused_on_the_clock(restart, &case);
            continue;
        }
        let (served, (installed, omitted, _)) = restarted(a, (|| storage(1), TRUSTED), &[9])
            .unwrap_or_else(|short| panic!("{case}: {short:?}"));
        assert_eq!(served, [miss(9)], "{case}");
        assert_eq!((installed, omitted), (0, 1), "{case}");
    }
}

fn second_tenure(
    first: Left,
    reading: Reading,
    fills: &[(u8, u64)],
    removed: &[u8],
) -> (Left, (u64, u64, u64)) {
    second_tenure_until(first, reading, (fills, removed), Until::Suffix)
}

fn second_tenure_until(
    first: Left,
    reading: Reading,
    (fills, removed): (&[(u8, u64)], &[u8]),
    until: Until,
) -> (Left, (u64, u64, u64)) {
    let make: fn() -> Storage<TestPlatform> = || storage(1);
    staged_reading_over(first.volume, first.registry, (make, reading), |staged| {
        let mut stage = live(staged);
        let counts = load_counts(&stage);
        stage.clock.queue(&[UNTRUSTED]);
        let policy = match until {
            Until::Cut => policy(),
            Until::Suffix => policy_every(20_000_000),
        };
        let left = tenure(&mut stage, fills, removed, (policy, until));
        match until {
            Until::Cut => assert!(
                left.after >= 2,
                "a cut of the second tenure holds its changes"
            ),
            Until::Suffix => assert_eq!(left.after, 0, "the record still names the first cut"),
        }
        (left, counts)
    })
}

#[test]
fn an_entry_a_load_on_another_host_omitted_stays_a_miss_at_a_later_load_of_the_first_boot() {
    let other = witness("i-0fedcba9876543210", BOOT, 7, (100, 200));
    let twelve = [(12, NEVER)];
    for (trusted, fills) in [
        (false, &[][..]),
        (false, &twelve[..]),
        (true, &[][..]),
        (true, &twelve[..]),
    ] {
        let _booted = Booted::on(Some(here()));
        let a = first_tenure(&[(9, NEVER)], &[]);
        BOOTED.with(|booted| booted.set(Some(other)));
        let (b, (installed, omitted, _)) = second_tenure(a, TRUSTED, fills, &[]);
        assert_eq!(
            (installed, omitted),
            (0, 1),
            "the other host omits object 9"
        );
        BOOTED.with(|booted| booted.set(Some(here())));
        let case = format!(
            "back on the first boot behind {} FILLs of the other host, a trusted reading: {trusted}",
            fills.len()
        );
        if !trusted {
            let restart = restarted(b, (|| storage(1), UNTRUSTED), &[9, 12]);
            refused_on_the_clock(restart, &case);
            continue;
        }
        let (served, counts) = restarted(b, (|| storage(1), TRUSTED), &[9, 12])
            .unwrap_or_else(|short| panic!("{case}: {short:?}"));
        assert_eq!(served, [miss(9), miss(12)], "{case}");
        let expected = match fills.is_empty() {
            true => (0, 1, 0),
            false => (0, 1, 1),
        };
        assert_eq!(
            counts, expected,
            "{case}: an insert of object 12 supersedes object 9's entry and is omitted itself"
        );
    }
}

#[test]
fn a_second_restart_on_the_same_boot_restores_through_the_first_restart_s_suffix_stamp_and_keeps_its_invalidation()
 {
    for until in [Until::Suffix, Until::Cut] {
        let _booted = Booted::on(Some(here()));
        let a = first_tenure(&[(9, NEVER), (10, NEVER)], &[]);
        let changes: (&[(u8, u64)], &[u8]) = (&[(12, NEVER)], &[9]);
        let (b, (installed, omitted, _)) = second_tenure_until(a, UNTRUSTED, changes, until);
        assert_eq!((installed, omitted), (2, 0), "the first restart opens warm");
        let (served, (installed, omitted, _)) =
            restarted(b, (|| storage(1), UNTRUSTED), &[9, 10, 12])
                .unwrap_or_else(|short| panic!("{short:?}"));
        let cut = until == Until::Cut;
        assert_eq!(served, [miss(9), hit(10), hit(12)], "a cut: {cut}");
        assert_eq!((installed, omitted), (2, 0), "a cut: {cut}");
    }
}

fn fail_unit_0(left: &Left) {
    let record = shard_record(&left.volume.0);
    let named = record.checkpoint.expect("the record names a checkpoint");
    let at = (row_unit(named, 0) - 1) as usize * IO_UNIT;
    left.volume.1.borrow_mut()[at + IO_UNIT - 1] ^= 1;
}

#[test]
fn a_restart_over_a_failed_unit_0_beside_a_live_second_is_refused_drops_its_checkpoint_and_the_next_start_opens_cold()
 {
    struct Unobserved;
    impl Drop for Unobserved {
        fn drop(&mut self) {
            REFUSED.with(|observer| observer.replace(None));
        }
    }
    let _booted = Booted::on(Some(here()));
    let a = first_tenure(&[(9, NEVER)], &[]);
    fail_unit_0(&a);
    let (store, media, registry) = (a.volume.0.clone(), a.volume.1.clone(), a.registry.clone());
    let fallen = Rc::new(RefCell::new(None));
    let (seen, writer) = (Rc::clone(&fallen), store.clone());
    let _unobserved = Unobserved;
    REFUSED.with(|observer| {
        observer.replace(Some(Box::new(move |unbrought, given| {
            let reason = match &unbrought.custody {
                Custody::Owner(owner) => owner.open_reason().to_string(),
                Custody::Driver { .. } | Custody::Volume { .. } => "no owner".to_owned(),
            };
            let mut status = crate::failover::report::RecoveryStatus::NO_ATTEMPT;
            let gate = HostGate::qualified();
            let fell = fall_back(&gate, unbrought, &mut client(&writer), given, &mut status);
            seen.replace(Some((reason, matches!(fell, Fallback::Dropped(_)))));
        })));
    });
    let make: fn() -> Storage<TestPlatform> = || storage(1);
    let volume = (store.clone(), media.clone());
    let short = staged_reading_over(volume, registry.clone(), (make, UNTRUSTED), |staged| {
        staged.map(|_| ()).err()
    });
    let (exit, outcome) = short.expect("the load over the failed unit 0 is refused");
    assert!(matches!(exit, Exit::Held { .. }), "{exit:?}");
    let stale = MetadataOutcome::Unloadable(LoadRefusal::StaleWrite);
    assert_eq!(outcome, Some(stale));
    let (reason, dropped) = fallen.take().expect("the bring-up ended short of Live");
    assert!(
        reason.starts_with("LoadRefusal::StaleWrite cause=Saved"),
        "{reason}"
    );
    assert!(dropped, "the fallback drops the checkpoint");
    assert_eq!(shard_record(&store).checkpoint, None);
    let cold = Left {
        volume: (store, media),
        registry,
        after: 0,
    };
    let (served, (installed, omitted, _)) = restarted(cold, (make, UNTRUSTED), &[9])
        .unwrap_or_else(|short| panic!("the start behind the drop: {short:?}"));
    assert_eq!(served, [miss(9)], "the next start opens cold");
    assert_eq!((installed, omitted), (0, 0));
}
