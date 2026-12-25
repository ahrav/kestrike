//! Each row of `recorded_frame.json` edits the committed records. A row of `reordered` passes with
//! the committed records' open items; every other row holds the refusal that a check of the edited
//! records gives, with `{qualification}`, `{found}` and `{fixed}` for the digests that depend on the
//! case's inputs.

use super::check;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::frame_support::{
    POPULATION, POPULATION_BYTES, Tree, anchors, at_path, expected, integer, name, next_version,
    producer_at, qualification, records, refused, rows, searched, text_value, written,
};
use crate::measurement_frame::measure_support::scored;
use crate::measurement_frame::records::{Record, RecordKind, Records, canonical, pin};
use crate::measurement_frame::records_support::{build, committed, object};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::{check_frame, check_policy, check_statistics};
use crate::paths::tests::Scratch;
use crate::python::{hexdigest, repr, str_of};
use crate::text::{Text, text};

const REPORT: &str = "crates/kestrike/src/storage/volume/report.rs";
const RECORDS_RS: &str = "crates/kestrike/src/failover/records.rs";
const PREFIXED: &str = "pub fn judge_runs_of_the_case";

const PLANTED: [(&str, &[u8]); 5] = [
    ("crates/kestrike/tests/bind_cli.rs", b"fn scratch() {}\n"),
    (
        "crates/kestrike/src/net/world_tests/boundary.rs",
        b"fn profile() {}\n",
    ),
    ("scripts/test-hit-gate.rs", b"pub fn filled() {}\n"),
    (
        "crates/kestrike/src/storage/volume/warm_sim_tests.rs",
        b"pub struct TenureA;\n",
    ),
    (
        "crates/kestrike/src/failover/report/tests.rs",
        b"fn abandoned() {}\n",
    ),
];

const REPLIED: [(&str, &str); 3] = [
    (REPORT, "gated\titem\tpub(crate) fn refuse_recovery_io"),
    (RECORDS_RS, "gated\titem\tconst NAMESPACE"),
    (REPORT, "production\titem\tpub fn judge_runs_of_the_case"),
];

fn planted() -> Tree {
    Tree::committed(&REPLIED, &PLANTED)
}

fn checked(
    sources: &mut Sources,
    built: &(Records, Value),
    qualification: &Value,
) -> Result<Vec<Text>, Refusal> {
    check(sources, &built.0, &built.1, qualification, None)
}

fn without(items: &[String], removed: &[&str]) -> Vec<String> {
    for item in removed {
        let count = items.iter().filter(|found| found == item).count();
        assert_eq!(count, 1, "{item:?} stands once in {items:?}");
    }
    items
        .iter()
        .filter(|item| !removed.contains(&item.as_str()))
        .cloned()
        .collect()
}

fn open(found: Result<Vec<Text>, Refusal>, name: &str) -> Vec<String> {
    found
        .unwrap_or_else(|refusal| panic!("{name}: the records check: {refusal}"))
        .iter()
        .map(Text::to_string)
        .collect()
}

fn set(document: &mut Value, path: &[&str], value: Value) {
    let (last, parents) = path.split_last().expect("a path names a member");
    at_path(document, parents).insert(*last, value);
}

fn whole(sources: &mut Sources, row: &Value, qualification: &Value) -> String {
    let built = records(row);
    let found = refused(
        check(sources, &built.0, &built.1, qualification, None),
        &name(row),
    );
    assert_eq!(found, expected(row, qualification), "{}", name(row));
    found
}

#[test]
fn the_committed_records_check_and_list_their_null_inputs_and_provisional_choices() {
    let (records, log) = committed();
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let found = check(&mut sources, records, log, &qualification, None)
        .unwrap_or_else(|refusal| panic!("the committed records check: {refusal}"));
    let frame = records.get(RecordKind::Frame).document();
    let mut expected = check_frame(&mut sources, frame, &qualification)
        .unwrap_or_else(|refusal| panic!("the committed frame checks: {refusal}"));
    let envelope = members(members(frame).get("envelope").expect("an envelope"));
    let mut nulls: Vec<Text> = envelope
        .iter()
        .filter(|(_, value)| matches!(value, Value::Null))
        .map(|(key, _)| text!("the envelope declares no ", key))
        .collect();
    let manifest = members(members(frame).get("population").expect("a population")).get("manifest");
    assert!(
        matches!(manifest, Some(Value::Null)),
        "the committed frame names a population manifest {manifest:?}, and the tree holds no file \
         for it"
    );
    nulls.push(Text::from("the frame names no frozen population manifest"));
    assert_eq!(expected, nulls);
    let statistics = check_statistics(records.get(RecordKind::Statistics).document())
        .expect("the committed statistics check");
    let policy = check_policy(records).expect("the committed policy checks");
    assert!(!statistics.is_empty() && !policy.is_empty());
    expected.extend(statistics);
    expected.extend(policy);
    assert_eq!(found, expected);
}

