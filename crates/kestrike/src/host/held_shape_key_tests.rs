use std::collections::BTreeMap;

use super::link::tests::run;
use super::recover::{held_status, restart_exit};
use super::{Exit, Rerun};
use crate::failover::evidence::NotSole;
use crate::failover::record::RecordError;
use crate::failover::records::{CodecError, Reach, SuccessorRule};
use crate::failover::report::alarm_tests::{Deltas, catalog, controls, evaluate};
use crate::failover::report::{
    HeldShape, RecoveryKind, RecoveryNext, RecoveryRefusal, RecoveryStatus, StoreClass, VolumeEntry,
};
use crate::failover::restart::tests::{host as a_host, shard_record};
use crate::failover::restart::{
    Check, Disposition, Driver, Failed, Lineage, Local, Refused, disposition,
};
use crate::failover::retire::{Stale, Target, Trigger};
use crate::failover::takeover::tests::holder_of;
use crate::net::ownership::session_of;
use crate::storage::SessionRefusal;
use crate::storage::page_coverage::{FenceRefused, FencingRefusal, Withdraw};
use crate::storage::store::{Key as StoreKey, Refusal as StoreRefusal, Regression, StoreError};
use crate::storage::store_tests::shard;

fn store_errors() -> Vec<(&'static str, StoreError)> {
    vec![
        ("unavailable", StoreError::Unavailable),
        (
            "refused.condition",
            StoreError::Refused(StoreRefusal::Condition),
        ),
        (
            "refused.rejected",
            StoreError::Refused(StoreRefusal::Rejected),
        ),
        ("refused.denied", StoreError::Refused(StoreRefusal::Denied)),
        ("refused.unsent", StoreError::Refused(StoreRefusal::Unsent)),
        ("unknown", StoreError::Unknown),
        ("absent", StoreError::Absent),
        ("codec", StoreError::Codec(CodecError::Length)),
        ("successor", StoreError::Successor(SuccessorRule::Identity)),
        (
            "flip",
            StoreError::Flip(crate::failover::flip::FlipRefusal::NoSpare),
        ),
        ("stale", StoreError::Stale(Stale::Target)),
        ("attempts-exhausted", StoreError::AttemptsExhausted),
        (
            "regression",
            StoreError::Regression(Regression::Value(StoreKey::Shard(shard()))),
        ),
        ("withdrawn", StoreError::Withdrawn),
        ("namespace", StoreError::Namespace),
        ("log", StoreError::Log),
    ]
}

const NOT_SOLE: [(&str, NotSole); 7] = [
    ("excess", NotSole::Excess),
    ("unreadable", NotSole::Unreadable),
    ("reservation-type", NotSole::ReservationType),
    ("duplicate-own-record", NotSole::DuplicateOwnRecord),
    ("foreign-holder", NotSole::ForeignHolder),
    ("foreign-registrant", NotSole::ForeignRegistrant),
    ("not-holder", NotSole::NotHolder),
];

const LOCAL: [(&str, Local); 8] = [
    ("absent", Local::Absent),
    ("unreadable", Local::Unreadable),
    ("invalid", Local::Invalid(RecordError::Length)),
    ("binding", Local::Binding),
    ("retained", Local::Retained),
    ("unenrolled", Local::Unenrolled),
    ("altered", Local::Altered),
    ("ended", Local::Ended),
];

