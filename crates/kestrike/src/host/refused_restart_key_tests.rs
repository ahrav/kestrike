//! Each row pairs a same-host restart refusal ([`Check`]) with the flip request and recovery hint from
//! [`disposition`]. The case records each row's report recovery part, its exit from [`restart_exit`], the alarm
//! rows that fire when the base owner entry carries that recovery part for one report beyond the longest alarm
//! window, and the final status [`held_status`] builds.

use std::collections::BTreeMap;

use super::Exit;
use super::link::tests::run;
use super::recover::{held_status, restart_exit};
use crate::failover::evidence::NotSole;
use crate::failover::record::RecordError;
use crate::failover::records::{CodecError, Reach, SuccessorRule};
use crate::failover::report::alarm_tests::{Deltas, catalog, controls, evaluate};
use crate::failover::report::{
    Ended, Recovery, RecoveryKind, RecoveryRefusal, RecoveryStatus, VolumeEntry,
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

/// The cases cover every [`StoreError`] variant and every [`StoreRefusal`] variant within `StoreError::Refused`.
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
            FenceRefused::Fencing(FencingRefusal::PageCap),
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
    rows
}

fn kebab(value: &dyn std::fmt::Debug) -> String {
    let name = format!("{value:?}");
    let mut out = String::new();
    for (at, letter) in name.chars().enumerate() {
        if letter.is_ascii_uppercase() && at > 0 {
            out.push('-');
        }
        out.push(letter.to_ascii_lowercase());
    }
    out
}

fn label<T: std::fmt::Debug>(value: Option<T>) -> String {
    value.map_or_else(|| "-".to_owned(), |value| kebab(&value))
}

fn exit_name(exit: &Exit) -> String {
    match exit {
        Exit::Held { .. } => "held".to_owned(),
        Exit::Retire(_) => "retire".to_owned(),
        Exit::Refused(_) => "refused".to_owned(),
        Exit::Rerun(rerun) => format!("rerun.{}", kebab(rerun)),
        Exit::Fault(_) => "fault".to_owned(),
        Exit::Deposed | Exit::Stopped | Exit::Retired => kebab(exit),
    }
}

fn firing(entry: VolumeEntry) -> Vec<String> {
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
    if let Some(first) = refused.first() {
        return vec![format!("unaccepted:{first:?}")];
    }
    (rows.iter().filter(report))
        .filter(|row| !evaluate(row, &inputs, Deltas::ResetAware).is_empty())
        .map(|row| {
            let text = |key: &str| row[key].as_str().unwrap().to_owned();
            format!("{}:{}:{}", text("id"), text("severity"), text("runbook"))
        })
        .collect()
}

fn listed(rows: &[String]) -> String {
    match rows.is_empty() {
        true => "-".to_owned(),
        false => rows.join(","),
    }
}

#[test]
fn each_restart_refusal_reads_its_part_its_exit_and_the_status_it_hands_over() {
    let target = Target::of(&shard_record(4));
    let holder = holder_of(a_host());
    let mut exits: BTreeMap<String, usize> = BTreeMap::new();
    let mut read: BTreeMap<String, usize> = BTreeMap::new();
    let mut handed: BTreeMap<String, usize> = BTreeMap::new();
    println!(
        "KEY\tn\trow\tdisposition\tkind\tcheck\tnext\tstore\texit\tparks\tended\tcatalog\thanded\thanded-rows"
    );
    let rows = checks();
    for (at, (name, check)) in rows.iter().enumerate() {
        let class = disposition(check);
        let (flip, recovery) = match class {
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
        let part: Recovery = status.recovery(150);
        let exit = restart_exit(&refused);
        let ended = Ended::from(&exit);
        let entry = VolumeEntry {
            recovery: part,
            ..controls::owner()
        };
        let catalog_rows = firing(entry);
        let last = held_status((&holder, shard(), run(2)), &exit, &status, 200);
        let (hands, handed_rows) = match last.and_then(|status| status.entry) {
            Some(entry) => ("status", firing(entry)),
            None => ("none", Vec::new()),
        };
        *exits.entry(exit_name(&exit)).or_default() += 1;
        *read.entry(listed(&catalog_rows)).or_default() += 1;
        *handed
            .entry(format!("{hands} {}", listed(&handed_rows)))
            .or_default() += 1;
        println!(
            "KEY\t{}\t{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{hands}\t{}",
            at + 1,
            kebab(&class),
            label(part.kind),
            label(part.check),
            label(part.next),
            label(part.store),
            exit_name(&exit),
            exit.parks(),
            kebab(&ended),
            listed(&catalog_rows),
            listed(&handed_rows),
        );
    }
    println!("COUNT\trows\t{}", rows.len());
    for (name, count) in &exits {
        println!("COUNT\texit\t{name}\t{count}");
    }
    for (name, count) in &read {
        println!("COUNT\tcatalog\t{name}\t{count}");
    }
    for (name, count) in &handed {
        println!("COUNT\thanded\t{name}\t{count}");
    }
    let count =
        |counts: &BTreeMap<String, usize>, name: &str| counts.get(name).copied().unwrap_or(0);
    assert_eq!(rows.len(), 141);
    let ends = ["held", "retire", "refused", "rerun.records", "deposed"];
    assert_eq!(ends.map(|name| count(&exits, name)), [84, 21, 14, 20, 2]);
    let pages = [
        "hold-device:page:RB-hold-device",
        "hold-recorded-holder:page:RB-hold-device",
        "hold-no-holder:page:RB-hold-no-holder",
        "hold-store:page:RB-hold-store",
        "suffix-only:page:RB-suffix-only",
        "unknown-recovery-write:page:RB-unknown-write",
        "-",
    ];
    assert_eq!(
        pages.map(|name| count(&read, name)),
        [10, 5, 1, 46, 1, 5, 73]
    );
    let hands = [
        "none -",
        "status hold-store:page:RB-hold-store",
        "status unknown-recovery-write:page:RB-unknown-write",
    ];
    assert_eq!(hands.map(|name| count(&handed, name)), [139, 1, 1]);
}