fn unit_of(name: &str) -> Value {
    members(
        members(
            members(committed().0.get(RecordKind::Frame).document())
                .get("fields")
                .expect("fields"),
        )
        .get(name)
        .expect("the field"),
    )
    .get("unit")
    .expect("a unit")
    .clone()
}

#[test]
fn a_policy_version_that_declares_a_normalization_and_its_unit_checks() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let undeclared = |policy: &mut Value, name: &str| {
        set(policy, &["outcomes", name, "normalization"], Value::Null);
        set(policy, &["outcomes", name, "unit"], unit_of(name));
    };
    let control = |policy: &mut Value| {
        next_version(policy);
        undeclared(policy, "first_safe_hit");
        undeclared(policy, "rto");
    };
    let baseline = open(
        checked(
            &mut sources,
            &build(None, None, Some(&control), true),
            &qualification,
        ),
        "a null normalization",
    );
    let revise = |policy: &mut Value| {
        next_version(policy);
        undeclared(policy, "first_safe_hit");
        set(
            policy,
            &["outcomes", "rto", "normalization"],
            text_value("per recovered object"),
        );
        set(policy, &["outcomes", "rto", "unit"], text_value("s/object"));
    };
    let declared = build(None, None, Some(&revise), true);
    let found = open(
        checked(&mut sources, &declared, &qualification),
        "a declared normalization",
    );
    assert!(found.contains(&"first_safe_hit declares no normalization".to_owned()));
    assert_eq!(
        found,
        without(&baseline, &["rto declares no normalization"])
    );
    let rename = |policy: &mut Value| {
        next_version(policy);
        set(policy, &["outcomes", "rto", "normalization"], Value::Null);
        set(policy, &["outcomes", "rto", "unit"], text_value("ms"));
    };
    let sentence = refused(
        checked(
            &mut sources,
            &build(None, None, Some(&rename), true),
            &qualification,
        ),
        "a renamed unit",
    );
    assert_eq!(
        sentence,
        format!(
            "malformed measurement records: outcome rto's unit 'ms' is not its field's {}, yet \
             it names no normalization",
            repr(&unit_of("rto"))
        )
    );
}

#[test]
fn each_null_edge_threshold_is_an_open_item() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let revise = |policy: &mut Value| {
        next_version(policy);
        for quantile in ["p50", "p90", "p99"] {
            set(policy, &["request_tail_edge_ms", quantile], Value::Null);
        }
        set(policy, &["request_tail_edge_ms", "p999"], Value::Float(4.0));
        set(policy, &["h", "edge", "p50"], text_value("p90_ms"));
        set(policy, &["h", "edge", "p999"], text_value("p99_ms"));
    };
    let found = open(
        checked(
            &mut sources,
            &build(None, None, Some(&revise), true),
            &qualification(),
        ),
        "two thresholds",
    );
    let edges: Vec<&String> = found
        .iter()
        .filter(|item| item.contains("edge threshold"))
        .collect();
    let wanted: Vec<String> = ["p50", "p90", "p99"]
        .iter()
        .map(|q| format!("the request tail declares no edge threshold for {q}"))
        .collect();
    assert_eq!(edges, wanted.iter().collect::<Vec<_>>());
}

fn accept(statistics: &mut Value) {
    set(
        statistics,
        &["familywise_alpha", "status"],
        text_value("accepted"),
    );
}

fn provisional(statistics: &mut Value) {
    set(
        statistics,
        &["familywise_alpha", "value"],
        Value::Float(0.05),
    );
    for name in ["familywise_alpha", "power"] {
        set(statistics, &[name, "status"], text_value("provisional"));
    }
}

fn provisional_then(edit: impl Fn(&mut Value)) -> impl Fn(&mut Value) {
    move |statistics: &mut Value| {
        provisional(statistics);
        edit(statistics);
    }
}

fn version_of(records: &Records, kind: RecordKind) -> String {
    str_of(
        members(records.get(kind).document())
            .get("version")
            .expect("a version"),
    )
    .to_string()
}

fn logged(log: &Value, kind: RecordKind, entry: Value) -> Value {
    let mut log = log.clone();
    let Value::Array(entries) = object(&mut log)
        .get_mut(kind.name())
        .expect("the log lists the kind")
    else {
        panic!("a kind's entries are an array");
    };
    entries.push(entry);
    log
}