fn coverage() -> Vec<(String, FenceRefused)> {
    let generation = shard_record(4).generation.get() as u32;
    let fence = |fence| FenceRefused::Fence(Withdraw::NewerFence { page: 0, fence });
    let mut rows = vec![
        (
            "fencing.shard".to_owned(),
            FenceRefused::Fencing(FencingRefusal::Shard),
        ),
        (
            "fencing.generation".to_owned(),
            FenceRefused::Fencing(FencingRefusal::Generation),
        ),
        (
            "fencing.page-cap".to_owned(),
            FenceRefused::Fencing(FencingRefusal::PageCap(
                crate::storage::page_coverage::SHORT_BY_ONE,
            )),
        ),
        (
            "newer-fence.activated".to_owned(),
            fence(session_of(generation, 200)),
        ),
        ("newer-fence.no-session".to_owned(), fence(u64::MAX)),
        (
            "malformed".to_owned(),
            FenceRefused::Fence(Withdraw::Malformed { page: 0 }),
        ),
        (
            "no-page".to_owned(),
            FenceRefused::Fence(Withdraw::NoPage { page: 0 }),
        ),
        (
            "unpaired".to_owned(),
            FenceRefused::Fence(Withdraw::Unpaired),
        ),
        (
            "unresolved".to_owned(),
            FenceRefused::Unresolved { page: 0 },
        ),
    ];
    for (class, error) in store_errors() {
        rows.push((
            format!("store.{class}"),
            FenceRefused::Fence(Withdraw::Store(error)),
        ));
    }
    rows
}

fn confirmed() -> Vec<(String, Check)> {
    let failed = Failed(None);
    let mut rows = vec![
        ("second-report".to_owned(), Check::SecondReport(failed)),
        ("recorded-holder".to_owned(), Check::RecordedHolder),
        ("unheld".to_owned(), Check::Unheld),
        ("unobserved".to_owned(), Check::Unobserved),
        (
            "records.unavailable".to_owned(),
            Check::Records(StoreError::Unavailable),
        ),
        (
            "records.unknown".to_owned(),
            Check::Records(StoreError::Unknown),
        ),
        ("volume.events".to_owned(), Check::Volume(Trigger::Events)),
        ("named".to_owned(), Check::Named),
    ];
    for (name, refusal) in NOT_SOLE {
        rows.push((format!("not-sole.{name}"), Check::NotSole(refusal)));
    }
    for (name, local) in [LOCAL[3], LOCAL[5], LOCAL[6], LOCAL[7]] {
        rows.push((format!("local.{name}"), Check::Local(local)));
    }
    rows
}

fn checks() -> Vec<(String, Check)> {
    let failed = Failed(None);
    let mut rows: Vec<(String, Check)> = Vec::new();
    let mut push = |name: String, check: Check| rows.push((name, check));
    for (class, error) in store_errors() {
        push(format!("records/{class}"), Check::Records(error));
    }
    push("deposed".to_owned(), Check::Deposed);
    push("recorded-holder".to_owned(), Check::RecordedHolder);
    push("lineage/full".to_owned(), Check::Lineage(Lineage::Full));
    push(
        "lineage/register".to_owned(),
        Check::Lineage(Lineage::Register(failed)),
    );
    push(
        "lineage/superseded".to_owned(),
        Check::Lineage(Lineage::Superseded),
    );
    for (class, error) in store_errors() {
        push(
            format!("lineage/reread/{class}"),
            Check::Lineage(Lineage::Reread(error)),
        );
    }
    push(
        "lineage/preempt".to_owned(),
        Check::Lineage(Lineage::Preempt(failed)),
    );
    for (name, check) in confirmed() {
        push(
            format!("lineage/confirm/{name}"),
            Check::Lineage(Lineage::Confirm(Box::new(check))),
        );
    }
    push("unheld".to_owned(), Check::Unheld);
    push("unfenced".to_owned(), Check::Unfenced);
    push("fresh".to_owned(), Check::Fresh);
    for (name, reach) in [("instance", Reach::Instance), ("attached", Reach::Attached)] {
        push(format!("reach/{name}"), Check::Reach(reach));
    }
    let triggers = [
        ("volume-state", Trigger::VolumeState),
        ("events", Trigger::Events),
        ("modification", Trigger::Modification),
        ("activation", Trigger::Activation),
        ("format", Trigger::Format { version: 3 }),
        ("report", Trigger::Report(NotSole::Excess)),
    ];
    for (name, trigger) in triggers {
        push(format!("volume/{name}"), Check::Volume(trigger));
    }
    let exhausted = [
        ("generation", SessionRefusal::GenerationExhausted),
        ("attempts", SessionRefusal::AttemptsExhausted),
    ];
    for (name, refusal) in exhausted {
        push(format!("exhausted/{name}"), Check::Exhausted(refusal));
    }
    push("suffix-only".to_owned(), Check::SuffixOnly);
    push("named".to_owned(), Check::Named);
    for (name, local) in LOCAL {
        push(format!("local/{name}"), Check::Local(local));
    }
    for (name, driver) in [
        ("live-queues", Driver::LiveQueues),
        ("kernel-binding", Driver::KernelBinding),
        ("stale-record", Driver::StaleRecord),
        ("geometry-mismatch", Driver::GeometryMismatch),
    ] {
        push(format!("driver/{name}"), Check::Driver(driver));
    }
    push("ready".to_owned(), Check::Ready(failed));
    push("host-id".to_owned(), Check::HostId(failed));
    push("first-report".to_owned(), Check::FirstReport(failed));
    for (name, refusal) in NOT_SOLE {
        push(format!("not-holding/{name}"), Check::NotHolding(refusal));
    }
    push("unobserved".to_owned(), Check::Unobserved);
    for (class, error) in store_errors() {
        push(format!("bump/{class}"), Check::Bump(error));
    }
    push("preempt".to_owned(), Check::Preempt(failed));
    push("second-report".to_owned(), Check::SecondReport(failed));
    for (name, refusal) in NOT_SOLE {
        push(format!("not-sole/{name}"), Check::NotSole(refusal));
    }
    for (name, refused) in coverage() {
        push(format!("coverage/{name}"), Check::Coverage(refused));
    }
    for (class, error) in store_errors() {
        push(format!("confirm/{class}"), Check::Confirm(error));
    }
    rows
}

