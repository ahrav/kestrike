//! Each case compares each outcome, in call order, with the row `judge_recorded.json` holds under
//! the case's name and the call's number: a receipt by its digest and members, a refusal by its
//! sentence, a fault by its kind. For a difference between the library's receipt and the recorded
//! one, the case asserts the library's form, then converts the receipt to the recorded form for the
//! comparison; where one side admits a repeat that the other writes `missing`, the case compares
//! the members apart. A `missing` text that agrees with the recorded one through the marker
//! `is unreadable: ` or `is not JSON: ` matches whatever reason follows the marker.

use super::{campaign_id, worst};
use crate::heap::limited;
use crate::hit_gate::statistics::GRANTS;
use crate::hit_gate::test_support::{DIGEST, UNFIT_LIMIT, padded};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Value};
use crate::recovery_packages::KINDS;
use crate::recovery_packages::campaign_support::{
    Campaigns, STANDING, calls_held, campaign_of, manifest, member, member_mut, object_of,
    recorded_text, relaxed, safety, strings, whole,
};
use crate::recovery_packages::filled::{filled, open_filled};
use crate::recovery_packages::repeat_support::{
    REVISION, Run, base, campaign, entry, mappings, object, rewrite, stand_in, string, table,
};
use crate::recovery_packages::test_support::captured;
use crate::text::Text;

fn at<'a>(value: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(value, |value, key| match value {
        Value::Array(items) => &items[key.parse::<usize>().expect("an index")],
        value => member(value, key).unwrap_or_else(|| panic!("the value holds {key}")),
    })
}

fn listed(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| recorded_text(item).to_owned())
            .collect(),
        other => panic!("a list of texts, not {other:?}"),
    }
}

fn reasons(receipt: &Value) -> Vec<String> {
    listed(at(receipt, "reasons"))
}

fn has(receipt: &Value, reason: &str) -> bool {
    reasons(receipt).iter().any(|found| found == reason)
}

fn missing(receipt: &Value, at_repeat: usize) -> String {
    match member(at(receipt, &format!("repeats.{at_repeat}")), "missing") {
        Some(text) => recorded_text(text).to_owned(),
        None => String::new(),
    }
}

fn verdicts(pairs: &[(&str, &str)]) -> String {
    let mut found = crate::json::Object::new();
    for kind in KINDS {
        let verdict = pairs
            .iter()
            .find(|(name, _)| *name == kind)
            .map_or("pass", |(_, verdict)| *verdict);
        found.insert(kind, string(verdict));
    }
    json::line(&Value::Object(found))
}

fn passing() -> String {
    verdicts(&[("containment", "inconclusive")])
}

fn every(verdict: &str) -> String {
    let pairs: Vec<(&str, &str)> = KINDS.iter().map(|kind| (*kind, verdict)).collect();
    verdicts(&pairs)
}

fn verdicts_of(receipt: &Value) -> String {
    json::line(at(receipt, "verdicts"))
}

fn uncredited(receipt: &Value, verdict: &str) {
    assert_eq!(*at(receipt, "credited"), Value::Bool(false));
    assert_eq!(recorded_text(at(receipt, "verdict")), verdict);
}

fn run(package: &'static str, document: &Value) -> Run {
    let mut run = Run::new(package);
    run.document = Some(document.clone());
    run
}

fn lined(package: &'static str, document: &Value, lines: &[(&'static str, String)]) -> Run {
    let mut built = run(package, document);
    for (name, detail) in lines {
        built.line(name, detail.clone());
    }
    built
}

fn with_fields(package: &str, runs: Vec<Value>, fields: &[(&str, Value)]) -> Value {
    let mut campaign = campaign_of(package, runs);
    for (key, value) in fields {
        campaign.insert(*key, value.clone());
    }
    Value::Object(campaign)
}

fn roster(document: &Value) -> Vec<String> {
    listed(at(document, "packages.interface.stop"))
}

#[test]
fn a_complete_campaign_passes_four_verdicts_and_containment_waits_on_its_restoration_record() {
    let mut c = Campaigns::new(
        "a_complete_campaign_passes_four_verdicts_and_containment_waits_on_its_restoration_record",
    );
    for (name, class) in [("CR-1", "controller-reset"), ("PK-1", "process-kill")] {
        let document = filled();
        let runs = (1..=2)
            .map(|repeat| c.run(repeat, &run(name, &document)))
            .collect();
        let receipt = c.judge(name, runs, &document);
        assert!(reasons(&receipt).is_empty(), "{name}");
        let open: Vec<String> = open_filled(name).iter().map(ToString::to_string).collect();
        assert_eq!(listed(at(&receipt, "open")), open, "{name}");
        assert_eq!(verdicts_of(&receipt), passing(), "{name}");
        uncredited(&receipt, "inconclusive");
        let m = |key: &str| at(&receipt, &format!("repeats.0.measurements.{key}")).clone();
        let counts: Vec<Value> = [
            "served",
            "eligible",
            "bytes",
            "eligible_bytes",
            "unaffected_bytes",
            "affected_bytes",
            "first_hit_us",
        ]
        .iter()
        .map(|key| m(key))
        .collect();
        let expected: Vec<Value> = [23, 23, 1012, 1012, 1012, 0, 1].map(whole).to_vec();
        assert_eq!(counts, expected, "{name}");
        let Value::Object(residuals) = m("residuals") else {
            panic!("the residuals are an object");
        };
        assert_eq!(residuals.len(), 7);
        assert!(
            residuals.iter().all(|(_, value)| *value == whole(0)),
            "{name}"
        );
        let retirement = object([("retired-bytes", whole(4100)), ("waste", whole(257_032))]);
        assert_eq!(json::line(&m("retirement")), json::line(&retirement));
        let persisted = object([
            ("checkpoint", string(&captured())),
            ("slot", whole(0)),
            ("session", whole(0x3_0000_0002)),
            ("capture", whole(9)),
            ("units", whole(3)),
            ("entries", whole(24)),
            ("installed", whole(23)),
            ("omitted", whole(1)),
        ]);
        assert_eq!(json::line(&m("persisted")), json::line(&persisted));
        assert_eq!(
            (m("authority"), m("coverage")),
            (string("restart"), string("fenced"))
        );
        assert_eq!(
            (m("session"), m("checkpoint_session")),
            (whole(0x3_0000_0003), whole(0x3_0000_0002))
        );
        assert_eq!(*at(&receipt, "class"), string(class));
        assert_eq!(*at(&receipt, "recovery"), string("same-host-restart"));
        let package = at(&document, &format!("packages.packages.{name}"));
        assert_eq!(at(&receipt, "persistence"), at(package, "persistence"));
        assert_eq!(at(&receipt, "authority"), at(package, "authority"));
        assert_eq!(*at(&receipt, "identity.row"), string("x86_64-nitro-ebs"));
        let Value::Object(artifacts) = at(&receipt, "repeats.0.artifacts") else {
            panic!("the artifacts are an object");
        };
        let kinds: Vec<&Text> = artifacts.iter().map(|(key, _)| key).collect();
        assert_eq!(kinds, [&Text::from("stdout"), &Text::from("stderr")]);
        assert_eq!(
            at(&receipt, "repeats.0.artifacts.stdout"),
            at(&receipt, "repeats.1.artifacts.stdout"),
            "honest repeats print the same libtest stdout and share no evidence by it"
        );
        assert!(member(at(&receipt, "excluded"), "host-failure").is_some());
    }
    let first = c.run(1, &Run::new("PK-1"));
    let receipt = c.judge("PK-1", vec![first], &manifest());
    assert_eq!(
        at(&receipt, "unrun"),
        at(&manifest(), "packages.packages.PK-1.unrun")
    );
    c.finished();
}

#[test]
fn the_committed_owner_inputs_leave_a_passing_campaign_inconclusive() {
    let mut c = Campaigns::new("the_committed_owner_inputs_leave_a_passing_campaign_inconclusive");
    let first = c.run(1, &Run::new("CR-1"));
    let receipt = c.judge("CR-1", vec![first], &manifest());
    uncredited(&receipt, "inconclusive");
    assert_eq!(verdicts_of(&receipt), passing());
    let open = listed(at(&receipt, "open"));
    let mut items: Vec<String> = [
        "the package interface declares no repeat count",
        "package CR-1 declares no injection authority",
    ]
    .map(String::from)
    .to_vec();
    items.extend(open_filled("CR-1").iter().map(ToString::to_string));
    for item in items {
        assert!(open.contains(&item), "{item}");
    }
    c.finished();
}

#[test]
fn each_open_item_alone_keeps_a_passing_campaign_uncredited() {
    let mut c = Campaigns::new("each_open_item_alone_keeps_a_passing_campaign_uncredited");
    let cases: [(&str, &str, &str, Value); 3] = [
        (
            "no repeat count",
            "packages.interface",
            "the package interface declares no repeat count",
            object([("repeats", Value::Null)]),
        ),
        (
            "no legs",
            "packages.interface",
            "the package interface declares no qualified authority and coverage legs, so a repeat \
             recovered under a fixture authority and harness-built coverage earns no credit",
            object([("legs", Value::Null)]),
        ),
        (
            "no injection authority",
            "packages.packages.CR-1",
            "package CR-1 declares no injection authority",
            object([("authority", Value::Null)]),
        ),
    ];
    for (what, path, item, change) in cases {
        let mut document = filled();
        let target = path
            .split('.')
            .fold(&mut document, |value, key| member_mut(value, key));
        let Value::Object(change) = change else {
            unreachable!("object builds an object");
        };
        for (key, value) in change.iter() {
            object_of(target).insert(key.clone(), value.clone());
        }
        let runs = (1..=2)
            .map(|repeat| c.run(repeat, &run("CR-1", &document)))
            .collect();
        let receipt = c.judge("CR-1", runs, &document);
        assert!(reasons(&receipt).is_empty(), "{what}");
        let mut open = listed(at(&receipt, "open"));
        open.sort();
        let mut expected: Vec<String> = open_filled("CR-1")
            .iter()
            .map(ToString::to_string)
            .collect();
        expected.push(item.to_owned());
        expected.sort();
        assert_eq!(open, expected, "{what}");
        assert_eq!(verdicts_of(&receipt), passing(), "{what}");
        uncredited(&receipt, "inconclusive");
    }
    c.finished();
}

fn retained() -> String {
    base("retained")
}

fn injection() -> String {
    base("controller-reset")
}