#[test]
fn accepting_the_provisional_alpha_takes_a_new_logged_version() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let (base, base_log) = build(None, Some(&provisional), None, true);
    let baseline = open(
        check(&mut sources, &base, &base_log, &qualification, None),
        "a provisional alpha",
    );
    let alpha = baseline
        .iter()
        .find(|item| item.starts_with("familywise_alpha"))
        .cloned()
        .expect("the provisional alpha is an open item");
    let (unlogged, _) = build(None, Some(&provisional_then(accept)), None, false);
    let sentence = refused(
        check(&mut sources, &unlogged, &base_log, &qualification, None),
        "an unlogged acceptance",
    );
    let before = format!(
        "malformed measurement records: statistics version {} with SHA-256 ",
        version_of(&base, RecordKind::Statistics)
    );
    assert!(sentence.starts_with(&before), "{sentence}");
    assert!(
        sentence[before.len()..].contains(" is not its last logged"),
        "{sentence}"
    );
    assert_eq!(
        sentence,
        format!(
            "{before}{} is not its last logged revision",
            unlogged.get(RecordKind::Statistics).sha256()
        )
    );
    let revise = provisional_then(|statistics: &mut Value| {
        accept(statistics);
        next_version(statistics);
    });
    let (records, _) = build(None, Some(&revise), None, true);
    let statistics_pin = pin(&records, RecordKind::Statistics).expect("a pin");
    let log = logged(&base_log, RecordKind::Statistics, statistics_pin);
    let sentence = refused(
        check(&mut sources, &records, &log, &qualification, None),
        "a policy behind the statistics",
    );
    let before = format!(
        "malformed measurement records: policy version {} with SHA-256 ",
        version_of(&base, RecordKind::Policy)
    );
    assert!(sentence.starts_with(&before), "{sentence}");
    assert!(
        sentence[before.len()..].contains(" is not its last logged"),
        "{sentence}"
    );
    assert_eq!(
        sentence,
        format!(
            "{before}{} is not its last logged revision",
            records.get(RecordKind::Policy).sha256()
        )
    );
    let (records, _) = build(None, Some(&revise), Some(&next_version), true);
    let mut log = base_log.clone();
    for kind in [RecordKind::Statistics, RecordKind::Policy] {
        log = logged(&log, kind, pin(&records, kind).expect("a pin"));
    }
    let found = open(
        check(
            &mut sources,
            &records,
            &log,
            &qualification,
            Some(&base_log),
        ),
        "an accepted alpha",
    );
    let power = str_of(
        members(
            members(records.get(RecordKind::Statistics).document())
                .get("power")
                .expect("power"),
        )
        .get("value")
        .expect("a value"),
    );
    assert!(found.contains(&format!(
        "power {power} is provisional, so every result is discovery, not powered confirmation"
    )));
    assert_eq!(found, without(&baseline, &[alpha.as_str()]));
}

#[test]
fn a_log_that_rewrites_an_earlier_entry_is_refused_against_the_base_log() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let (records, log) = committed();
    let (_, base_log) = build(None, Some(&provisional), None, true);
    let built = build(None, Some(&provisional_then(accept)), None, true);
    open(
        checked(&mut sources, &built, &qualification),
        "a relogged acceptance",
    );
    let sentence = refused(
        check(
            &mut sources,
            &built.0,
            &built.1,
            &qualification,
            Some(&base_log),
        ),
        "a rewritten entry",
    );
    assert_eq!(
        sentence,
        "malformed measurement records: the statistics revisions rewrite or drop an entry the \
         earlier log holds"
    );
    let mut empty = Object::new();
    for kind in RecordKind::ALL {
        empty.insert(kind.name(), Value::Array(Vec::new()));
    }
    open(
        check(
            &mut sources,
            records,
            log,
            &qualification,
            Some(&Value::Object(empty)),
        ),
        "an empty earlier log",
    );
}

#[test]
fn each_malformed_record_is_refused_by_its_own_rule() {
    let tree = planted();
    let mut sources = tree.sources();
    let qualification = qualification();
    let rows = rows("malformed");
    assert_eq!(rows.len(), 128);
    for row in rows {
        let sentence = whole(&mut sources, row, &qualification);
        searched(row, &sentence);
    }
    let prefixed = producer_at(REPORT, PREFIXED);
    open(
        checked(
            &mut sources,
            &build(Some(&prefixed), None, None, true),
            &qualification,
        ),
        "the declaration the prefix begins",
    );
    for line in ["311", "320"] {
        let row = rows
            .iter()
            .find(|row| str_of(members(row).get("line").expect("a line")) == line)
            .expect("a row of the gated declaration");
        let edit = &items(&items(members(row).get("frame").expect("a frame edit"))[0])[2];
        let mut source = members(edit).clone();
        source.insert("kind", text_value("campaign"));
        source.insert("computation", text_value("a scratch computation"));
        let campaign = move |frame: &mut Value| {
            set(
                frame,
                &["fields", "held_capacity", "sources", "hardware"],
                Value::Object(source.clone()),
            );
        };
        open(
            checked(
                &mut sources,
                &build(Some(&campaign), None, None, true),
                &qualification,
            ),
            &format!("a campaign on the gated declaration of {}", name(row)),
        );
    }
}

#[test]
fn the_envelope_must_match_the_qualifications_recovery_counts() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let mut qualification = qualification();
    set(&mut qualification, &["recovery", "n_max"], integer(1 << 25));
    let pinned = canonical(&qualification);
    let edit = |frame: &mut Value| {
        set(frame, &["envelope", "n_max"], integer(1 << 24));
        set(
            frame,
            &["hit_gate", "qualification_sha256"],
            text_value(&pinned),
        );
    };
    let sentence = refused(
        checked(
            &mut sources,
            &build(Some(&edit), None, None, true),
            &qualification,
        ),
        "another n_max",
    );
    let e_max = str_of(
        members(members(&qualification).get("recovery").expect("recovery"))
            .get("e_max")
            .expect("e_max"),
    );
    assert_eq!(
        sentence,
        format!(
            "malformed measurement records: the envelope's n_max and e_max differ from the \
             qualification's 33554432 and {e_max}"
        )
    );
}