pub(super) fn pages(entry: VolumeEntry) -> Vec<String> {
    let catalog = catalog();
    let rows = catalog["rows"].as_array().unwrap();
    let report = |row: &&serde_json::Value| row["source"] == "report";
    let longest = (rows.iter().filter(report))
        .filter_map(|row| row["window"]["reports"].as_u64())
        .max()
        .unwrap();
    let steps: Vec<controls::Step> = (0..=longest)
        .map(|_| controls::Step::Report {
            host: 1,
            state: Box::new(controls::host_state()),
            entries: vec![entry],
        })
        .collect();
    let (inputs, refused) = controls::sealed(&steps);
    assert_eq!(refused, [], "the readers accept the entry");
    (rows.iter().filter(report))
        .filter(|row| !evaluate(row, &inputs, Deltas::ResetAware).is_empty())
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect()
}

fn shape_of(check: &Check) -> HeldShape {
    match check {
        Check::Bump(StoreError::Unknown) => HeldShape::BumpUnknown,
        Check::Bump(StoreError::Refused(_)) => HeldShape::BumpUnsent,
        Check::Lineage(Lineage::Full | Lineage::Register(_) | Lineage::Preempt(_)) => {
            HeldShape::Lineage
        }
        Check::Lineage(Lineage::Confirm(confirmed)) => match **confirmed {
            Check::SecondReport(_) | Check::NotSole(NotSole::Unreadable) => HeldShape::Lineage,
            _ => HeldShape::Refusal,
        },
        _ => HeldShape::Refusal,
    }
}