type Broken = (
    &'static str,
    &'static str,
    &'static str,
    Vec<(&'static str, String)>,
);

#[test]
fn each_broken_rule_fails_its_own_verdict_by_name() {
    let mut c = Campaigns::new("each_broken_rule_fails_its_own_verdict_by_name");
    let persisted_with = |tail: &str| format!("{} {tail}", captured());
    let cases: Vec<Broken> = vec![
        (
            "correct misses",
            "retention",
            "fail RetainedSetServed",
            vec![(
                "retained",
                retained().replace("S 23/23 bytes 1012", "S 0/23 bytes 0"),
            )],
        ),
        (
            "one member short",
            "retention",
            "fail RetainedSetServed",
            vec![(
                "retained",
                retained().replace("S 23/23 bytes 1012", "S 22/23 bytes 968"),
            )],
        ),
        (
            "an empty S",
            "retention",
            "fail RetainedSetServed",
            vec![
                (
                    "retained",
                    retained()
                        .replace("S 23/23 bytes 1012", "S 0/0 bytes 0")
                        .replace(
                            "eligible-bytes 1012 unaffected-bytes 1012",
                            "eligible-bytes 0 unaffected-bytes 0",
                        )
                        .replace("omitted 1 installed 23", "omitted 24 installed 0"),
                ),
                ("persisted", persisted_with("installed 0 omitted 24")),
            ],
        ),
        (
            "bytes off the unaffected bytes",
            "retention",
            "fail UnaffectedBytesServed",
            vec![(
                "retained",
                retained().replace("bytes 1012 wrong", "bytes 1000 wrong"),
            )],
        ),
        (
            "an affected share that breaks the sum",
            "retention",
            "fail UnaffectedBytesServed",
            vec![(
                "retained",
                retained().replace("affected-bytes 0", "affected-bytes 4"),
            )],
        ),
        (
            "a load that installed the covered entry it missed",
            "retention",
            "fail LoadCounts",
            vec![("persisted", persisted_with("installed 24 omitted 0"))],
        ),
        (
            "a load short of S on both lines",
            "retention",
            "fail LoadCounts",
            vec![
                (
                    "retained",
                    retained().replace("omitted 1 installed 23", "omitted 2 installed 22"),
                ),
                ("persisted", persisted_with("installed 22 omitted 2")),
            ],
        ),
        (
            "a load omitting past the captured entries",
            "retention",
            "fail LoadCounts",
            vec![
                (
                    "retained",
                    retained().replace("omitted 1 installed 23", "omitted 2 installed 23"),
                ),
                ("persisted", persisted_with("installed 23 omitted 2")),
            ],
        ),
        (
            "lines that disagree on the omitted entries",
            "retention",
            "fail LoadCounts",
            vec![("persisted", persisted_with("installed 23 omitted 0"))],
        ),
        (
            "a wrong read",
            "safety",
            "fail ExactBytes",
            vec![("retained", retained().replace("wrong 0", "wrong 1"))],
        ),
        (
            "an overlapping fill",
            "safety",
            "fail DisjointAllocation",
            vec![(
                "retained",
                retained().replace("overlapping 0", "overlapping 1"),
            )],
        ),
        (
            "no first warm hit",
            "progress",
            "fail FirstWarmHit",
            vec![(
                "retained",
                retained().replace("first-hit-us 1 ", "first-hit-us none "),
            )],
        ),
        (
            "no fill at Live",
            "progress",
            "fail FillAtLive",
            vec![("retained", retained().replace("reserved 41", "reserved 0"))],
        ),
        (
            "a held fill",
            "residuals",
            "fail ResidualsZero",
            vec![(
                "residual",
                base("residual").replace("filling +0", "filling +1"),
            )],
        ),
        (
            "a quarantined slot",
            "residuals",
            "fail ResidualsZero",
            vec![(
                "residual",
                base("residual").replace("quarantined +0", "quarantined +1"),
            )],
        ),
        (
            "a slot below its account",
            "residuals",
            "fail ResidualsZero",
            vec![(
                "residual",
                base("residual").replace("resident-slots +0", "resident-slots -1"),
            )],
        ),
        (
            "an enabled controller",
            "containment",
            "fail InjectionObserved",
            vec![(
                "controller-reset",
                injection().replace("cc 0x460000", "cc 0x460001"),
            )],
        ),
        (
            "a ready controller",
            "containment",
            "fail InjectionObserved",
            vec![(
                "controller-reset",
                injection().replace("csts 0x0", "csts 0x1"),
            )],
        ),
        (
            "another checkpoint persisted",
            "containment",
            "fail PersistenceWitnessed",
            vec![(
                "persisted",
                base("persisted").replace("capture 9", "capture 8"),
            )],
        ),
    ];
    for (what, kind, verdict, lines) in cases {
        let document = relaxed();
        let first = c.run(1, &lined("CR-1", &document, &lines));
        let receipt = c.judge("CR-1", vec![first], &document);
        assert_eq!(
            recorded_text(at(&receipt, &format!("verdicts.{kind}"))),
            verdict,
            "{what}"
        );
        let others = [(kind, verdict), ("containment", "inconclusive")];
        assert_eq!(verdicts_of(&receipt), verdicts(&others), "{what}");
        uncredited(&receipt, "fail");
    }
    let document = relaxed();
    let sigterm = base("process-kill").replace("signal 9", "signal 15");
    let killed = c.run(1, &lined("PK-1", &document, &[("process-kill", sigterm)]));
    let receipt = c.judge("PK-1", vec![killed], &document);
    assert_eq!(
        *at(&receipt, "verdicts.containment"),
        string("fail InjectionObserved"),
        "a SIGTERM is no process kill"
    );
    let retired = base("residual").replace("retired-bytes 4100", "retired-bytes 7");
    let first = c.run(1, &lined("CR-1", &document, &[("residual", retired)]));
    let receipt = c.judge("CR-1", vec![first], &document);
    assert_eq!(
        *at(&receipt, "verdicts.residuals"),
        string("pass"),
        "the retirement counts are recorded and not judged"
    );
    c.finished();
}

#[test]
fn a_served_covered_object_fails_safety_and_leaves_retention_passing() {
    let mut c = Campaigns::new("a_served_covered_object_fails_safety_and_leaves_retention_passing");
    let document = filled();
    let lines = [
        (
            "retained",
            retained().replace(
                "omitted 1 installed 23 covered-miss true",
                "omitted 0 installed 24 covered-miss false",
            ),
        ),
        (
            "persisted",
            format!("{} installed 24 omitted 0", captured()),
        ),
    ];
    let first = c.run(1, &lined("CR-1", &document, &lines));
    let receipt = c.judge("CR-1", vec![first], &document);
    let expected = verdicts(&[
        ("containment", "inconclusive"),
        ("safety", "fail CoveredObjectMisses"),
    ]);
    assert_eq!(verdicts_of(&receipt), expected);
    c.finished();
}

#[test]
fn each_condition_of_the_load_counts_fails_alone() {
    let mut c = Campaigns::new("new/each_condition_of_the_load_counts_fails_alone");
    let document = relaxed();
    let more = captured().replace("entries 24", "entries 25");
    let rows = [
        vec![
            (
                "retained",
                retained().replace("omitted 1 installed 23", "omitted 0 installed 24"),
            ),
            (
                "persisted",
                format!("{} installed 24 omitted 0", captured()),
            ),
        ],
        vec![(
            "persisted",
            format!("{} installed 22 omitted 1", captured()),
        )],
        vec![
            (
                "retained",
                retained().replace("omitted 1 installed 23", "omitted 2 installed 23"),
            ),
            ("persisted", format!("{more} installed 23 omitted 2")),
            (
                "controller-reset",
                injection().replace("entries 24", "entries 25"),
            ),
        ],
    ];
    for lines in rows {
        let first = c.run(1, &lined("CR-1", &document, &lines));
        let receipt = c.judge("CR-1", vec![first], &document);
        let others = [
            ("retention", "fail LoadCounts"),
            ("containment", "inconclusive"),
        ];
        assert_eq!(verdicts_of(&receipt), verdicts(&others), "{lines:?}");
        uncredited(&receipt, "fail");
    }
    c.finished();
}

#[test]
fn an_unmeasured_byte_split_leaves_retention_inconclusive_unless_a_member_missed() {
    let mut c = Campaigns::new(
        "an_unmeasured_byte_split_leaves_retention_inconclusive_unless_a_member_missed",
    );
    let document = relaxed();
    let unmeasured = retained().replace(
        "unaffected-bytes 1012 affected-bytes 0 damaged-units 0",
        "unaffected-bytes unmeasured affected-bytes unmeasured damaged-units 1",
    );
    let first = c.run(
        1,
        &lined("CR-1", &document, &[("retained", unmeasured.clone())]),
    );
    let receipt = c.judge("CR-1", vec![first], &document);
    let expected = verdicts(&[
        ("containment", "inconclusive"),
        ("retention", "inconclusive"),
    ]);
    assert_eq!(verdicts_of(&receipt), expected);
    assert_eq!(
        *at(&receipt, "repeats.0.measurements.affected_bytes"),
        Value::Null
    );
    let short = unmeasured.replace("S 23/23 bytes 1012", "S 22/23 bytes 968");
    let first = c.run(1, &lined("CR-1", &document, &[("retained", short)]));
    let receipt = c.judge("CR-1", vec![first], &document);
    assert_eq!(
        *at(&receipt, "verdicts.retention"),
        string("fail RetainedSetServed")
    );
    let half = retained().replace(" affected-bytes 0 ", " affected-bytes unmeasured ");
    let first = c.run(1, &lined("CR-1", &document, &[("retained", half)]));
    let receipt = c.judge("CR-1", vec![first], &document);
    assert!(missing(&receipt, 0).contains("measures one of its unaffected and affected bytes"));
    c.finished();
}

fn ordered(document: &Value, order: [&'static str; 4]) -> Run {
    let mut built = run("CR-1", document);
    built.order = Some(order.to_vec());
    built
}

#[test]
fn the_persistence_witness_must_follow_its_injection_in_the_raw_artifact() {
    let mut c =
        Campaigns::new("the_persistence_witness_must_follow_its_injection_in_the_raw_artifact");
    let document = filled();
    let order = ["persisted", "controller-reset", "retained", "residual"];
    let first = c.run(1, &ordered(&document, order));
    let receipt = c.judge("CR-1", vec![first], &document);
    assert_eq!(
        *at(&receipt, "verdicts.containment"),
        string("fail PersistenceWitnessed")
    );
    c.finished();
}

#[test]
fn the_residual_inventory_must_follow_its_injection_in_the_raw_artifact() {
    let mut c =
        Campaigns::new("the_residual_inventory_must_follow_its_injection_in_the_raw_artifact");
    let document = filled();
    let order = ["residual", "controller-reset", "persisted", "retained"];
    let first = c.run(1, &ordered(&document, order));
    let receipt = c.judge("CR-1", vec![first], &document);
    let expected = verdicts(&[
        ("containment", "inconclusive"),
        ("residuals", "fail ResidualsAfterTheInjection"),
    ]);
    assert_eq!(verdicts_of(&receipt), expected);
    let mut held = ordered(&document, order);
    held.line(
        "residual",
        base("residual").replace("filling +0", "filling +1"),
    );
    let first = c.run(1, &held);
    let receipt = c.judge("CR-1", vec![first], &document);
    assert_eq!(
        *at(&receipt, "verdicts.residuals"),
        string("fail ResidualsZero"),
        "a nonzero residual is named first"
    );
    c.finished();
}

#[test]
fn a_restoration_other_than_the_declared_one_fails_containment() {
    let mut c = Campaigns::new("a_restoration_other_than_the_declared_one_fails_containment");
    let document = filled();
    let mut built = run("CR-1", &document);
    built.edit = Some(|section| entry(section).insert("restoration", string("none")));
    let first = c.run(1, &built);
    let receipt = c.judge("CR-1", vec![first], &document);
    assert_eq!(
        *at(&receipt, "verdicts.containment"),
        string("fail RestorationDeclared")
    );
    c.finished();
}

fn tabled(c: &mut Campaigns, rows: &[super::super::repeat_support::Row]) -> Vec<Value> {
    let document = filled();
    rows.iter()
        .map(|row| {
            let mut built = Run::new(row.package);
            (row.build)(&mut built);
            built.document = Some(document.clone());
            let (first, written) = c.write(1, &built);
            (row.after)(&written);
            let receipt = c.judge(row.package, vec![first], &document);
            assert!(!missing(&receipt, 0).is_empty(), "{}", row.name);
            receipt
        })
        .collect()
}

#[test]
fn a_repeat_without_its_lines_or_artifacts_or_binding_is_missing() {
    let mut c = Campaigns::new("a_repeat_without_its_lines_or_artifacts_or_binding_is_missing");
    let rows = table();
    for receipt in tabled(&mut c, &rows[..22]) {
        assert_eq!(verdicts_of(&receipt), every("inconclusive"));
        assert!(has(
            &receipt,
            "repeat 1 is missing evidence and the campaign records no stop at it"
        ));
        assert_eq!(*at(&receipt, "verdict"), string("inconclusive"));
    }
    c.finished();
}

#[test]
fn each_binding_over_the_lane_refuses_or_fails_alone_by_name() {
    let mut c = Campaigns::new("each_binding_over_the_lane_refuses_or_fails_alone_by_name");
    let retention: [(&str, Vec<(&'static str, String)>); 3] = [
        (
            "another checkpoint session",
            vec![(
                "retained",
                retained().replace(
                    "over checkpoint session 0x300000002",
                    "over checkpoint session 0x300000001",
                ),
            )],
        ),
        (
            "a recovered session not above the checkpoint's",
            vec![(
                "retained",
                retained().replace("session 0x300000003 over", "session 0x300000002 over"),
            )],
        ),
        (
            "a capture of other than S and the covered entry",
            vec![
                (
                    "retained",
                    retained().replace("omitted 1 installed 23", "omitted 2 installed 23"),
                ),
                (
                    "persisted",
                    base("persisted").replace(
                        "entries 24 installed 23 omitted 1",
                        "entries 25 installed 23 omitted 2",
                    ),
                ),
                (
                    "controller-reset",
                    injection().replace("entries 24", "entries 25"),
                ),
            ],
        ),
    ];
    for (what, lines) in retention {
        let document = filled();
        let first = c.run(1, &lined("CR-1", &document, &lines));
        let receipt = c.judge("CR-1", vec![first], &document);
        let verdict = recorded_text(at(&receipt, "verdicts.retention"));
        assert!(verdict.starts_with("fail "), "{what}: {verdict}");
    }
    let document = filled();
    let order = ["retained", "controller-reset", "persisted", "residual"];
    let first = c.run(1, &ordered(&document, order));
    let receipt = c.judge("CR-1", vec![first], &document);
    assert_eq!(
        *at(&receipt, "verdicts.retention"),
        string("fail RecoveredFromTheCheckpoint"),
        "the retained line precedes the injection"
    );
    let damaged = retained().replace("damaged-units 0", "damaged-units 1");
    let first = c.run(1, &lined("CR-1", &document, &[("retained", damaged)]));
    let receipt = c.judge("CR-1", vec![first], &document);
    assert_eq!(*at(&receipt, "verdicts.retention"), string("inconclusive"));
    let rows = table();
    assert_eq!(rows.len(), 40);
    tabled(&mut c, &rows[22..]);
    c.finished();
}

fn stop(repeat: u64, reason: &str) -> Value {
    object([("repeat", whole(repeat)), ("reason", string(reason))])
}

fn stopped(runs: Vec<Value>, at_stop: Value) -> Value {
    with_fields("CR-1", runs, &[("stopped", at_stop)])
}

#[test]
fn the_stop_roster_and_repeat_isolation_bind_the_runs() {
    let mut c = Campaigns::new("the_stop_roster_and_repeat_isolation_bind_the_runs");
    let document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let second = c.run(2, &run("CR-1", &document));
    let roster = roster(&document);
    let mut refused = run("CR-1", &document);
    refused.credited = false;
    let failed = c.run(2, &refused);
    let campaign = stopped(vec![first.clone(), failed.clone()], stop(2, &roster[0]));
    let receipt = c.judged(&document, &campaign);
    assert_eq!(
        reasons(&receipt),
        [format!("the campaign stopped at repeat 2: {}", roster[0])],
        "a stop at the missing repeat is the roster's, and a stopped campaign credits nothing"
    );
    assert_eq!(*at(&receipt, "verdict"), string("inconclusive"));
    let early = c.judged(
        &document,
        &stopped(vec![first.clone()], stop(1, &roster[1])),
    );
    assert!(has(
        &early,
        "the campaign ran 1 repeats, not the declared 2"
    ));
    assert_eq!(verdicts_of(&early), passing());
    assert_eq!(
        *at(&early, "credited"),
        Value::Bool(false),
        "a campaign stopped after a passing repeat is short of its repeats"
    );
    let late = c.judged(
        &document,
        &stopped(vec![first.clone(), second.clone()], stop(1, &roster[0])),
    );
    assert!(has(&late, "the campaign stopped at repeat 1 and ran 2"));
    let tired = c.judged(
        &document,
        &stopped(vec![first.clone(), failed], stop(2, "tired")),
    );
    assert!(has(
        &tired,
        "the stop reason 'tired' is not on the stop roster"
    ));
    let short = c.judge("CR-1", vec![first.clone()], &document);
    assert!(has(
        &short,
        "the campaign ran 1 repeats, not the declared 2"
    ));
    let swapped = c.judge("CR-1", vec![second.clone(), first.clone()], &document);
    assert!(has(
        &swapped,
        "the runs are repeats [2, 1], not 1 to 2 in order, each once"
    ));
    let mut copied = first.clone();
    object_of(&mut copied).insert("repeat", whole(2));
    let shared = c.judge("CR-1", vec![first.clone(), copied], &document);
    assert!(
        missing(&shared, 1).contains("ran in episode"),
        "a copied receipt names its first repeat's episode, so it is never a second repeat"
    );
    let honest = c.judge("CR-1", vec![first.clone(), second], &document);
    assert!(
        reasons(&honest).is_empty(),
        "two honest repeats can share their libtest stdout and nothing else"
    );
    let twice = c.judge("CR-1", vec![first.clone(), first], &document);
    assert!(has(
        &twice,
        "the runs are repeats [1, 1], not 1 to 2 in order, each once"
    ));
    assert!(has(
        &twice,
        "repeat 1 shares a receipt or raw stderr artifact with an earlier repeat"
    ));
    c.finished();
}

const ANOTHER_BUILD: &str = "repeat 2 ran on another platform row, toolchain, dependency set or build \
                             environment than the campaign's first admitted repeat";

fn edited(document: &Value, edit: fn(&mut crate::json::Object)) -> Run {
    let mut built = run("CR-1", document);
    built.edit = Some(edit);
    built
}

#[test]
fn admitted_repeats_share_one_build_identity_and_the_declared_legs() {
    let mut c = Campaigns::new("admitted_repeats_share_one_build_identity_and_the_declared_legs");
    let mut document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let other = c.run(
        2,
        &edited(&document, |section| {
            section.insert(
                "toolchain",
                object([("rustc", string("2")), ("cargo", string("2"))]),
            );
        }),
    );
    let receipt = c.judge("CR-1", vec![first.clone(), other], &document);
    assert!(has(&receipt, ANOTHER_BUILD));
    let row = c.run(
        2,
        &edited(&document, |section| {
            section.insert(
                "platform",
                object([("row", string("aarch64-r8gb-4xlarge-ebs"))]),
            );
        }),
    );
    let receipt = c.judge("CR-1", vec![first, row], &document);
    assert!(!reasons(&receipt).is_empty());
    let legs = object([
        ("authority", string("restart")),
        ("coverage", string("fenced")),
    ]);
    object_of(member_mut(
        member_mut(&mut document, "packages"),
        "interface",
    ))
    .insert("legs", legs);
    let fixture_legs = retained().replace(
        "authority restart coverage fenced",
        "authority fixture coverage harness",
    );
    let runs = (1..=2)
        .map(|repeat| {
            c.run(
                repeat,
                &lined("CR-1", &document, &[("retained", fixture_legs.clone())]),
            )
        })
        .collect();
    let receipt = c.judge("CR-1", runs, &document);
    assert!(has(
        &receipt,
        "repeat 1 recovered under authority fixture and coverage harness, not the declared legs \
         restart and fenced"
    ));
    assert_eq!(*at(&receipt, "credited"), Value::Bool(false));
    let runs: Vec<Value> = (1..=2)
        .map(|repeat| c.run(repeat, &run("CR-1", &document)))
        .collect();
    let receipt = c.judge("CR-1", runs.clone(), &document);
    assert!(reasons(&receipt).is_empty());
    let edits: [fn(&mut crate::json::Object); 2] = [
        |section| section.insert("dependencies", strings(&["b 2"])),
        |section| section.insert("build_environment", object([("OPT", string("3"))])),
    ];
    for edit in edits {
        let other = c.run(2, &edited(&document, edit));
        let receipt = c.judge("CR-1", vec![runs[0].clone(), other], &document);
        assert!(has(&receipt, ANOTHER_BUILD));
    }
    c.finished();
}

#[test]
fn the_package_verdict_is_the_worst_over_its_repeats() {
    let mut c = Campaigns::new("the_package_verdict_is_the_worst_over_its_repeats");
    let document = filled();
    let broken = base("residual").replace("filling +0", "filling +1");
    let all_inconclusive = every("inconclusive");
    let failed_residuals = verdicts(&[
        ("containment", "inconclusive"),
        ("residuals", "fail ResidualsZero"),
    ]);
    let inconclusive_but_residuals = verdicts(&[
        ("safety", "inconclusive"),
        ("containment", "inconclusive"),
        ("retention", "inconclusive"),
        ("progress", "inconclusive"),
        ("residuals", "fail ResidualsZero"),
    ]);
    let cases: [(&str, [&str; 2], bool, &String, &str); 4] = [
        (
            "fail then pass",
            ["broken", "pass"],
            false,
            &failed_residuals,
            "fail",
        ),
        (
            "pass then fail",
            ["pass", "broken"],
            false,
            &failed_residuals,
            "fail",
        ),
        (
            "pass then missing",
            ["pass", "missing"],
            true,
            &all_inconclusive,
            "inconclusive",
        ),
        (
            "fail then missing",
            ["broken", "missing"],
            true,
            &inconclusive_but_residuals,
            "fail",
        ),
    ];
    for (what, makes, with_stop, expected, verdict) in cases {
        let runs = makes
            .iter()
            .zip(1_u64..)
            .map(|(make, repeat)| {
                let mut built = run("CR-1", &document);
                match *make {
                    "broken" => built.line("residual", broken.clone()),
                    "missing" => built.credited = false,
                    _ => {}
                }
                c.run(repeat, &built)
            })
            .collect();
        let campaign = if with_stop {
            stopped(runs, stop(2, "a repeat the lane leaves uncredited"))
        } else {
            Value::Object(campaign_of("CR-1", runs))
        };
        let receipt = c.judged(&document, &campaign);
        assert_eq!(verdicts_of(&receipt), *expected, "{what}");
        uncredited(&receipt, verdict);
    }
    let worst_of = |values: &[&str]| {
        worst(
            &values
                .iter()
                .map(|value| Text::from(*value))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(worst_of(&["pass", "unscored"]), "inconclusive");
    assert_eq!(worst_of(&[]), "inconclusive");
    assert_eq!(worst_of(&["fail B", "inconclusive", "fail A"]), "fail A");
    c.finished();
}

#[test]
fn the_campaign_identity_and_safety_manifest_gate_credit() {
    let mut c = Campaigns::new("the_campaign_identity_and_safety_manifest_gate_credit");
    let document = filled();
    let runs: Vec<Value> = (1..=2)
        .map(|repeat| c.run(repeat, &run("CR-1", &document)))
        .collect();
    let judged = |c: &mut Campaigns, fields: &[(&str, Value)]| {
        c.judged(&document, &with_fields("CR-1", runs.clone(), fields))
    };
    let receipt = judged(&mut c, &[("campaign", string("package-0"))]);
    assert!(has(
        &receipt,
        &format!(
            "the campaign id is not {}, the one campaign of this manifest, package and revision",
            campaign("CR-1")
        )
    ));
    let gaps = judged(&mut c, &[("safety", safety("CR-1", &["i-1"]))]);
    assert!(has(
        &gaps,
        "the admitted runs bind ['vol-1'], which the safety manifest lists neither as creates nor \
         as standing"
    ));
    assert_eq!(*at(&gaps, "credited"), Value::Bool(false));
    let with_member = |key: &str, value: Value| {
        let mut manifest = safety("CR-1", &STANDING);
        object_of(&mut manifest).insert(key, value);
        manifest
    };
    let residue = judged(
        &mut c,
        &[("safety", with_member("residue", strings(&["vol-9"])))],
    );
    assert!(has(&residue, "residue verification found ['vol-9']"));
    let touched = judged(
        &mut c,
        &[("safety", with_member("preexisting", strings(&["vol-1"])))],
    );
    assert!(
        reasons(&touched)
            .iter()
            .any(|reason| reason.contains("touched preexisting resources ['vol-1']"))
    );
    let none = judged(&mut c, &[("safety", Value::Null)]);
    assert!(has(&none, "the campaign records no safety manifest"));
    c.finished();
}

#[test]
fn malformed_campaigns_are_refused() {
    let mut c = Campaigns::new("malformed_campaigns_are_refused");
    let absent = object([("repeat", whole(1)), ("receipt", string("absent"))]);
    let directory = c.directory();
    let many: Vec<Value> = (1..=65)
        .map(|repeat| {
            object([
                ("repeat", whole(repeat)),
                ("receipt", string(&format!("{directory}/absent-{repeat}"))),
            ])
        })
        .collect();
    let rows: [(&str, &str, Value); 9] = [
        ("an undeclared package", "package", string("HF-1")),
        ("a list package", "package", strings(&["CR-1"])),
        ("a short revision", "revision", string("abc")),
        (
            "a run without its receipt",
            "runs",
            Value::Array(vec![object([("repeat", whole(1))])]),
        ),
        (
            "a repeat zero",
            "runs",
            Value::Array(vec![object([
                ("repeat", whole(0)),
                ("receipt", string("absent")),
            ])]),
        ),
        (
            "a repeat past 64",
            "runs",
            Value::Array(vec![object([
                ("repeat", whole(65)),
                ("receipt", string("absent")),
            ])]),
        ),
        (
            "more runs than any repeat count",
            "runs",
            Value::Array(many),
        ),
        ("an unknown key", "retries", whole(1)),
        (
            "a malformed stop",
            "stopped",
            object([("repeat", whole(1))]),
        ),
    ];
    for (what, key, value) in rows {
        let mut campaign = object([
            ("campaign", string("x")),
            ("package", string("CR-1")),
            ("revision", string(REVISION)),
            ("runs", Value::Array(vec![absent.clone()])),
        ]);
        object_of(&mut campaign).insert(key, value);
        let refusal = c.refused(&manifest(), &campaign);
        assert!(!refusal.to_string().is_empty(), "{what}");
    }
    c.finished();
}

fn fielded(package: &str, fields: &[(&str, Value)]) -> Value {
    let known = ["CR-1", "PK-1"].contains(&package);
    let mut campaign = campaign_of(if known { package } else { "CR-1" }, Vec::new());
    campaign.insert("package", string(package));
    if !known {
        campaign.insert("campaign", string("package-0"));
    }
    for (key, value) in fields {
        campaign.insert(*key, value.clone());
    }
    Value::Object(campaign)
}

fn shaped(fields: &[(&str, Value)]) -> Value {
    fielded("CR-1", fields)
}

fn refused_beside(name: &str, document: &Value, bad: &Value, good: &Value) {
    let mut c = Campaigns::new(&format!("new/{name}"));
    let refusal = c.agreed(document, bad).expect_err(name);
    assert_eq!(refusal.kind(), crate::hit_gate::Kind::Refused, "{name}");
    c.agreed(document, good)
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    c.finished();
}

#[test]
fn a_campaign_that_is_no_object_is_refused_beside_one_that_is() {
    let names = strings(&["campaign", "package"]);
    refused_beside(
        "a_campaign_that_is_a_list",
        &manifest(),
        &names,
        &shaped(&[]),
    );
    refused_beside(
        "a_campaign_that_is_a_text",
        &manifest(),
        &string("campaign"),
        &shaped(&[]),
    );
}

#[test]
fn an_id_or_runs_of_another_kind_is_refused_beside_a_text_and_a_list() {
    let id = shaped(&[("campaign", whole(5))]);
    refused_beside("an_id_that_is_no_text", &manifest(), &id, &shaped(&[]));
    let runs = shaped(&[("runs", object([]))]);
    refused_beside("runs_that_are_no_array", &manifest(), &runs, &shaped(&[]));
}

#[test]
fn a_campaign_without_a_lower_case_revision_is_refused() {
    let Value::Object(mut bare) = shaped(&[]) else {
        unreachable!("a campaign is an object");
    };
    bare.remove("revision");
    refused_beside(
        "no_revision",
        &manifest(),
        &Value::Object(bare),
        &shaped(&[]),
    );
    let capitals = shaped(&[("revision", string(&"C".repeat(40)))]);
    refused_beside(
        "a_revision_in_capitals",
        &manifest(),
        &capitals,
        &shaped(&[]),
    );
}

fn run_rows(name: &str, bad: fn(&Value) -> Value) {
    let mut c = Campaigns::new(&format!("new/{name}"));
    let first = c.run(1, &Run::new("CR-1"));
    let refusal = c.agreed(
        &manifest(),
        &shaped(&[("runs", Value::Array(vec![bad(&first)]))]),
    );
    assert_eq!(
        refusal.expect_err(name).kind(),
        crate::hit_gate::Kind::Refused,
        "{name}"
    );
    c.agreed(&manifest(), &shaped(&[("runs", Value::Array(vec![first]))]))
        .unwrap_or_else(|refusal| panic!("{name}: {refusal}"));
    c.finished();
}

fn changed(run: &Value, key: &str, value: Value) -> Value {
    let mut run = run.clone();
    object_of(&mut run).insert(key, value);
    run
}

#[test]
fn a_run_off_its_shape_is_refused_beside_the_run_it_changes() {
    run_rows("a_receipt_that_is_no_text", |run| {
        changed(run, "receipt", whole(5))
    });
    run_rows("a_boolean_repeat", |run| {
        changed(run, "repeat", Value::Bool(true))
    });
    run_rows("a_float_repeat", |run| {
        changed(run, "repeat", Value::Float(1.0))
    });
    run_rows("a_run_with_a_third_key", |run| {
        changed(run, "note", whole(1))
    });
    run_rows("a_run_that_is_a_list_of_its_key_names", |_| {
        strings(&["repeat", "receipt"])
    });
    run_rows("a_run_that_is_a_text", |_| string("repeat"));
}

fn stop_rows(name: &str, bad: Value, good: Option<Value>) -> (Value, Value) {
    let mut c = Campaigns::new(&format!("new/{name}"));
    let first = c.run(1, &Run::new("CR-1"));
    let good = good.unwrap_or_else(|| stop(1, &roster(&manifest())[0]));
    let with = |at_stop: Value| {
        shaped(&[
            ("runs", Value::Array(vec![first.clone()])),
            ("stopped", at_stop),
        ])
    };
    let bad = c.agreed(&manifest(), &with(bad));
    let good = c.agreed(&manifest(), &with(good));
    c.finished();
    (
        bad.unwrap_or_else(|refusal| object([("refused", string(&refusal.to_string()))])),
        good.unwrap_or_else(|refusal| panic!("{name}: {refusal}")),
    )
}

fn refusal_of(value: &Value) -> Option<&str> {
    member(value, "refused").map(recorded_text)
}

#[test]
fn a_stop_off_its_shape_is_refused_beside_a_stop_at_repeat_one() {
    let roster = roster(&manifest());
    let bad: [(&str, Value); 7] = [
        ("a_stop_that_is_a_text", string("tired")),
        (
            "a_stop_that_is_a_list",
            Value::Array(vec![whole(1), string("tired")]),
        ),
        ("a_stop_at_repeat_zero", stop(0, &roster[0])),
        (
            "a_stop_with_a_third_key",
            object([
                ("repeat", whole(1)),
                ("reason", string(&roster[0])),
                ("note", whole(1)),
            ]),
        ),
        (
            "a_stop_with_a_foreign_key",
            object([("repeat", whole(1)), ("note", string(&roster[0]))]),
        ),
        ("a_stop_that_is_an_empty_object", object([])),
        ("a_stop_that_is_false", Value::Bool(false)),
    ];
    for (name, at_stop) in bad {
        let (bad, _) = stop_rows(name, at_stop, None);
        assert_eq!(
            refusal_of(&bad),
            Some("the stop is not {repeat, reason}"),
            "{name}"
        );
    }
    let past = object([
        (
            "repeat",
            json::parse("18446744073709551616").expect("an integer reads"),
        ),
        ("reason", string(&roster[0])),
    ]);
    let largest = object([("repeat", whole(u64::MAX)), ("reason", string(&roster[0]))]);
    let (bad, good) = stop_rows("a_stop_past_the_largest_repeat", past, Some(largest));
    for (name, repeat) in [
        ("a_stop_at_a_boolean_repeat", Value::Bool(true)),
        ("a_stop_at_a_float_repeat", Value::Float(1.0)),
    ] {
        let at_stop = object([("repeat", repeat), ("reason", string(&roster[0]))]);
        let (refused, _) = stop_rows(name, at_stop, None);
        assert_eq!(
            refusal_of(&refused),
            Some("the stop is not {repeat, reason}"),
            "{name}"
        );
    }
    assert_eq!(refusal_of(&bad), Some("the stop is not {repeat, reason}"));
    assert!(has(
        &good,
        &format!("the campaign stopped at repeat {} and ran 1", u64::MAX)
    ));
}

#[test]
fn a_null_stop_is_judged_as_no_stop() {
    let mut c = Campaigns::new("new/a_null_stop");
    let first = c.run(1, &Run::new("CR-1"));
    let runs = ("runs", Value::Array(vec![first]));
    let null = c.judged(
        &manifest(),
        &shaped(&[runs.clone(), ("stopped", Value::Null)]),
    );
    let absent = c.judged(&manifest(), &shaped(&[runs]));
    assert_eq!(json::line(&null), json::line(&absent));
    c.finished();
}

fn absent(count: u64, first: Option<Value>) -> Value {
    let mut runs: Vec<Value> = (1..=count)
        .map(|repeat| {
            object([
                ("repeat", whole(repeat)),
                ("receipt", string(&format!("absent-{repeat}"))),
            ])
        })
        .collect();
    if let Some(first) = first {
        runs[0] = first;
    }
    Value::Array(runs)
}

fn refused_in_order(name: &str, first: &Value, then: &Value) -> (String, String) {
    let mut c = Campaigns::new(&format!("new/{name}"));
    let one = c.agreed(&manifest(), first).expect_err(name).to_string();
    let two = c.agreed(&manifest(), then).expect_err(name).to_string();
    c.finished();
    assert_ne!(one, two, "{name}");
    (one, two)
}

#[test]
fn the_five_refusals_of_a_campaign_fire_in_their_order() {
    let malformed = || Some(object([("repeat", whole(0))]));
    let (count, runs) = refused_in_order(
        "sixty_five_runs_with_a_malformed_first",
        &shaped(&[("runs", absent(65, malformed()))]),
        &shaped(&[("runs", absent(64, malformed()))]),
    );
    assert_eq!(
        count,
        "the campaign lists 65 runs, more than the 64 repeats a package may declare"
    );
    assert_eq!(runs, "a campaign run is not {repeat, receipt}");
    let short = ("revision", string("abc"));
    refused_in_order(
        "an_undeclared_package_and_a_short_revision",
        &fielded("HF-1", std::slice::from_ref(&short)),
        &shaped(std::slice::from_ref(&short)),
    );
    refused_in_order(
        "a_short_revision_and_sixty_five_runs",
        &shaped(&[short, ("runs", absent(65, None))]),
        &shaped(&[("runs", absent(65, None))]),
    );
    let bad_stop = ("stopped", object([("repeat", whole(1))]));
    refused_in_order(
        "sixty_five_runs_and_a_malformed_stop",
        &shaped(&[("runs", absent(65, None)), bad_stop.clone()]),
        &shaped(&[("runs", absent(64, None)), bad_stop.clone()]),
    );
    refused_in_order(
        "a_malformed_run_and_a_malformed_stop",
        &shaped(&[
            ("runs", absent(1, Some(object([("repeat", whole(1))])))),
            bad_stop.clone(),
        ]),
        &shaped(&[("runs", absent(1, None)), bad_stop]),
    );
}

fn append(path: &std::path::Path, data: &[u8]) {
    let mut bytes =
        std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    bytes.extend_from_slice(data);
    rewrite(path, &bytes);
}

const SHARED: &str = "shares a receipt or raw stderr artifact with an earlier repeat";

#[test]
fn a_repeat_that_shares_its_receipt_alone_shares_its_evidence() {
    let mut c = Campaigns::new("new/a_repeat_that_shares_its_receipt_alone");
    let document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let (second, written) = c.write(1, &run("CR-1", &document));
    append(&written.stderr, b"noise\n");
    let runs = vec![first, second];
    let shared = c.judge("CR-1", runs.clone(), &document);
    assert!(has(&shared, &format!("repeat 1 {SHARED}")));
    append(&written.receipt, b"\n");
    let apart = c.judge("CR-1", runs, &document);
    assert!(!reasons(&apart).iter().any(|reason| reason.contains(SHARED)));
    c.finished();
}

fn observed_lines(repeat: u64) -> Vec<String> {
    let id = format!("{}-CR-1-r{repeat}", campaign("CR-1"));
    ["controller-reset", "persisted", "retained", "residual"]
        .iter()
        .map(|name| format!("observe: {name} {}", base(name).replace("{run}", &id)))
        .collect()
}

#[test]
fn a_receipt_that_is_an_earlier_repeats_raw_stderr_shares_its_evidence() {
    relayed_evidence("new/a_receipt_that_is_an_earlier_repeats_raw_stderr", 2, 1);
}

/// `relayed_evidence` writes repeat `carrier`, whose receipt holds the four observed lines of repeat
/// `copier` between U+2028 separators, then repeat `copier`, whose raw stderr is that receipt.
fn relayed_evidence(name: &str, carrier: u64, copier: u64) {
    let mut c = Campaigns::new(name);
    let document = filled();
    let (carried, written) = c.write(carrier, &run("CR-1", &document));
    let data = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
    let mut receipt = json::parse(&data).expect("the receipt is JSON");
    let separator = "\u{2028}";
    let relay = format!(
        "{separator}{}{separator}",
        observed_lines(copier).join(separator)
    );
    object_of(&mut receipt).insert("relay", string(&relay));
    let data = json::line(&receipt).replace("\\u2028", separator) + "\n";
    rewrite(&written.receipt, data.as_bytes());
    let mut relayed = run("CR-1", &document);
    relayed.raw = Some(data);
    let (copied, copy) = c.write(copier, &relayed);
    let mut listed_runs = [(carrier, carried), (copier, copied)];
    listed_runs.sort_by_key(|(repeat, _)| *repeat);
    let runs: Vec<Value> = listed_runs.into_iter().map(|(_, run)| run).collect();
    let shared = c.judge("CR-1", runs.clone(), &document);
    assert_eq!(reasons(&shared), [format!("repeat 2 {SHARED}")], "{name}");
    assert!(missing(&shared, 0).is_empty() && missing(&shared, 1).is_empty());
    append(&copy.stderr, b"\n");
    let apart = c.judge("CR-1", runs, &document);
    assert!(reasons(&apart).is_empty(), "{name}");
    c.finished();
}

#[test]
fn a_stop_at_another_repeat_than_the_missing_one_leaves_the_missing_reason() {
    let mut c = Campaigns::new("new/a_stop_at_another_repeat_than_the_missing_one");
    let document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let mut refused = run("CR-1", &document);
    refused.credited = false;
    let failed = c.run(2, &refused);
    let reason = &roster(&document)[0];
    let runs = vec![first, failed];
    let early = c.judged(&document, &stopped(runs.clone(), stop(1, reason)));
    assert!(has(
        &early,
        "repeat 2 is missing evidence and the campaign records no stop at it"
    ));
    let at_missing = c.judged(&document, &stopped(runs, stop(2, reason)));
    assert_eq!(
        reasons(&at_missing),
        [format!("the campaign stopped at repeat 2: {reason}")]
    );
    c.finished();
}

#[test]
fn a_missing_first_repeat_leaves_the_identity_to_the_first_admitted_one() {
    let mut c = Campaigns::new("new/a_missing_first_repeat_ahead_of_two_admitted_ones");
    let document = filled();
    let mut refused = run("CR-1", &document);
    refused.credited = false;
    let missing_first = c.run(1, &refused);
    let second = c.run(2, &run("CR-1", &document));
    let third = c.run(3, &run("CR-1", &document));
    let first = c.run(1, &run("CR-1", &document));
    let late = c.judge(
        "CR-1",
        vec![missing_first, second.clone(), third.clone()],
        &document,
    );
    assert!(has(
        &late,
        "repeat 1 is missing evidence and the campaign records no stop at it"
    ));
    assert_eq!(*at(&late, "identity.row"), string("x86_64-nitro-ebs"));
    assert_eq!(verdicts_of(&late), every("inconclusive"));
    let whole_run = c.judge("CR-1", vec![first, second, third], &document);
    assert_eq!(
        reasons(&whole_run),
        ["the campaign ran 3 repeats, not the declared 2"]
    );
    c.finished();
}

#[test]
fn identities_compare_by_their_sorted_json_text() {
    let mut c = Campaigns::new("new/identities_that_differ_as_one_and_one_point_zero");
    let document = filled();
    let first = c.run(
        1,
        &edited(&document, |section| {
            section.insert("toolchain", object([("rustc", whole(1))]))
        }),
    );
    let float = c.run(
        2,
        &edited(&document, |section| {
            section.insert("toolchain", object([("rustc", Value::Float(1.0))]))
        }),
    );
    let integer = c.run(
        2,
        &edited(&document, |section| {
            section.insert("toolchain", object([("rustc", whole(1))]))
        }),
    );
    let differs = c.judge("CR-1", vec![first.clone(), float], &document);
    assert_eq!(reasons(&differs), [ANOTHER_BUILD]);
    let agrees = c.judge("CR-1", vec![first, integer], &document);
    assert!(reasons(&agrees).is_empty());
    c.finished();
    let mut c = Campaigns::new("new/identities_that_agree_in_another_key_order");
    let first = c.run(1, &run("CR-1", &document));
    let reordered = c.run(
        2,
        &edited(&document, |section| {
            section.insert(
                "toolchain",
                object([("cargo", string("1")), ("rustc", string("1"))]),
            );
        }),
    );
    let changed = c.run(
        2,
        &edited(&document, |section| {
            section.insert(
                "toolchain",
                object([("cargo", string("2")), ("rustc", string("1"))]),
            );
        }),
    );
    let agrees = c.judge("CR-1", vec![first.clone(), reordered], &document);
    assert!(reasons(&agrees).is_empty());
    let differs = c.judge("CR-1", vec![first, changed], &document);
    assert_eq!(reasons(&differs), [ANOTHER_BUILD]);
    c.finished();
}

#[test]
fn a_campaign_with_no_run_judges_every_kind_inconclusive() {
    let mut c = Campaigns::new("new/no_run");
    let committed = c.judged(&manifest(), &shaped(&[]));
    assert_eq!(verdicts_of(&committed), every("inconclusive"));
    assert_eq!(*at(&committed, "identity"), Value::Null);
    assert!(reasons(&committed).is_empty());
    let declared = c.judged(&filled(), &shaped(&[]));
    assert_eq!(
        reasons(&declared),
        ["the campaign ran 0 repeats, not the declared 2"]
    );
    uncredited(&declared, "inconclusive");
    c.finished();
    let mut c = Campaigns::new("new/a_stop_on_a_campaign_with_no_run");
    let reason = &roster(&manifest())[0];
    let at_stop = c.judged(&filled(), &shaped(&[("stopped", stop(1, reason))]));
    assert_eq!(
        reasons(&at_stop),
        [
            format!("the campaign stopped at repeat 1: {reason}"),
            "the campaign stopped at repeat 1 and ran 0".to_owned(),
            "the campaign ran 0 repeats, not the declared 2".to_owned(),
        ]
    );
    assert_eq!(verdicts_of(&at_stop), every("inconclusive"));
    assert_eq!(*at(&at_stop, "identity"), Value::Null);
    c.finished();
}

fn missing_mut(receipt: &mut Value) -> &mut Value {
    let Value::Array(repeats) = member_mut(receipt, "repeats") else {
        panic!("the repeats are a list");
    };
    member_mut(&mut repeats[0], "missing")
}

#[test]
fn a_fault_of_the_admission_is_a_missing_repeat_without_the_refusal_prefix() {
    let mut c = Campaigns::new("new/a_fault_of_the_admission");
    let (first, written) = c.write(1, &Run::new("CR-1"));
    rewrite(&written.receipt, b"{\"envelope\": {}}");
    let mut refused = Run::new("CR-1");
    refused.credited = false;
    let failed = c.run(1, &refused);
    let faulted = c.judged_as(
        &manifest(),
        &shaped(&[("runs", Value::Array(vec![first]))]),
        |receipt| {
            let missing = missing_mut(receipt);
            assert_eq!(*missing, string("the receipt holds no hardware section"));
            *missing = string("KeyError: 'hardware'");
        },
    );
    assert!(has(
        &faulted,
        "repeat 1 is missing evidence and the campaign records no stop at it"
    ));
    let refusal = c.judged(
        &manifest(),
        &shaped(&[("runs", Value::Array(vec![failed]))]),
    );
    assert!(missing(&refusal, 0).starts_with("Refusal: uncredited: "));
    c.finished();
}

#[test]
fn a_refusal_and_a_fault_of_the_check_leave_the_judgment() {
    let mut c = Campaigns::new("new/a_refusal_of_the_check");
    let mut credited = manifest();
    object_of(member_mut(&mut credited, "packages"))
        .insert("credit", object([("interface", string("native"))]));
    c.refused(&credited, &shaped(&[]));
    c.judged(&manifest(), &shaped(&[]));
    c.finished();
    let mut c = Campaigns::new("new/a_fault_of_the_check");
    let mut bare = manifest();
    object_of(&mut bare).remove("platforms");
    c.faulted(&bare, &shaped(&[]));
    c.judged(&manifest(), &shaped(&[]));
    c.finished();
}

fn surrogate(prefix: &str) -> Text {
    let mut text = Text::from(prefix);
    text.push_text(&Text::from_code_points([0xd800]).expect("a lone surrogate is a code point"));
    text
}

fn renamed(name: &Text) -> Value {
    let mut document = manifest();
    let packages = member_mut(member_mut(&mut document, "packages"), "packages");
    let mut renamed = crate::json::Object::new();
    for (key, value) in object_of(packages).iter() {
        let key = if *key == "CR-1" {
            name.clone()
        } else {
            key.clone()
        };
        renamed.insert(key, value.clone());
    }
    *packages = Value::Object(renamed);
    document
}

#[test]
fn a_package_name_with_a_lone_surrogate_has_no_campaign_id() {
    let mut c = Campaigns::new("new/a_package_name_with_a_lone_surrogate");
    for name in [surrogate("CR"), Text::from("CR-9")] {
        let campaign = fielded("CR-9", &[("package", Value::String(name.clone()))]);
        if name == "CR-9" {
            c.judged(&renamed(&name), &campaign);
        } else {
            let fault = c.faulted(&renamed(&name), &campaign);
            assert!(
                fault.to_string().starts_with("the campaign id of package "),
                "{fault}"
            );
        }
    }
    c.finished();
}

#[test]
fn a_campaign_id_with_a_lone_surrogate_names_its_runs() {
    let mut c = Campaigns::new("new/a_campaign_id_with_a_lone_surrogate");
    let first = c.run(1, &Run::new("CR-1"));
    for id in [surrogate("package-"), Text::from("package-0")] {
        let campaign = shaped(&[
            ("campaign", Value::String(id)),
            ("runs", Value::Array(vec![first.clone()])),
        ]);
        let receipt = c.judged(&manifest(), &campaign);
        let Value::String(missing) = at(&receipt, "repeats.0.missing") else {
            panic!("the repeat is missing");
        };
        assert!(missing.starts_with(&Text::from("Refusal: ran in episode ")));
    }
    c.finished();
}

fn escaped_at(receipt: &mut Value, at_reasons: &[usize]) {
    let Value::Array(reasons) = member_mut(receipt, "reasons") else {
        panic!("the reasons are a list");
    };
    for at in at_reasons {
        let reason = recorded_text(&reasons[*at]).to_owned();
        assert!(reason.contains('\u{378}'), "{reason}");
        reasons[*at] = string(&reason.replace('\u{378}', "\\u0378"));
    }
}

fn stopped_by(
    c: &mut Campaigns,
    first: &Value,
    reason: Value,
    difference: fn(&mut Value),
) -> Value {
    let at_stop = object([("repeat", whole(1)), ("reason", reason)]);
    let campaign = shaped(&[
        ("runs", Value::Array(vec![first.clone()])),
        ("stopped", at_stop),
    ]);
    c.judged_as(&manifest(), &campaign, difference)
}

#[test]
fn an_unassigned_code_point_in_a_stop_reason_stands_as_it_is() {
    let mut c = Campaigns::new("new/a_stop_reason_with_an_unassigned_code_point");
    let first = c.run(1, &Run::new("CR-1"));
    let unassigned = stopped_by(&mut c, &first, string("tired\u{378}"), |receipt| {
        escaped_at(receipt, &[1])
    });
    assert_eq!(
        reasons(&unassigned)[1],
        "the stop reason 'tired\u{378}' is not on the stop roster"
    );
    stopped_by(&mut c, &first, string("tired\u{370}"), |_| {});
    c.finished();
    let mut c = Campaigns::new("new/a_stop_reason_list_with_an_unassigned_code_point");
    let first = c.run(1, &Run::new("CR-1"));
    let listed = stopped_by(&mut c, &first, strings(&["\u{378}"]), |receipt| {
        escaped_at(receipt, &[0, 1])
    });
    assert_eq!(
        reasons(&listed)[0],
        "the campaign stopped at repeat 1: ['\u{378}']"
    );
    stopped_by(&mut c, &first, strings(&["\u{370}"]), |_| {});
    c.finished();
    let mut c = Campaigns::new("new/a_stop_reason_that_is_an_object");
    let first = c.run(1, &Run::new("CR-1"));
    let reason = object([("why", string("tired")), ("at", Value::Float(1.5))]);
    let shown = stopped_by(&mut c, &first, reason, |_| {});
    assert_eq!(
        reasons(&shown)[0],
        "the campaign stopped at repeat 1: {'why': 'tired', 'at': 1.5}"
    );
    stopped_by(&mut c, &first, string(&roster(&manifest())[0]), |_| {});
    c.finished();
}

#[test]
fn the_safety_gaps_date_a_deadline_of_two_digit_fields_and_keep_an_unassigned_code_point() {
    let mut c = Campaigns::new("new/a_deadline_of_one_digit_fields");
    let first = c.run(1, &Run::new("CR-1"));
    let runs = ("runs", Value::Array(vec![first]));
    let manifest_with = |key: &str, value: Value| {
        let mut manifest = safety("CR-1", &STANDING);
        object_of(&mut manifest).insert(key, value);
        ("safety", manifest)
    };
    let short = manifest_with("deadline", string("2031-1-1T0:0:0Z"));
    let undated = c.judged_as(&manifest(), &shaped(&[runs.clone(), short]), |receipt| {
        let Value::Array(reasons) = member_mut(receipt, "reasons") else {
            panic!("the reasons are a list");
        };
        assert_eq!(*reasons, vec![string("no budget or UTC deadline")]);
        reasons.clear();
    });
    uncredited(&undated, "inconclusive");
    let dated = c.judged(&manifest(), &shaped(std::slice::from_ref(&runs)));
    assert!(reasons(&dated).is_empty());
    c.finished();
    let mut c = Campaigns::new("new/a_residue_with_an_unassigned_code_point");
    let first = c.run(1, &Run::new("CR-1"));
    let runs = ("runs", Value::Array(vec![first]));
    let unassigned = manifest_with("residue", strings(&["vol-\u{378}"]));
    let kept = c.judged_as(
        &manifest(),
        &shaped(&[runs.clone(), unassigned]),
        |receipt| escaped_at(receipt, &[0]),
    );
    assert_eq!(
        reasons(&kept),
        ["residue verification found ['vol-\u{378}']"]
    );
    c.judged(
        &manifest(),
        &shaped(&[runs, manifest_with("residue", strings(&["vol-\u{370}"]))]),
    );
    c.finished();
}

#[test]
fn a_receipt_in_utf_16_is_a_missing_repeat() {
    let mut c = Campaigns::new("new/a_receipt_in_utf_16");
    let (first, written) = c.write(1, &Run::new("CR-1"));
    let good = c.run(1, &Run::new("CR-1"));
    let data = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
    let mut wide = vec![0xff, 0xfe];
    wide.extend(data.encode_utf16().flat_map(u16::to_le_bytes));
    rewrite(&written.receipt, &wide);
    let (receipt, recorded) =
        c.judged_apart(&manifest(), &shaped(&[("runs", Value::Array(vec![first]))]));
    assert_eq!(
        listed(at(recorded, "repeats")),
        [format!("{}-CR-1-r1", campaign("CR-1"))]
    );
    let wide_missing = missing(&receipt, 0);
    assert!(
        wide_missing.starts_with("Refusal: receipt {dir}/CR-1-1-0/receipt.json is not JSON: "),
        "{wide_missing}"
    );
    assert_eq!(
        reasons(&receipt),
        ["repeat 1 is missing evidence and the campaign records no stop at it"]
    );
    assert!(listed(at(recorded, "reasons")).is_empty());
    assert_eq!(verdicts_of(&receipt), every("inconclusive"));
    assert_eq!(*at(&receipt, "identity"), Value::Null);
    uncredited(&receipt, "inconclusive");
    c.judged(&manifest(), &shaped(&[("runs", Value::Array(vec![good]))]));
    let (odd, written) = c.write(1, &Run::new("CR-1"));
    let data = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
    let mut wide = vec![0xff, 0xfe];
    wide.extend(data.encode_utf16().flat_map(u16::to_le_bytes));
    wide.pop();
    rewrite(&written.receipt, &wide);
    let refused = c.judged(&manifest(), &shaped(&[("runs", Value::Array(vec![odd]))]));
    let head = format!(
        "Refusal: receipt {}/CR-1-1-2/receipt.json is not JSON: ",
        c.directory()
    );
    let cut = missing(&refused, 0);
    assert!(cut.starts_with(&head) && cut.len() > head.len(), "{cut}");
    c.finished();
}

fn rows_under(prefix: &str) -> Vec<(&'static str, &'static Value)> {
    let Some(Value::Object(rows)) = member(
        &crate::recovery_packages::campaign_support::RECORDED,
        "rows",
    ) else {
        panic!("the document holds rows");
    };
    rows.iter()
        .filter_map(|(key, value)| key.to_str()?.strip_prefix(prefix).map(|name| (name, value)))
        .collect()
}

fn recorded_texts(value: &Value) -> Vec<Text> {
    match value {
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::String(text) => text.clone(),
                other => panic!("a text, not {other:?}"),
            })
            .collect(),
        other => panic!("a list, not {other:?}"),
    }
}

#[test]
fn worst_takes_a_failure_then_an_inconclusive_by_code_point_order() {
    let rows = rows_under("worst/");
    assert_eq!(rows.len(), 10);
    for (name, recorded) in rows {
        let values = recorded_texts(at(recorded, "values"));
        assert_eq!(
            Value::String(worst(&values)),
            *at(recorded, "value"),
            "{name}"
        );
    }
}

#[test]
fn campaign_id_is_sixteen_hexadecimal_digits_or_a_fault_for_a_lone_surrogate() {
    let rows = rows_under("campaign_id/");
    assert_eq!(rows.len(), 6);
    for (name, recorded) in rows {
        let texts = recorded_texts(at(recorded, "texts"));
        let found = campaign_id(&texts[0], &texts[1], &texts[2]);
        match member(recorded, "value") {
            Some(value) => assert_eq!(
                found.map(Value::String).ok().as_ref(),
                Some(value),
                "{name}"
            ),
            None => {
                assert!(member(recorded, "fault").is_some(), "{name}");
                assert_eq!(
                    found.expect_err(name).kind(),
                    crate::hit_gate::Kind::Fault,
                    "{name}"
                );
            }
        }
    }
}

#[test]
fn a_repeat_that_shares_its_raw_stderr_alone_shares_its_evidence() {
    let mut c = Campaigns::new("new/a_repeat_that_shares_its_raw_stderr_alone");
    let document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let (second, written) = c.write(1, &run("CR-1", &document));
    append(&written.receipt, b"\n");
    let runs = vec![first, second];
    let shared = c.judge("CR-1", runs.clone(), &document);
    assert!(has(&shared, &format!("repeat 1 {SHARED}")));
    append(&written.stderr, b"noise\n");
    let apart = c.judge("CR-1", runs, &document);
    assert!(!reasons(&apart).iter().any(|reason| reason.contains(SHARED)));
    c.finished();
}

fn off_the_legs(name: &str, old: &str, new: &str, measured: &str) {
    let mut c = Campaigns::new(&format!("new/{name}"));
    let document = filled();
    let lines = [("retained", retained().replace(old, new))];
    let changed = (1..=2)
        .map(|repeat| c.run(repeat, &lined("CR-1", &document, &lines)))
        .collect();
    let declared = (1..=2)
        .map(|repeat| c.run(repeat, &run("CR-1", &document)))
        .collect();
    let off = c.judge("CR-1", changed, &document);
    let expected: Vec<String> = (1..=2)
        .map(|repeat| {
            format!(
                "repeat {repeat} recovered under {measured}, not the declared legs restart and fenced"
            )
        })
        .collect();
    assert_eq!(reasons(&off), expected, "{name}");
    let on = c.judge("CR-1", declared, &document);
    assert!(reasons(&on).is_empty(), "{name}");
    c.finished();
}

#[test]
fn a_repeat_off_one_of_the_declared_legs_is_named() {
    off_the_legs(
        "a_repeat_whose_authority_alone_is_off_the_declared_legs",
        "authority restart",
        "authority fixture",
        "authority fixture and coverage fenced",
    );
    off_the_legs(
        "a_repeat_whose_coverage_alone_is_off_the_declared_legs",
        "coverage fenced",
        "coverage harness",
        "authority restart and coverage harness",
    );
}

#[test]
fn a_campaign_digest_is_written_as_given() {
    let mut c = Campaigns::new("new/a_campaign_digest_is_written_as_given");
    let first = c.run(1, &Run::new("CR-1"));
    let campaign = shaped(&[("runs", Value::Array(vec![first]))]);
    let digest = "e".repeat(64);
    c.with_campaign_sha256(Some(&digest));
    let given = c.judged(&manifest(), &campaign);
    assert_eq!(*at(&given, "campaign_sha256"), string(&digest));
    c.with_campaign_sha256(None);
    let absent = c.judged(&manifest(), &campaign);
    assert_eq!(*at(&absent, "campaign_sha256"), Value::Null);
    c.finished();
}

#[test]
fn every_recorded_campaign_row_is_read_by_a_case_of_this_file() {
    let source = include_str!("judge_tests.rs");
    let Some(Value::Object(rows)) = member(
        &crate::recovery_packages::campaign_support::RECORDED,
        "rows",
    ) else {
        panic!("the document holds rows");
    };
    let mut names: Vec<&str> = rows
        .iter()
        .filter_map(|(key, _)| key.to_str()?.rsplit_once('/').map(|(name, _)| name))
        .filter(|name| !["worst", "campaign_id"].contains(name))
        .collect();
    names.dedup();
    assert_eq!(names.len(), 89);
    for name in names {
        let name = name.strip_prefix("new/").unwrap_or(name);
        assert!(
            source.contains(&format!("\"{name}\"")) || source.contains(&format!("\"new/{name}\"")),
            "{name}"
        );
    }
}

#[test]
fn the_safety_gaps_read_every_admitted_repeats_bindings() {
    let mut c = Campaigns::new("new/repeats_that_bind_other_hosts");
    let document = filled();
    let first = c.run(
        1,
        &edited(&document, |section| {
            section.insert("host", object([("instance", string("i-2"))]));
        }),
    );
    let second = c.run(2, &run("CR-1", &document));
    let third = c.run(
        3,
        &edited(&document, |section| {
            section.insert("host", object([("instance", string("i-3"))]));
        }),
    );
    let runs = vec![first, second, third];
    let standing =
        |names: &[&str]| with_fields("CR-1", runs.clone(), &[("safety", safety("CR-1", names))]);
    let declared = "the campaign ran 3 repeats, not the declared 2";
    let unlisted = c.judged(&document, &standing(&STANDING));
    assert_eq!(
        reasons(&unlisted),
        [
            declared,
            "the admitted runs bind ['i-2', 'i-3'], which the safety manifest lists neither as \
             creates nor as standing"
        ]
    );
    let listed_all = c.judged(&document, &standing(&["i-1", "i-2", "i-3", "vol-1"]));
    assert_eq!(reasons(&listed_all), [declared]);
    c.finished();
}

fn toolchain_two(section: &mut crate::json::Object) {
    section.insert(
        "toolchain",
        object([("rustc", string("2")), ("cargo", string("2"))]),
    );
}

#[test]
fn each_later_repeat_is_compared_with_the_first_admitted_one() {
    let mut c = Campaigns::new("new/three_repeats_whose_later_two_share_another_identity");
    let document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let second = c.run(2, &edited(&document, toolchain_two));
    let third = c.run(3, &edited(&document, toolchain_two));
    let back = c.run(3, &run("CR-1", &document));
    let declared = "the campaign ran 3 repeats, not the declared 2";
    let later = c.judge(
        "CR-1",
        vec![first.clone(), second.clone(), third],
        &document,
    );
    let another = |repeat: u64| ANOTHER_BUILD.replacen("repeat 2", &format!("repeat {repeat}"), 1);
    assert_eq!(
        reasons(&later),
        [declared.to_owned(), another(2), another(3)]
    );
    let first_again = c.judge("CR-1", vec![first, second, back], &document);
    assert_eq!(reasons(&first_again), [declared.to_owned(), another(2)]);
    c.finished();
    let mut c = Campaigns::new("new/a_third_repeat_that_shares_the_first_ones_evidence");
    let first = c.run(1, &run("CR-1", &document));
    let second = c.run(2, &run("CR-1", &document));
    let (copied, written) = c.write(1, &run("CR-1", &document));
    let runs = vec![first, second, copied];
    let shared = c.judge("CR-1", runs.clone(), &document);
    assert!(has(&shared, &format!("repeat 1 {SHARED}")));
    append(&written.receipt, b"\n");
    append(&written.stderr, b"noise\n");
    let apart = c.judge("CR-1", runs, &document);
    assert!(!reasons(&apart).iter().any(|reason| reason.contains(SHARED)));
    c.finished();
}

fn alone(
    c: &mut Campaigns,
    document: &Value,
    fired: &Value,
    control: &Value,
) -> (Vec<String>, Vec<String>) {
    let fired = reasons(&c.judged(document, fired));
    let control = reasons(&c.judged(document, control));
    c.finished();
    (fired, control)
}

#[test]
fn each_campaign_reason_fires_alone_beside_a_campaign_without_it() {
    let mut c = Campaigns::new("new/a_campaign_id_off_its_manifest_alone");
    let mut tagged = safety("CR-1", &STANDING);
    let tag = object([
        ("key", string("kestrike-campaign")),
        ("value", string("package-0")),
    ]);
    object_of(&mut tagged).insert("tag", tag);
    let off = fielded(
        "CR-1",
        &[("campaign", string("package-0")), ("safety", tagged)],
    );
    let (fired, control) = alone(&mut c, &manifest(), &off, &shaped(&[]));
    let id = format!(
        "the campaign id is not {}, the one campaign of this manifest, package and revision",
        campaign("CR-1")
    );
    assert_eq!((fired, control), (vec![id], vec![]));

    let mut c = Campaigns::new("new/a_stop_alone");
    let document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let mut refused = run("CR-1", &document);
    refused.credited = false;
    let failed = c.run(2, &refused);
    let runs = vec![first, failed];
    let reason = &roster(&document)[0];
    let at_stop = stopped(runs.clone(), stop(2, reason));
    let (fired, control) = alone(
        &mut c,
        &document,
        &at_stop,
        &Value::Object(campaign_of("CR-1", runs)),
    );
    assert_eq!(
        fired,
        [format!("the campaign stopped at repeat 2: {reason}")]
    );
    assert_eq!(
        control,
        ["repeat 2 is missing evidence and the campaign records no stop at it"]
    );

    let mut c = Campaigns::new("new/a_missing_repeat_alone");
    let mut refused = Run::new("CR-1");
    refused.credited = false;
    let failed = c.run(1, &refused);
    let admitted = c.run(1, &Run::new("CR-1"));
    let (fired, control) = alone(
        &mut c,
        &manifest(),
        &Value::Object(campaign_of("CR-1", vec![failed])),
        &Value::Object(campaign_of("CR-1", vec![admitted])),
    );
    let missing = "repeat 1 is missing evidence and the campaign records no stop at it";
    assert_eq!((fired, control), (vec![missing.to_owned()], vec![]));

    let mut c = Campaigns::new("new/a_count_off_the_declared_one_alone");
    let first = c.run(1, &run("CR-1", &document));
    let second = c.run(2, &run("CR-1", &document));
    let (fired, control) = alone(
        &mut c,
        &document,
        &Value::Object(campaign_of("CR-1", vec![first.clone()])),
        &Value::Object(campaign_of("CR-1", vec![first, second])),
    );
    let declared = "the campaign ran 1 repeats, not the declared 2";
    assert_eq!((fired, control), (vec![declared.to_owned()], vec![]));

    let mut c = Campaigns::new("new/a_safety_gap_alone");
    let runs: Vec<Value> = (1..=2)
        .map(|repeat| c.run(repeat, &run("CR-1", &document)))
        .collect();
    let short = with_fields(
        "CR-1",
        runs.clone(),
        &[("safety", safety("CR-1", &["i-1"]))],
    );
    let (fired, control) = alone(
        &mut c,
        &document,
        &short,
        &Value::Object(campaign_of("CR-1", runs)),
    );
    let gap = "the admitted runs bind ['vol-1'], which the safety manifest lists neither as creates nor \
               as standing";
    assert_eq!((fired, control), (vec![gap.to_owned()], vec![]));
}

#[test]
fn judge_hands_each_run_the_manifest_digest_and_writes_the_given_digests() {
    let mut c = Campaigns::new("lane-arguments");
    let first = c.run(1, &Run::new("CR-1"));
    let runs = Value::Array(vec![first.clone(), first]);
    let calls = std::cell::RefCell::new(Vec::new());
    let second = "the lane's second call refuses";
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        calls.borrow_mut().push((digest.clone(), revision.clone()));
        if calls.borrow().len() == 2 {
            return Ok(vec![Text::from(second)]);
        }
        stand_in(platforms, name, profile, receipts, digest, revision)
    };
    let campaign_sha256 = Text::from("c".repeat(64));
    let judge_sha256 = Text::from("a".repeat(64));
    let receipt = super::judge(
        &manifest(),
        &Text::from(DIGEST),
        &shaped(&[("runs", runs)]),
        &lane,
        Some(&campaign_sha256),
        &judge_sha256,
    )
    .expect("the campaign is judged");
    let handed = (Text::from(DIGEST), Text::from(REVISION));
    assert_eq!(*calls.borrow(), [handed.clone(), handed]);
    assert!(missing(&receipt, 0).is_empty());
    assert!(member(at(&receipt, "repeats.0"), "verdicts").is_some());
    let refused = missing(&receipt, 1);
    assert!(
        refused.starts_with("Refusal: ") && refused.ends_with(second),
        "{refused}"
    );
    assert_eq!(*at(&receipt, "manifest_sha256"), string(DIGEST));
    assert_eq!(
        *at(&receipt, "campaign_sha256"),
        Value::String(campaign_sha256)
    );
    assert_eq!(*at(&receipt, "judge_sha256"), Value::String(judge_sha256));
}

/// `judged_granting` judges CR-1 over `runs`. The lane's call comes ahead of every call of `room` in
/// its repeat's admission, so the lane sets `GRANTS` before calling `stand_in`: `grants` for the first
/// repeat and `None`, which refuses no call of `room`, for each later one.
fn judged_granting(runs: &[Value], grants: Option<usize>) -> Value {
    let calls = std::cell::Cell::new(0_usize);
    let lane = |platforms: &Value,
                name: &Text,
                profile: &Value,
                receipts: &[Value],
                digest: &Text,
                revision: &Text| {
        calls.set(calls.get() + 1);
        GRANTS.set(grants.filter(|_| calls.get() == 1));
        stand_in(platforms, name, profile, receipts, digest, revision)
    };
    let receipt = super::judge(
        &manifest(),
        &Text::from(DIGEST),
        &shaped(&[("runs", Value::Array(runs.to_vec()))]),
        &lane,
        None,
        &Text::from("a".repeat(64)),
    );
    GRANTS.set(None);
    assert_eq!(calls.get(), runs.len(), "the lane judges each run once");
    receipt.expect("the campaign is judged")
}

/// The first repeat's raw standard error holds 100,000 short and empty lines ahead of its four lines.
/// Its admission calls `room` for the two decoded artifacts and their joined text ahead of the four
/// details, so three to six grants reject one detail each, and seven grants admit the repeat as the
/// control does. A rejected detail's repeat reads `MemoryError: ` as its `missing`, which names no
/// line: the count of grants places the detail.
#[test]
fn a_rejected_reservation_of_a_lines_detail_makes_its_repeat_missing_and_the_next_is_admitted() {
    let mut c = Campaigns::new("a-rejected-detail");
    let id = format!("{}-CR-1-r1", campaign("CR-1"));
    let printed: String = observed_lines(1)
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    let mut long = Run::new("CR-1");
    long.raw = Some("\nx\n".repeat(50_000) + &printed);
    let runs = [c.run(1, &long), c.run(2, &Run::new("CR-1"))];
    let unheld = "repeat 1 is missing evidence and the campaign records no stop at it";
    let control = judged_granting(&runs, None);
    assert!(missing(&control, 0).is_empty() && missing(&control, 1).is_empty());
    assert!(member(at(&control, "repeats.1"), "verdicts").is_some());
    assert!(!has(&control, unheld), "{:?}", reasons(&control));
    assert_eq!(verdicts_of(&control), passing());
    assert_eq!(
        json::line(&judged_granting(&runs, Some(7))),
        json::line(&control)
    );
    for (grants, name) in [
        (3, "retained"),
        (4, "residual"),
        (5, "persisted"),
        (6, "controller-reset"),
    ] {
        let receipt = judged_granting(&runs, Some(grants));
        let first = object([
            ("repeat", whole(1)),
            ("run", string(&id)),
            ("missing", string("MemoryError: ")),
        ]);
        assert_eq!(*at(&receipt, "repeats.0"), first);
        assert!(has(&receipt, unheld), "{name}: {:?}", reasons(&receipt));
        assert_eq!(verdicts_of(&receipt), every("inconclusive"), "{name}");
        uncredited(&receipt, "inconclusive");
        assert_eq!(
            at(&receipt, "repeats.1"),
            at(&control, "repeats.1"),
            "{name}"
        );
    }
}

#[test]
fn legs_of_reads_null_as_no_legs_and_faults_on_another_kind() {
    let legs = object([
        ("authority", string("restart")),
        ("coverage", string("fenced")),
    ]);
    let read = super::legs_of(&legs, "legs").expect("the legs read");
    assert_eq!(read, Some((&Text::from("restart"), &Text::from("fenced"))));
    assert_eq!(
        super::legs_of(&Value::Null, "legs").expect("null reads"),
        None
    );
    for other in [string("restart"), Value::Array(Vec::new()), whole(1)] {
        let refusal = super::legs_of(&other, "legs").expect_err("a leg set of another kind");
        assert_eq!(refusal.kind(), Kind::Fault, "{other:?}");
    }
}

#[test]
fn the_check_of_the_manifest_comes_before_the_campaigns_shape() {
    let mut c = Campaigns::new("new/a_check_ahead_of_the_campaigns_shape");
    let mut credited = manifest();
    object_of(member_mut(&mut credited, "packages"))
        .insert("credit", object([("interface", string("native"))]));
    let mut bare = manifest();
    object_of(&mut bare).remove("platforms");
    let short = shaped(&[("revision", string("abc"))]);
    let refusal = c.refused(&credited, &short);
    assert!(refusal.to_string().starts_with("malformed packages: "));
    c.faulted(&bare, &short);
    let shape = c.refused(&manifest(), &short);
    assert_eq!(shape.to_string(), "the campaign names no 40-hex revision");
    c.finished();
}

#[test]
fn a_campaign_without_its_safety_member_is_judged_as_one_with_a_null_safety() {
    let mut c = Campaigns::new("new/a_campaign_without_its_safety_member");
    let first = c.run(1, &Run::new("CR-1"));
    let mut bare = campaign_of("CR-1", vec![first.clone()]);
    bare.remove("safety");
    let without = c.judged(&manifest(), &Value::Object(bare));
    let null = c.judged(
        &manifest(),
        &shaped(&[("runs", Value::Array(vec![first])), ("safety", Value::Null)]),
    );
    assert_eq!(
        reasons(&without),
        ["the campaign records no safety manifest"]
    );
    assert_eq!(json::line(&without), json::line(&null));
    c.finished();
}

#[test]
fn a_stop_names_a_repeat_by_its_number_in_runs_listed_out_of_order() {
    let mut c = Campaigns::new("new/a_stop_by_repeat_number_in_runs_listed_out_of_order");
    let mut refused = Run::new("CR-1");
    refused.credited = false;
    let failed = c.run(2, &refused);
    let first = c.run(1, &Run::new("CR-1"));
    let reason = &roster(&manifest())[0];
    let order = "the runs are repeats [2, 1], not 1 to 2 in order, each once";
    let missing = "repeat 2 is missing evidence and the campaign records no stop at it";
    let runs = vec![failed, first];
    let at_one = c.judged(&manifest(), &stopped(runs.clone(), stop(1, reason)));
    assert_eq!(
        reasons(&at_one),
        [
            order.to_owned(),
            format!("the campaign stopped at repeat 1: {reason}"),
            "the campaign stopped at repeat 1 and ran 2".to_owned(),
            missing.to_owned(),
        ]
    );
    let at_two = c.judged(&manifest(), &stopped(runs, stop(2, reason)));
    assert_eq!(
        reasons(&at_two),
        [
            order.to_owned(),
            format!("the campaign stopped at repeat 2: {reason}")
        ]
    );
    c.finished();
}

#[test]
fn two_failures_of_one_kind_take_the_first_by_code_point_order_in_either_run_order() {
    let mut c = Campaigns::new("new/two_failures_of_one_kind_in_either_order");
    let document = filled();
    let order = ["residual", "controller-reset", "persisted", "retained"];
    let mut held = run("CR-1", &document);
    held.line(
        "residual",
        base("residual").replace("filling +0", "filling +1"),
    );
    let early = ordered(&document, order);
    for makes in [[&held, &early], [&early, &held]] {
        let runs: Vec<Value> = makes
            .iter()
            .zip(1_u64..)
            .map(|(make, repeat)| c.run(repeat, make))
            .collect();
        let receipt = c.judge("CR-1", runs, &document);
        assert!(missing(&receipt, 0).is_empty() && missing(&receipt, 1).is_empty());
        let residuals: Vec<Value> = (0..2)
            .map(|at_repeat| {
                at(&receipt, &format!("repeats.{at_repeat}.verdicts.residuals")).clone()
            })
            .collect();
        assert!(residuals.contains(&string("fail ResidualsZero")));
        assert!(residuals.contains(&string("fail ResidualsAfterTheInjection")));
        assert_eq!(
            *at(&receipt, "verdicts.residuals"),
            string("fail ResidualsAfterTheInjection")
        );
    }
    c.finished();
}

#[test]
fn the_campaign_reasons_fire_together_in_their_order() {
    let mut c = Campaigns::new("new/every_campaign_reason_at_once");
    let directory = c.directory();
    let listed_runs = Value::Array(
        [2_u64, 1, 3]
            .iter()
            .map(|repeat| {
                object([
                    ("repeat", whole(*repeat)),
                    ("receipt", string(&format!("{directory}/absent-{repeat}"))),
                ])
            })
            .collect(),
    );
    let together = shaped(&[
        ("campaign", string("package-0")),
        ("runs", listed_runs),
        ("stopped", stop(1, "tired")),
    ]);
    let receipt = c.judged(&filled(), &together);
    let id = format!(
        "the campaign id is not {}, the one campaign of this manifest, package and revision",
        campaign("CR-1")
    );
    assert_eq!(
        reasons(&receipt)[..6],
        [
            id,
            "the runs are repeats [2, 1, 3], not 1 to 3 in order, each once".to_owned(),
            "the campaign stopped at repeat 1: tired".to_owned(),
            "the stop reason 'tired' is not on the stop roster".to_owned(),
            "the campaign stopped at repeat 1 and ran 3".to_owned(),
            "the campaign ran 3 repeats, not the declared 2".to_owned(),
        ]
    );
    c.finished();
}

#[test]
fn the_reasons_of_one_admitted_repeat_fire_together_in_their_order() {
    let mut c = Campaigns::new("new/every_reason_of_one_repeat_at_once");
    let document = filled();
    let first = c.run(1, &run("CR-1", &document));
    let lines = [(
        "retained",
        retained().replace("authority restart", "authority fixture"),
    )];
    let mut odd = lined("CR-1", &document, &lines);
    odd.edit = Some(toolchain_two);
    let odd = c.run(2, &odd);
    let receipt = c.judge("CR-1", vec![first, odd.clone(), odd], &document);
    let legs = "repeat 2 recovered under authority fixture and coverage fenced, not the declared legs \
                restart and fenced";
    assert_eq!(
        reasons(&receipt)[2..],
        [
            ANOTHER_BUILD.to_owned(),
            legs.to_owned(),
            ANOTHER_BUILD.to_owned(),
            legs.to_owned(),
            format!("repeat 2 {SHARED}"),
        ]
    );
    c.finished();
}

#[test]
fn a_raw_stderr_that_is_an_earlier_repeats_receipt_shares_its_evidence() {
    relayed_evidence("new/a_raw_stderr_that_is_an_earlier_repeats_receipt", 1, 2);
}

#[test]
fn a_shape_refusal_comes_before_the_campaign_id_fault() {
    let mut c = Campaigns::new("new/a_shape_refusal_ahead_of_the_campaign_id_fault");
    let name = surrogate("CR");
    let document = renamed(&name);
    let package = ("package", Value::String(name));
    let bad_stop = object([("repeat", whole(1))]);
    let unstopped = fielded("CR-9", &[package.clone(), ("stopped", bad_stop)]);
    let refusal = c.refused(&document, &unstopped);
    assert_eq!(refusal.to_string(), "the stop is not {repeat, reason}");
    let fault = c.faulted(&document, &fielded("CR-9", &[package]));
    assert!(
        fault.to_string().starts_with("the campaign id of package "),
        "{fault}"
    );
    c.finished();
}

#[test]
fn a_campaign_without_one_of_its_keys_is_refused() {
    let mut c = Campaigns::new("new/a_campaign_without_one_of_its_keys");
    for key in ["campaign", "package", "runs"] {
        let Value::Object(mut bare) = shaped(&[]) else {
            panic!("a shaped campaign is an object");
        };
        bare.remove(key);
        c.refused(&manifest(), &Value::Object(bare));
    }
    c.judged(&manifest(), &shaped(&[]));
    c.finished();
}

fn off_legs(repeat: u64) -> String {
    format!(
        "repeat {repeat} recovered under authority fixture and coverage fenced, not the declared legs \
         restart and fenced"
    )
}

fn off_legs_run(document: &Value) -> Run {
    let lines = [(
        "retained",
        retained().replace("authority restart", "authority fixture"),
    )];
    lined("CR-1", document, &lines)
}

#[test]
fn null_declared_legs_leave_repeats_off_them_unnamed() {
    let mut c = Campaigns::new("new/null_declared_legs_beside_repeats_off_them");
    let document = filled();
    let mut nulled = filled();
    object_of(member_mut(member_mut(&mut nulled, "packages"), "interface"))
        .insert("legs", Value::Null);
    let changed: Vec<Value> = (1..=2)
        .map(|repeat| c.run(repeat, &off_legs_run(&document)))
        .collect();
    let free = c.judge("CR-1", changed.clone(), &nulled);
    assert!(reasons(&free).is_empty());
    let declared = c.judge("CR-1", changed, &document);
    assert_eq!(reasons(&declared), [off_legs(1), off_legs(2)]);
    c.finished();
}

#[test]
fn a_missing_repeat_and_an_admitted_repeats_reason_keep_their_order_before_the_safety_gap() {
    let mut c =
        Campaigns::new("new/a_missing_repeat_beside_an_admitted_repeats_reason_and_a_safety_gap");
    let document = filled();
    let mut refused = run("CR-1", &document);
    refused.credited = false;
    let short = [("safety", safety("CR-1", &["i-1"]))];
    let missed = |repeat: u64| {
        format!("repeat {repeat} is missing evidence and the campaign records no stop at it")
    };
    let gap =
        "the admitted runs bind ['vol-1'], which the safety manifest lists neither as creates nor \
               as standing"
            .to_owned();
    let missing_first = c.run(1, &refused);
    let odd_second = c.run(2, &off_legs_run(&document));
    let first = with_fields("CR-1", vec![missing_first, odd_second], &short);
    let before = c.judged(&document, &first);
    assert_eq!(reasons(&before), [missed(1), off_legs(2), gap.clone()]);
    let odd_first = c.run(1, &off_legs_run(&document));
    let missing_second = c.run(2, &refused);
    let second = with_fields("CR-1", vec![odd_first, missing_second], &short);
    let after = c.judged(&document, &second);
    assert_eq!(reasons(&after), [off_legs(1), missed(2), gap]);
    c.finished();
}

fn bound_to(section: &mut crate::json::Object, instance: &str, volume: &str) {
    section.insert("host", object([("instance", string(instance))]));
    mappings(section).insert("volume", string(volume));
}

#[test]
fn the_safety_gaps_read_each_admitted_repeats_host_and_volume() {
    let mut c = Campaigns::new("new/repeats_that_bind_other_hosts_and_volumes");
    let document = filled();
    let edits: [fn(&mut crate::json::Object); 3] = [
        |section| bound_to(section, "i-1", "vol-1"),
        |section| bound_to(section, "i-2", "vol-2"),
        |section| bound_to(section, "i-3", "vol-3"),
    ];
    let runs: Vec<Value> = edits
        .into_iter()
        .zip(1_u64..)
        .map(|(edit, repeat)| c.run(repeat, &edited(&document, edit)))
        .collect();
    let standing =
        |names: &[&str]| with_fields("CR-1", runs.clone(), &[("safety", safety("CR-1", names))]);
    let declared = "the campaign ran 3 repeats, not the declared 2";
    let unlisted = c.judged(&document, &standing(&[]));
    assert_eq!(
        reasons(&unlisted),
        [
            declared,
            "the admitted runs bind ['i-1', 'i-2', 'i-3', 'vol-1', 'vol-2', 'vol-3'], which the \
             safety manifest lists neither as creates nor as standing"
        ]
    );
    let every_binding = ["i-1", "i-2", "i-3", "vol-1", "vol-2", "vol-3"];
    let listed_all = c.judged(&document, &standing(&every_binding));
    assert_eq!(reasons(&listed_all), [declared]);
    c.finished();
}

#[test]
fn a_receipt_nested_past_the_interpreters_recursion_is_admitted() {
    let mut c = Campaigns::new("new/a_receipt_nested_past_the_interpreters_recursion");
    let mut nested = |depth: usize| {
        let (first, written) = c.write(1, &Run::new("CR-1"));
        let data = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
        let body = data.strip_suffix('}').expect("the receipt is an object");
        let deep = format!(
            "{body}, \"deep\": {}{}}}",
            "[".repeat(depth),
            "]".repeat(depth)
        );
        rewrite(&written.receipt, deep.as_bytes());
        first
    };
    let deep = nested(999);
    let shallow = nested(900);
    let deeper = nested(1000);
    let (receipt, recorded) =
        c.judged_apart(&manifest(), &shaped(&[("runs", Value::Array(vec![deep]))]));
    let refused = listed(at(recorded, "repeats"));
    assert!(
        refused[0].starts_with("Refusal: receipt {dir}/CR-1-1-0/receipt.json is not JSON: "),
        "{refused:?}"
    );
    assert_eq!(
        listed(at(recorded, "reasons")),
        ["repeat 1 is missing evidence and the campaign records no stop at it"]
    );
    assert!(missing(&receipt, 0).is_empty());
    assert_eq!(
        *at(&receipt, "repeats.0.run"),
        string(&format!("{}-CR-1-r1", campaign("CR-1")))
    );
    assert!(reasons(&receipt).is_empty());
    assert_eq!(verdicts_of(&receipt), passing());
    uncredited(&receipt, "inconclusive");
    let control = c.judged(
        &manifest(),
        &shaped(&[("runs", Value::Array(vec![shallow]))]),
    );
    assert_eq!(*at(&receipt, "identity"), *at(&control, "identity"));
    let refused = c.judged(
        &manifest(),
        &shaped(&[("runs", Value::Array(vec![deeper]))]),
    );
    let head = format!(
        "Refusal: receipt {}/CR-1-1-2/receipt.json is not JSON: ",
        c.directory()
    );
    let cut = missing(&refused, 0);
    assert!(cut.starts_with(&head) && cut.len() > head.len(), "{cut}");
    assert_eq!(verdicts_of(&refused), every("inconclusive"));
    c.finished();
}

#[test]
fn the_stop_roster_is_read_as_a_list_and_faults_on_another_kind() {
    let document = manifest();
    let reason = roster(&document)[0].clone();
    let value = shaped(&[("stopped", stop(1, &reason))]);
    let Value::Object(packages) = at(&document, "packages.packages") else {
        panic!("the packages are an object");
    };
    let (shape, _) = super::shaped(&value, packages).expect("the campaign is shaped");
    let Value::Object(mut interface) = at(&document, "packages.interface").clone() else {
        panic!("the interface is an object");
    };
    let expected = Text::from(campaign("CR-1"));
    let listed_roster = super::campaign_reasons(&shape, &expected, &interface, "interface")
        .expect("a roster list reads");
    assert_eq!(
        listed_roster,
        [
            Text::from(format!("the campaign stopped at repeat 1: {reason}")),
            Text::from("the campaign stopped at repeat 1 and ran 0"),
        ]
    );
    interface.insert("stop", string(&reason));
    let refusal = super::campaign_reasons(&shape, &expected, &interface, "interface")
        .expect_err("a roster text faults");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.to_string(),
        format!("interface.stop is no list: '{reason}'")
    );
}

#[test]
fn the_rows_held_under_a_case_are_its_calls_in_order_and_nothing_else() {
    let rows = |keys: &[&str]| {
        let mut rows = crate::json::Object::new();
        for key in keys {
            rows.insert(*key, Value::Null);
        }
        rows
    };
    let calls = ["0", "1"];
    let exact = rows(&["g/0", "g/1", "gx/0", "new/g/0", "h/2"]);
    assert_eq!(calls_held(&exact, "g"), calls);
    for stray in ["g/3", "g/x", "g/1/0"] {
        let held = rows(&["g/0", "g/1", stray]);
        assert_ne!(calls_held(&held, "g"), calls, "{stray}");
    }
    let skipped = rows(&["g/0", "g/2"]);
    assert_ne!(calls_held(&skipped, "g"), calls);
}

#[test]
#[should_panic(expected = "a recorded key is no UTF-8 text: 'g/\\ud800'")]
fn a_recorded_key_with_a_lone_surrogate_fails_the_rows_held() {
    let mut rows = crate::json::Object::new();
    rows.insert("g/0", Value::Null);
    rows.insert(surrogate("g/"), Value::Null);
    calls_held(&rows, "g");
}

/// One admitted repeat whose identity holds 100,000 characters of U+007F, which the sorted JSON line
/// writes as six bytes each. `judge` asks the allocator for 3,000,124 bytes on this campaign; with the
/// identity's sorted line made at the first admission it asks for 6,297,308, so the bound of 4,500,000
/// fails where `judge` writes that line before a second admitted repeat needs it.
#[test]
fn one_admitted_repeat_leaves_its_identitys_sorted_line_unwritten() {
    let mut c = Campaigns::new("one-admitted-repeat");
    let document = filled();
    let only = c.run(
        1,
        &edited(&document, |section| {
            section.insert(
                "toolchain",
                object([("rustc", string(&"\u{7f}".repeat(100_000)))]),
            );
        }),
    );
    let campaign = Value::Object(campaign_of("CR-1", vec![only]));
    let (receipt, bytes) = crate::heap::asked(|| {
        super::judge(
            &document,
            &Text::from(DIGEST),
            &campaign,
            &stand_in,
            None,
            &Text::from("a".repeat(64)),
        )
    });
    let receipt = receipt.expect("the campaign is judged");
    assert!(missing(&receipt, 0).is_empty());
    assert_eq!(
        *at(&receipt, "identity.toolchain.rustc"),
        string(&"\u{7f}".repeat(100_000))
    );
    assert!(bytes < 4_500_000, "judge asked for {bytes} bytes");
}

#[test]
fn a_receipt_whose_value_finds_no_room_makes_its_repeat_missing_and_the_next_is_admitted() {
    let mut c = Campaigns::new("an-unfit-receipt");
    let (first, written) = c.write(1, &Run::new("CR-1"));
    let receipt = std::fs::read_to_string(&written.receipt).expect("the receipt reads");
    let runs = [first, c.run(2, &Run::new("CR-1"))];
    let judged = |limit: usize| {
        let campaign = shaped(&[("runs", Value::Array(runs.to_vec()))]);
        let (document, digest) = (manifest(), Text::from(DIGEST));
        let judge_sha256 = Text::from("a".repeat(64));
        limited(limit, || {
            super::judge(
                &document,
                &digest,
                &campaign,
                &stand_in,
                None,
                &judge_sha256,
            )
        })
        .expect("the campaign is judged")
    };
    let unheld = "repeat 1 is missing evidence and the campaign records no stop at it";
    let fitting = judged(UNFIT_LIMIT);
    assert_eq!(missing(&fitting, 0), "", "the receipt without its padding");
    rewrite(&written.receipt, padded(&receipt, "pad").as_bytes());
    let unfit = judged(UNFIT_LIMIT);
    assert_eq!(missing(&unfit, 0), "MemoryError: ");
    assert!(has(&unfit, unheld), "{:?}", reasons(&unfit));
    assert!(missing(&unfit, 1).is_empty());
    assert!(member(at(&unfit, "repeats.1"), "verdicts").is_some());
    let control = judged(usize::MAX);
    assert_eq!(missing(&control, 0), "");
    assert!(!has(&control, unheld), "{:?}", reasons(&control));
    assert_eq!(
        json::line(at(&unfit, "repeats.1")),
        json::line(at(&control, "repeats.1"))
    );
}

/// The `missing` member of a repeat whose admission ended in the marked fault is built by requests
/// that can fail. Under a limit of 0, which refuses the first request whatever it asks, and under
/// a limit one byte below the key and below the reason, `unadmitted` returns
/// the marked fault behind that one refused request and leaves the entry without the member. The
/// insert asks nothing: the entry holds `repeat` and `run` in its room of four. With no limit the
/// member holds `MemoryError: `. A fault that is not marked gives its sentence, and an empty
/// sentence gives the empty text: the mark selects the words, and the sentence does not.
#[test]
fn a_missing_member_of_a_marked_fault_passes_the_mark_on_where_it_finds_no_room() {
    let entry = || {
        let mut entry = json::Object::new();
        entry.insert("repeat", Value::Integer(json::Integer::from(1_u64)));
        entry.insert("run", Value::String(Text::from("c-p-r1")));
        entry
    };
    for (name, request) in [("the first request", 1), ("the key", 8), ("the reason", 13)] {
        let mut held = entry();
        let (outcome, refused) = limited(request - 1, || {
            crate::heap::refusals(|| super::unadmitted(&mut held, &Refusal::unfit()))
        });
        assert!(outcome.is_err_and(|fault| fault.is_unfit()), "{name}");
        assert_eq!(refused, 1, "{name}: refused requests");
        assert_eq!(held, entry(), "{name}: the entry");
    }
    for (refusal, missing) in [
        (Refusal::unfit(), "MemoryError: "),
        (Refusal::fault(Text::from("no receipt")), "no receipt"),
        (Refusal::fault(Text::from("")), ""),
    ] {
        let mut held = entry();
        super::unadmitted(&mut held, &refusal).expect("the member fits");
        assert_eq!(
            json::line(&Value::Object(held)),
            format!(r#"{{"repeat": 1, "run": "c-p-r1", "missing": "{missing}"}}"#)
        );
    }
}