fn decimal(hex: &str) -> Integer {
    hex.chars().fold(Integer::from(0_u64), |value, digit| {
        let digit = Integer::from(u64::from(digit.to_digit(16).expect("a hexadecimal digit")));
        let mut terms = vec![&value; 16];
        terms.push(&digit);
        Integer::sum(terms).expect("the integer is in range")
    })
}

fn entry(log: &Value, kind: RecordKind, at: usize) -> &Object {
    members(&items(members(log).get(kind.name()).expect("the kind's entries"))[at])
}

fn sha256_of(entry: &Object) -> String {
    match entry.get("sha256") {
        Some(Value::String(digest)) => digest.to_string(),
        other => panic!("an entry's digest is a text, not {other:?}"),
    }
}

#[test]
fn the_log_and_records_refuse_loose_types() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let (records, log) = committed();
    let mut integer_digest = log.clone();
    let mut first = Object::new();
    first.insert("version", integer(1));
    let digits = decimal(&sha256_of(entry(log, RecordKind::Policy, 0)));
    first.insert("sha256", Value::Integer(digits));
    object(&mut integer_digest).insert("policy", Value::Array(vec![Value::Object(first)]));
    let sentence = refused(
        check(&mut sources, records, &integer_digest, &qualification, None),
        "an integer digest",
    );
    assert_eq!(
        sentence,
        "malformed measurement records: policy revisions are not versions 1 to n with their digests"
    );
    let mut true_version = log.clone();
    let mut first = Object::new();
    first.insert("version", Value::Bool(true));
    first.insert(
        "sha256",
        text_value(&sha256_of(entry(log, RecordKind::Frame, 0))),
    );
    object(&mut true_version).insert("frame", Value::Array(vec![Value::Object(first)]));
    let sentence = refused(
        check(&mut sources, records, &true_version, &qualification, None),
        "a version of true",
    );
    assert_eq!(
        sentence,
        "malformed measurement records: frame revisions are not versions 1 to n with their digests"
    );
    for kind in RecordKind::ALL {
        let edited = Records::of(RecordKind::ALL.map(|each| {
            let record = records.get(each);
            let mut document = record.document().clone();
            if each == kind {
                set(&mut document, &["version"], Value::Bool(true));
            }
            Record::of(document, record.sha256().to_owned())
        }));
        let sentence = refused(
            check(&mut sources, &edited, log, &qualification, None),
            kind.name(),
        );
        let before = format!(
            "malformed measurement records: {} version True with SHA-256 {} ",
            kind.name(),
            records.get(kind).sha256()
        );
        assert!(sentence.starts_with(&before), "{sentence}");
        assert_eq!(sentence, format!("{before}is not its last logged revision"));
    }
}

#[test]
fn a_policy_pin_off_either_record_is_refused() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let (_, log) = committed();
    for kind in [RecordKind::Frame, RecordKind::Statistics] {
        let edit = |policy: &mut Value| {
            set(
                policy,
                &[kind.name(), "sha256"],
                text_value(&"0".repeat(64)),
            )
        };
        let (records, _) = build(None, None, Some(&edit), false);
        let mut relogged = log.clone();
        let Some(Value::Array(entries)) = object(&mut relogged).get_mut("policy") else {
            panic!("the log lists the policy");
        };
        *entries.last_mut().expect("a policy entry") =
            pin(&records, RecordKind::Policy).expect("a pin");
        let sentence = refused(
            check(&mut sources, &records, &relogged, &qualification, None),
            kind.name(),
        );
        let committed_pin = pin(&committed().0, kind).expect("a pin");
        assert_eq!(
            sentence,
            format!(
                "malformed measurement records: the policy names another {} version than the \
                 committed one, {}",
                kind.name(),
                repr(&committed_pin)
            )
        );
    }
}

fn manifested(path: &str, sha256: &str, workload: &str) -> impl Fn(&mut Value) {
    let (path, sha256, workload) = (path.to_owned(), sha256.to_owned(), workload.to_owned());
    move |frame: &mut Value| {
        let mut manifest = Object::new();
        manifest.insert("path", text_value(&path));
        manifest.insert("sha256", text_value(&sha256));
        set(frame, &["population", "manifest"], Value::Object(manifest));
        set(
            frame,
            &["envelope", "workload_sha256"],
            text_value(&workload),
        );
    }
}

fn unmanifested(frame: &mut Value) {
    set(frame, &["population", "manifest"], Value::Null);
    set(frame, &["envelope", "workload_sha256"], Value::Null);
}