#[test]
fn each_restart_refusal_that_ends_held_hands_over_one_entry_of_one_shape() {
    let target = Target::of(&shard_record(4));
    let holder = holder_of(a_host());
    let key = (&holder, shard(), run(2));
    let mut shapes: BTreeMap<String, usize> = BTreeMap::new();
    let mut fired: BTreeMap<String, usize> = BTreeMap::new();
    let (mut held, mut other, mut unbuilt) = (0, 0, 0);
    for (name, check) in checks() {
        let (flip, recovery) = match disposition(&check) {
            Disposition::Flip => (Some(target), None),
            Disposition::Hold => (None, Some(target)),
            Disposition::Neither => (None, None),
        };
        let refused = Refused {
            check: check.clone(),
            flip,
            recovery,
        };
        let mut status = RecoveryStatus::NO_ATTEMPT;
        status.start(RecoveryKind::Restart, 100);
        status.refuse(RecoveryRefusal::from(&refused));
        let exit = restart_exit(&refused);
        let last = held_status(key, &exit, &status, 200);
        if !matches!(exit, Exit::Held { .. }) {
            assert_eq!(
                last, None,
                "{name}: an end that is not held hands over none"
            );
            other += 1;
            continue;
        }
        held += 1;
        let unsent = StoreError::Refused(StoreRefusal::Unsent);
        if matches!(&check, Check::Bump(StoreError::Refused(_))) && check != Check::Bump(unsent) {
            assert_eq!(
                last, None,
                "{name}: a bump the store refused keeps the unsent rule"
            );
            unbuilt += 1;
            continue;
        }
        let last = last.unwrap_or_else(|| panic!("{name}: a held end hands over its status"));
        let entry = last.entry.expect("the final status holds its entry");
        let shape = shape_of(&check);
        assert_eq!(entry.held_shape(), Some(shape), "{name}");
        let predicates = [entry.held_restart(), entry.held_unsent(), entry.held_load()];
        let named = predicates.iter().filter(|held| **held).count();
        let bump = matches!(shape, HeldShape::BumpUnknown | HeldShape::BumpUnsent);
        assert_eq!(named, usize::from(bump), "{name}: {predicates:?}");
        let bytes = entry
            .encode()
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(VolumeEntry::decode(&bytes), Ok(entry), "{name}");
        let part = status.recovery(200);
        assert_eq!(
            entry.recovery, part,
            "{name}: the entry holds the refusal's part"
        );
        assert_eq!(part.next, Some(RecoveryNext::Hold), "{name}");
        assert_eq!(
            (
                last.tenure,
                last.target,
                entry.tenure.map(|(_, epoch)| epoch.get())
            ),
            (None, Some(target), Some(2 * target.attempts)),
            "{name}: the status names no tenure and the entry the read record's"
        );
        let unwound = Exit::Rerun(Rerun::Unwound);
        assert_eq!(held_status(key, &unwound, &status, 200), None, "{name}");
        let unread = Exit::Held {
            recovery: Target {
                attempts: 0,
                ..target
            },
        };
        assert_eq!(held_status(key, &unread, &status, 200), None, "{name}");
        *shapes.entry(format!("{shape:?}")).or_default() += 1;
        let rows = pages(entry);
        let rows = match rows.is_empty() {
            true => format!("none {:?}", part.check.unwrap()),
            false => rows.join(","),
        };
        *fired.entry(rows).or_default() += 1;
        if shape == HeldShape::BumpUnsent {
            assert_eq!(part.store, Some(StoreClass::Refused), "{name}");
        }
    }
    let counted = |counts: &BTreeMap<String, usize>| -> Vec<(String, usize)> {
        counts
            .iter()
            .map(|(name, count)| (name.clone(), *count))
            .collect()
    };
    assert_eq!((held, other, unbuilt), (104, 57, 3));
    let shapes = counted(&shapes);
    let expected = [
        ("BumpUnknown", 1),
        ("BumpUnsent", 1),
        ("Lineage", 5),
        ("Refusal", 94),
    ];
    assert_eq!(
        shapes,
        expected.map(|(name, count)| (name.to_owned(), count))
    );
    let fired = counted(&fired);
    let expected = [
        ("hold-device", 12),
        ("hold-recorded-holder", 5),
        ("hold-store", 56),
        ("none Coverage", 5),
        ("none RecordedHolder", 17),
        ("none Unfenced", 1),
        ("unknown-recovery-write", 5),
    ];
    assert_eq!(
        fired,
        expected.map(|(name, count)| (name.to_owned(), count))
    );
}