#[test]
fn a_population_manifest_resolves_to_the_envelopes_workload_digest() {
    let tree = Tree::committed(&[], &[(POPULATION, POPULATION_BYTES)]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let sha = hexdigest(POPULATION_BYTES);
    let (zeros, ones) = ("0".repeat(64), "1".repeat(64));
    let baseline = open(
        checked(
            &mut sources,
            &build(Some(&unmanifested), None, None, true),
            &qualification,
        ),
        "no population manifest",
    );
    let (unframed, unenveloped) = (
        "the frame names no frozen population manifest",
        "the envelope declares no workload_sha256",
    );
    for item in [unframed, unenveloped] {
        assert!(baseline.contains(&item.to_owned()), "{item}");
    }
    let matching = manifested(POPULATION, &sha, &sha);
    let found = open(
        checked(
            &mut sources,
            &build(Some(&matching), None, None, true),
            &qualification,
        ),
        "matching",
    );
    let wanted: Vec<String> = baseline
        .iter()
        .filter(|item| *item != unenveloped)
        .map(|item| {
            if item == unframed {
                "no check here validates the population manifest's contents against its manifest \
                 fields"
                    .to_owned()
            } else {
                item.clone()
            }
        })
        .collect();
    assert_eq!(found, wanted);
    let target = tree.root().join(POPULATION);
    for (name, edit, wanted) in [
        (
            "off its digest",
            manifested(POPULATION, &zeros, &zeros),
            format!(
                "the population manifest does not resolve: population manifest {} is not the \
                 file its SHA-256 names",
                Text::from_os(target.as_os_str()).repr()
            ),
        ),
        (
            "off the workload digest",
            manifested(POPULATION, &sha, &ones),
            "the population manifest's digest is not the envelope's workload_sha256".to_owned(),
        ),
    ] {
        let sentence = refused(
            checked(
                &mut sources,
                &build(Some(&edit), None, None, true),
                &qualification,
            ),
            name,
        );
        assert_eq!(
            sentence,
            format!("malformed measurement records: {wanted}"),
            "{name}"
        );
    }
    let unworked = |frame: &mut Value| {
        matching(frame);
        set(frame, &["envelope", "workload_sha256"], Value::Null);
    };
    let sentence = refused(
        checked(
            &mut sources,
            &build(Some(&unworked), None, None, true),
            &qualification,
        ),
        "a null workload digest",
    );
    assert_eq!(
        sentence,
        "malformed measurement records: the population manifest's digest is not the envelope's \
         workload_sha256"
    );
}

#[test]
fn a_population_manifest_outside_the_repository_is_refused() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let outside = tree
        .root()
        .parent()
        .expect("the tree has a parent")
        .join("outside");
    written(&outside, b"population\n");
    let sha = hexdigest(b"population\n");
    for path in [
        outside
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned(),
        "../outside".to_owned(),
    ] {
        let edit = manifested(&path, &sha, &sha);
        let sentence = refused(
            checked(
                &mut sources,
                &build(Some(&edit), None, None, true),
                &qualification,
            ),
            &path,
        );
        let before = "malformed measurement records: the population manifest ";
        assert!(sentence.starts_with(before), "{sentence}");
        assert!(
            sentence[before.len()..].ends_with(" is outside the repository"),
            "{sentence}"
        );
        assert_eq!(
            sentence,
            format!("{before}does not resolve: path {path} is outside the repository")
        );
    }
}

#[test]
fn an_absent_population_manifest_is_refused_with_its_reason() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let sha = "0".repeat(64);
    let edit = manifested("population/absent.json", &sha, &sha);
    let sentence = refused(
        checked(
            &mut sources,
            &build(Some(&edit), None, None, true),
            &qualification(),
        ),
        "an absent manifest",
    );
    let before = "malformed measurement records: the population manifest does not resolve: path \
                  population/absent.json does not resolve: ";
    assert!(sentence.starts_with(before), "{sentence}");
    assert!(sentence.len() > before.len(), "{sentence}");
}

#[test]
fn the_population_item_takes_its_form_from_the_manifest() {
    let tree = Tree::committed(&[], &[(POPULATION, POPULATION_BYTES)]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let mut frame_items = |built: &(Records, Value)| {
        let found = check_frame(
            &mut sources,
            built.0.get(RecordKind::Frame).document(),
            &qualification,
        );
        open(found, "the frame")
            .last()
            .cloned()
            .expect("the population's item")
    };
    assert_eq!(
        frame_items(&build(Some(&unmanifested), None, None, true)),
        "the frame names no frozen population manifest"
    );
    let sha = hexdigest(POPULATION_BYTES);
    let matching = manifested(POPULATION, &sha, &sha);
    assert_eq!(
        frame_items(&build(Some(&matching), None, None, true)),
        "no check here validates the population manifest's contents against its manifest fields"
    );
}

#[test]
fn the_comparison_definition_is_refused_off_its_rules() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let rows = rows("comparison");
    assert_eq!(rows.len(), 8);
    for row in rows {
        let sentence = whole(&mut sources, row, &qualification);
        searched(row, &sentence);
    }
}

#[test]
fn the_policy_owner_inputs_take_their_shapes_and_list_as_open_items() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let rows = rows("owner_inputs");
    assert_eq!(rows.len(), 2);
    for row in rows {
        let sentence = whole(&mut sources, row, &qualification);
        searched(row, &sentence);
    }
    let owned = |item: &String| {
        item.contains("foreground reservation") || item.contains("campaign authority")
    };
    let unowned = |policy: &mut Value| {
        set(policy, &["foreground_reservation"], Value::Null);
        set(policy, &["campaign_authority"], Value::Null);
    };
    let baseline = open(
        checked(
            &mut sources,
            &build(None, None, Some(&unowned), true),
            &qualification,
        ),
        "no owner inputs",
    );
    for word in ["foreground reservation", "campaign authority"] {
        assert!(baseline.iter().any(|item| item.contains(word)), "{word}");
    }
    let scored_records = scored(None, &["warm-takeover/idle"]);
    let found = open(
        checked(&mut sources, &scored_records, &qualification),
        "the scored records",
    );
    assert!(!found.iter().any(owned), "{found:?}");
    let control = open(
        checked(
            &mut sources,
            &scored(Some(&unowned), &["warm-takeover/idle"]),
            &qualification,
        ),
        "the scored records without owner inputs",
    );
    let notices: Vec<&str> = control
        .iter()
        .filter(|item| owned(item))
        .map(String::as_str)
        .collect();
    assert_eq!(notices.len(), 2, "{control:?}");
    assert_eq!(found, without(&control, &notices));
}

#[test]
fn the_four_checks_refuse_in_their_order() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let rows = rows("order");
    assert_eq!(rows.len(), 8);
    assert_eq!(name(&rows[0]), "the log alone");
    assert_eq!(name(&rows[1]), "the frame alone");
    assert_eq!(name(&rows[2]), "the statistics alone");
    let replies = tree.unread();
    assert!(!replies.is_empty());
    whole(&mut sources, &rows[0], &qualification);
    assert_eq!(tree.unread(), replies);
    whole(&mut sources, &rows[1], &qualification);
    assert_eq!(tree.unread(), replies);
    whole(&mut sources, &rows[2], &qualification);
    assert_eq!(tree.unread(), Vec::<String>::new());
    for row in rows {
        whole(&mut sources, row, &qualification);
    }
}

#[test]
fn the_earlier_of_two_failing_conditions_words_the_refusal() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let rows = rows("precedence");
    assert_eq!(rows.len(), 12);
    for row in rows {
        whole(&mut sources, row, &qualification);
    }
}

#[test]
fn each_condition_of_a_term_and_of_the_frame_refuses_alone() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let rows = rows("conditions");
    assert_eq!(rows.len(), 39);
    open(
        checked(&mut sources, committed(), &qualification),
        "the committed records",
    );
    for row in rows {
        whole(&mut sources, row, &qualification);
    }
}

#[test]
fn a_qualification_without_a_recovery_object_is_a_fault() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let mut without = qualification();
    object(&mut without).remove("recovery");
    let mut listed = qualification();
    set(&mut listed, &["recovery"], Value::Array(Vec::new()));
    for (name, qualification) in [
        ("no recovery", without.clone()),
        ("a recovery that is a list", listed),
        ("a qualification that is null", Value::Null),
    ] {
        let found = checked(&mut sources, committed(), &qualification);
        let refusal = found.expect_err(name);
        assert_eq!(refusal.kind(), Kind::Fault, "{name}: {refusal}");
        assert_eq!(
            refusal.sentence().to_string(),
            "the qualification holds no object under recovery"
        );
    }
    let off_type = |frame: &mut Value| set(frame, &["envelope", "iops"], text_value("fast"));
    let refusal = checked(
        &mut sources,
        &build(Some(&off_type), None, None, true),
        &without,
    )
    .expect_err("an off-type envelope value behind no recovery");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
    assert_eq!(
        refusal.sentence().to_string(),
        "the qualification holds no object under recovery"
    );
}

#[test]
fn the_committed_records_pass_on_the_trees_declarations_alone() {
    let qualification = qualification();
    let frame = committed().0.get(RecordKind::Frame).document();
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let paths = anchors(frame).len();
    assert!(paths > 0);
    assert_eq!(tree.unread().len(), paths);
    open(
        checked(&mut sources, committed(), &qualification),
        "the committed tree",
    );
    assert_eq!(tree.unread(), Vec::<String>::new());
    let planted = producer_at(REPORT, "pub struct PlantedProbe");
    let unplanted = producer_at(REPORT, "pub struct UnplantedProbe");
    let mut probed = frame.clone();
    planted(&mut probed);
    let tree = Tree::new(&probed, &[], &[]);
    let mut sources = tree.sources();
    open(
        checked(
            &mut sources,
            &build(Some(&planted), None, None, true),
            &qualification,
        ),
        "the planted probe",
    );
    let sentence = refused(
        checked(
            &mut sources,
            &build(Some(&unplanted), None, None, true),
            &qualification,
        ),
        "a probe the tree does not declare",
    );
    assert_eq!(
        sentence,
        format!(
            "malformed measurement records: held_capacity hardware source: {REPORT} declares no \
             'pub struct UnplantedProbe' outside test items"
        )
    );
}

/// `check` refuses a frame whose `held_capacity` hardware source is a producer on a path that ends
/// in `.py`, at that field and with the sentence on a Python file, with the file the tree plants
/// there and with the file removed, and replies of the tree stay unread behind the refused field.
/// A check that passed over such a producer would return its open items and read every reply, and
/// one that judged the file or the path's lookup would word the refusal otherwise for one of the
/// two. The same producer on `scripts/held.rs` passes and leaves no reply unread.
#[test]
fn a_producer_on_a_python_path_is_refused_at_its_field_whether_or_not_its_file_exists() {
    let qualification = qualification();
    let built = |path: &str| build(Some(&producer_at(path, "pub held_units")), None, None, true);
    let tree = Tree::new(&anchored_at("scripts/held.py"), &[], &[]);
    let file = tree.root().join("scripts/held.py");
    for (kept, wrong) in [
        (true, "judges the file there"),
        (false, "looks up the missing file"),
    ] {
        if !kept {
            std::fs::remove_file(&file).expect("the file is removed");
        }
        let sentence = refused(
            checked(
                &mut tree.sources(),
                &built("scripts/held.py"),
                &qualification,
            ),
            "a producer on a Python path",
        );
        assert_eq!(
            sentence,
            "malformed measurement records: held_capacity hardware source: source \
             scripts/held.py is a Python file, and this check reads Rust sources alone",
            "a check that {wrong} words the refusal otherwise"
        );
        assert!(
            !tree.unread().is_empty(),
            "a check that passes over the producer reads the replies behind its field"
        );
    }
    let tree = Tree::new(&anchored_at("scripts/held.rs"), &[], &[]);
    open(
        checked(
            &mut tree.sources(),
            &built("scripts/held.rs"),
            &qualification,
        ),
        "the producer on a Rust path",
    );
    assert_eq!(tree.unread(), Vec::<String>::new());
}

#[test]
fn each_part_of_a_compound_condition_refuses_alone() {
    let tree = Tree::committed(&[], &[(POPULATION, POPULATION_BYTES)]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let rows = rows("parts");
    assert_eq!(rows.len(), 69);
    for row in rows {
        whole(&mut sources, row, &qualification);
    }
}

#[test]
fn keys_compared_as_a_set_pass_in_another_order() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let qualification = qualification();
    let baseline = open(
        checked(&mut sources, committed(), &qualification),
        "the committed records",
    );
    let rows = rows("reordered");
    assert_eq!(rows.len(), 14);
    for row in rows {
        let built = records(row);
        let found = open(
            check(&mut sources, &built.0, &built.1, &qualification, None),
            &name(row),
        );
        assert_eq!(found, baseline, "{}", name(row));
    }
}

fn recovered(n_max: Option<Value>, e_max: Option<Value>) -> (Value, String) {
    let mut qualification = qualification();
    let recovery = at_path(&mut qualification, &["recovery"]);
    for (key, value) in [("n_max", n_max), ("e_max", e_max)] {
        match value {
            Some(value) => recovery.insert(key, value),
            None => {
                recovery.remove(key);
            }
        }
    }
    let pinned = canonical(&qualification);
    (qualification, pinned)
}

fn enveloped(n_max: Value, pinned: &str) -> (Records, Value) {
    let pinned = pinned.to_owned();
    let edit = move |frame: &mut Value| {
        set(frame, &["envelope", "n_max"], n_max.clone());
        set(
            frame,
            &["hit_gate", "qualification_sha256"],
            text_value(&pinned),
        );
    };
    build(Some(&edit), None, None, true)
}

#[test]
fn the_pair_of_n_max_and_e_max_compares_as_python_compares_two_tuples() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let e_max = integer(1 << 28);
    let differ = "malformed measurement records: the envelope's n_max and e_max differ from the \
                  qualification's ";
    let (qualification, pinned) = recovered(Some(Value::Null), Some(integer(1 << 27)));
    let sentence = refused(
        checked(
            &mut sources,
            &enveloped(Value::Null, &pinned),
            &qualification,
        ),
        "another e_max",
    );
    assert_eq!(sentence, format!("{differ}None and 134217728"));
    let (qualification, pinned) = recovered(Some(Value::Null), None);
    let sentence = refused(
        checked(
            &mut sources,
            &enveloped(Value::Null, &pinned),
            &qualification,
        ),
        "an absent e_max",
    );
    assert_eq!(sentence, format!("{differ}None and None"));
    let (qualification, pinned) = recovered(Some(text_value("x")), Some(text_value("y")));
    let sentence = refused(
        checked(
            &mut sources,
            &enveloped(Value::Null, &pinned),
            &qualification,
        ),
        "two texts",
    );
    assert_eq!(sentence, format!("{differ}x and y"));
    let (qualification, pinned) = recovered(None, Some(e_max.clone()));
    let sentence = refused(
        checked(
            &mut sources,
            &enveloped(integer(1 << 24), &pinned),
            &qualification,
        ),
        "an absent n_max",
    );
    assert_eq!(sentence, format!("{differ}None and 268435456"));
    let (qualification, pinned) = recovered(Some(Value::Float(16_777_216.0)), Some(e_max.clone()));
    let found = open(
        checked(
            &mut sources,
            &enveloped(integer(1 << 24), &pinned),
            &qualification,
        ),
        "an integer against its float",
    );
    let unset = "the envelope declares no n_max".to_owned();
    let (qualification, pinned) = recovered(Some(Value::Null), Some(e_max.clone()));
    let baseline = open(
        checked(
            &mut sources,
            &enveloped(Value::Null, &pinned),
            &qualification,
        ),
        "a null n_max on both sides",
    );
    assert!(baseline.contains(&unset));
    let (qualification, pinned) = recovered(Some(Value::Null), Some(Value::Float(268_435_456.0)));
    let floated = open(
        checked(
            &mut sources,
            &enveloped(Value::Null, &pinned),
            &qualification,
        ),
        "an integer e_max against its float",
    );
    assert_eq!(floated, baseline);
    let (qualification, pinned) = recovered(None, Some(e_max.clone()));
    let absent = open(
        checked(
            &mut sources,
            &enveloped(Value::Null, &pinned),
            &qualification,
        ),
        "an absent n_max against a null",
    );
    assert_eq!(absent, baseline);
    let wanted: Vec<String> = baseline.into_iter().filter(|item| *item != unset).collect();
    assert_eq!(found, wanted);
    let (qualification, pinned) = recovered(Some(integer(1 << 24)), Some(e_max.clone()));
    let sentence = refused(
        checked(
            &mut sources,
            &enveloped(Value::Null, &pinned),
            &qualification,
        ),
        "a null n_max against an integer",
    );
    assert_eq!(sentence, format!("{differ}16777216 and 268435456"));
    let off_type = "malformed measurement records: envelope values ['n_max'] are off their types";
    let (qualification, pinned) = recovered(Some(integer(1 << 24)), Some(e_max.clone()));
    let sentence = refused(
        checked(
            &mut sources,
            &enveloped(Value::Float(16_777_216.0), &pinned),
            &qualification,
        ),
        "a float against its integer",
    );
    assert_eq!(sentence, off_type);
    let (qualification, pinned) = recovered(Some(Value::Float(f64::NAN)), Some(e_max));
    let sentence = refused(
        checked(
            &mut sources,
            &enveloped(Value::Float(f64::NAN), &pinned),
            &qualification,
        ),
        "NaN on both sides",
    );
    assert_eq!(sentence, off_type);
}

#[test]
fn a_refusal_ahead_of_the_recovery_read_stands_before_the_fault() {
    let tree = Tree::committed(&[], &[]);
    let mut sources = tree.sources();
    let edit = |frame: &mut Value| set(frame, &["envelope", "e_max"], integer(1 << 27));
    let replies = tree.unread();
    assert!(!replies.is_empty());
    let sentence = refused(
        checked(
            &mut sources,
            &build(Some(&edit), None, None, true),
            &Value::Null,
        ),
        "an e_max off ahead of a null qualification",
    );
    assert_eq!(
        sentence,
        "malformed measurement records: e_max 134217728 is not 2^28 extent rows"
    );
    assert_eq!(tree.unread(), replies);
}

fn anchored_at(path: &str) -> Value {
    let mut frame = committed().0.get(RecordKind::Frame).document().clone();
    producer_at(path, "pub held_units")(&mut frame);
    frame
}

#[test]
fn a_tree_refuses_a_path_outside_it_before_it_writes() {
    let outside = Scratch::new("outside");
    let below_root = outside
        .0
        .strip_prefix("/")
        .expect("a scratch path is absolute")
        .to_str()
        .expect("a scratch path is UTF-8");
    let climbed = "../".repeat(outside.0.components().count() + 2);
    let absolute = format!("/{below_root}/crates/report.rs");
    let upward = format!("crates/{climbed}{below_root}/crates/report.rs");
    let file = format!("{climbed}{below_root}/crates/outside.json");
    let made = Tree::new(&anchored_at("crates/report.rs"), &[], &[]);
    assert!(made.root().join("crates/report.rs").is_file());
    assert!(made.root().join("crates/Cargo.toml").is_file());
    let frames = [anchored_at(&absolute), anchored_at(&upward)];
    for (frame, files, named) in [
        (&frames[0], &[][..], &absolute),
        (&frames[1], &[][..], &upward),
        (
            committed().0.get(RecordKind::Frame).document(),
            &[(file.as_str(), &b"{}\n"[..])][..],
            &file,
        ),
    ] {
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Tree::new(frame, &[], files);
        }));
        let message = found
            .expect_err("the tree refuses the path")
            .downcast::<String>()
            .map(|message| *message)
            .expect("the refusal's message is a text");
        assert_eq!(message, format!("{named:?} names a file below the tree"));
        let entries = std::fs::read_dir(&outside.0)
            .expect("the scratch directory reads")
            .count();
        assert_eq!(entries, 0, "{named}");
    }
}
