//! A recorded sentence stops after its reason's marker, since the reason that follows is the
//! system's or the library's text.

use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::*;
use crate::hit_gate::READ_LIMIT;
use crate::hit_gate::test_support::top;
use crate::measurement_frame::records_support::{Edit, build, committed, recorded_result};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::{FIXED, RECORDS_PATH};
use crate::paths::tests::Scratch;
use crate::python::equal;

fn string(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("a text, not {other:?}"),
    }
}

fn rows(name: &str) -> &'static [Value] {
    items(recorded_result(name))
}

fn fifo(path: &Path) {
    let name = CString::new(path.as_os_str().as_bytes()).expect("a path without NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call, which reads it alone.
    assert_eq!(
        unsafe { libc::mkfifo(name.as_ptr(), 0o600) },
        0,
        "the FIFO is made"
    );
}

fn cut(sentence: &Text, place: &Path) -> String {
    let shown = sentence
        .to_string()
        .replace(&place.display().to_string(), "<dir>");
    for reason in ["is unreadable: ", "is not JSON: ", "does not resolve: "] {
        if let Some(at) = shown.find(reason) {
            return shown[..at + reason.len()].to_owned();
        }
    }
    shown
}

fn document(kind: RecordKind) -> &'static Value {
    committed().0.get(kind).document()
}

fn object_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn at<'a>(value: &'a mut Value, path: &[&str]) -> &'a mut Value {
    path.iter().fold(value, |value, key| {
        object_mut(value)
            .get_mut(key)
            .unwrap_or_else(|| panic!("the record holds {key} of {path:?}"))
    })
}

#[test]
fn the_committed_files_are_their_logged_revisions() {
    let log = members(&committed().1);
    for kind in RecordKind::ALL {
        let path = top()
            .join(RECORDS_PATH)
            .join(format!("{}.json", kind.name()));
        let data = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let last = items(log.get(kind.name()).expect("the log lists the kind"))
            .last()
            .expect("the log holds an entry");
        let logged = members(last)
            .get("sha256")
            .expect("the entry holds a digest");
        assert!(
            *string(logged) == crate::python::hexdigest(&data).as_str(),
            "{}",
            kind.name()
        );
    }
}

#[test]
fn a_field_read_from_a_host_report_count_spans_the_counts_reset_identity() {
    let report = "crates/kestrike/src/failover/report";
    let path = top().join(report).join("contract.json");
    let data = fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let contract = json::parse(std::str::from_utf8(&data).expect("the contract is UTF-8"))
        .expect("the contract is JSON");
    let contract = members(&contract);
    let spans = [
        ("tenure", "in the entry's tenure"),
        ("writer.boot", "since the writer's boot"),
    ];
    let mut identities: Vec<String> =
        members(contract.get("reset_identities").expect("identities"))
            .iter()
            .map(|(key, _)| key.to_string())
            .collect();
    identities.sort();
    assert_eq!(identities, spans.map(|(key, _)| key.to_owned()));
    let fields = members(
        members(document(RecordKind::Frame))
            .get("fields")
            .expect("fields"),
    );
    let fields_read = [(
        "capture_abandonment",
        "entries.captures.abandoned",
        "pub abandoned",
    )];
    for (name, count, symbol) in fields_read {
        let field = members(fields.get(name).expect("the field stands"));
        let sources = members(field.get("sources").expect("the field names its sources"));
        let mut expected = Object::new();
        expected.insert("kind", Value::String("producer".into()));
        expected.insert("path", Value::String(format!("{report}.rs").into()));
        expected.insert("symbol", Value::String(symbol.into()));
        let hardware = sources.get("hardware").expect("a hardware source");
        assert!(
            equal(hardware, &Value::Object(expected)),
            "{name}: {hardware:?}"
        );
        let reset = string(
            members(contract.get("resets").expect("resets"))
                .get(count)
                .expect("the count resets"),
        );
        let (_, span) = spans
            .iter()
            .find(|(key, _)| *reset == *key)
            .expect("the count resets at a known identity");
        let estimand = string(field.get("estimand").expect("an estimand"));
        assert!(estimand.ends_with(&Text::from(*span)), "{name}: {estimand}");
    }
}

#[test]
fn canonical_gives_the_recorded_digest_of_each_value() {
    let rows = rows("canonical");
    for row in rows {
        let [value, digest] = items(row) else {
            panic!("a row of a value and its digest, not {row:?}");
        };
        assert_eq!(canonical(value), string(digest).to_string(), "{value:?}");
    }
    let digests: Vec<String> = rows.iter().map(|row| canonical(&items(row)[0])).collect();
    assert_eq!(digests[0], digests[1], "a key order keeps the digest");
    assert_ne!(digests[2], digests[3], "1 and 1.0 are written apart");
}

#[test]
fn retired_gives_the_recorded_answer_for_each_name() {
    let mut answers = [false; 2];
    for row in rows("retired") {
        let [name, answer] = items(row) else {
            panic!("a row of a name and an answer, not {row:?}");
        };
        let (Some(name), Value::Bool(answer)) = (string(name).to_str(), answer) else {
            panic!("a name and a boolean, not {row:?}");
        };
        assert_eq!(retired(name), *answer, "{name}");
        answers[usize::from(*answer)] = true;
    }
    assert_eq!(
        answers, [true; 2],
        "the table holds a retired name and another"
    );
}

fn kind_of(name: &Text) -> RecordKind {
    RecordKind::ALL
        .into_iter()
        .find(|kind| *name == kind.name())
        .unwrap_or_else(|| panic!("a kind, not {name}"))
}

#[test]
fn fixed_gives_the_recorded_digest_of_each_small_record() {
    let mut kinds = Vec::new();
    for row in rows("fixed") {
        let [kind, document, digest] = items(row) else {
            panic!("a row of a kind, a document and a digest, not {row:?}");
        };
        let kind = kind_of(string(kind));
        let found = fixed(kind, document).unwrap_or_else(|fault| panic!("{fault}"));
        assert_eq!(found, string(digest).to_string(), "{document:?}");
        kinds.push(kind);
    }
    for kind in RecordKind::ALL {
        assert!(kinds.contains(&kind), "{} has a row", kind.name());
    }
}

#[test]
fn each_committed_record_gives_its_fixed_digest() {
    assert_eq!(FIXED.map(|(kind, _)| kind), KINDS);
    for (kind, (_, digest)) in RecordKind::ALL.into_iter().zip(FIXED) {
        assert_eq!(
            fixed(kind, document(kind)),
            Ok(digest.to_owned()),
            "{}",
            kind.name()
        );
    }
}

fn keys(document: &Value, path: &[&str]) -> Vec<String> {
    let mut value = document;
    for key in path {
        value = members(value).get(key).expect("the member stands");
    }
    let keys: Vec<String> = members(value)
        .iter()
        .map(|(key, _)| key.to_string())
        .collect();
    assert!(!keys.is_empty(), "{path:?} holds a member");
    keys
}

type Paths = Vec<Vec<String>>;

fn path(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

fn every(document: &Value, parent: &[&str], below: &[&str]) -> Paths {
    keys(document, parent)
        .iter()
        .map(|key| {
            let mut whole = path(parent);
            whole.push(key.clone());
            whole.extend(path(below));
            whole
        })
        .collect()
}

fn edited_members(kind: RecordKind) -> (Paths, Paths) {
    let document = document(kind);
    match kind {
        RecordKind::Frame => {
            let mut owners = vec![
                path(&["version"]),
                path(&["population", "manifest"]),
                path(&["hit_gate", "qualification_sha256"]),
            ];
            owners.extend(
                every(document, &["envelope"], &[])
                    .into_iter()
                    .filter(|owner| owner[1] != "e_max"),
            );
            for section in ["fields", "stages", "calibration"] {
                owners.extend(every(document, &[section], &["sources"]));
            }
            for (part, _) in PARENTS {
                owners.push(path(&["parent", part, "body_sha256"]));
            }
            (
                owners,
                vec![path(&["envelope", "e_max"]), path(&["record"])],
            )
        }
        RecordKind::Statistics => (
            [
                "version",
                "plateau_bands",
                "drift_band",
                "familywise_alpha",
                "power",
                "comparison_strata",
            ]
            .iter()
            .map(|key| path(&[key]))
            .chain([
                path(&["horizon", "blocks"]),
                path(&["sample_size", "value"]),
            ])
            .collect(),
            vec![path(&["record"]), path(&["units"])],
        ),
        RecordKind::Policy => {
            let mut owners: Paths = [
                "version",
                "frame",
                "statistics",
                "class_list",
                "foreground_reservation",
                "campaign_authority",
            ]
            .iter()
            .map(|key| path(&[key]))
            .collect();
            let outcomes = keys(document, &["outcomes"]);
            for member in &outcomes {
                for key in ["unit", "normalization", "smallest_effect"] {
                    owners.push(path(&["outcomes", member, key]));
                }
                if member != H && member != F {
                    owners.push(path(&["outcomes", member, "boundary"]));
                }
            }
            owners.extend([
                path(&["f", "percentile"]),
                path(&["f", "budget_ms"]),
                path(&["h", "edge", "p50"]),
                path(&["h", "edge", "p999"]),
            ]);
            owners.extend(every(document, &["readiness"], &[]));
            owners.extend(every(document, &["request_tail_edge_ms"], &[]));
            for class in keys(document, &["budgets"]) {
                owners.extend(every(document, &["budgets", &class], &[]));
            }
            let kept = vec![
                path(&["outcomes", H, "boundary"]),
                path(&["outcomes", F, "boundary"]),
                path(&["h", "edge", "p90"]),
                path(&["family"]),
            ];
            (owners, kept)
        }
    }
}

fn edit_at(path: &[String]) -> impl Fn(&mut Value) + '_ {
    move |document| {
        let keys: Vec<&str> = path.iter().map(String::as_str).collect();
        *at(document, &keys) = Value::String("edited".into());
    }
}

fn built(kind: RecordKind, edit: &dyn Fn(&mut Value)) -> Record {
    let mut edits: [Edit<'_>; 3] = [None; 3];
    edits[kind as usize] = Some(edit);
    let (records, _) = build(edits[0], edits[1], edits[2], false);
    records.get(kind).clone()
}

#[test]
fn an_owner_input_keeps_the_fixed_digest_and_a_kept_member_moves_it() {
    for (kind, (_, digest)) in RecordKind::ALL.into_iter().zip(FIXED) {
        let committed = committed().0.get(kind);
        let (owners, kept) = edited_members(kind);
        for (paths, keeps) in [(owners, true), (kept, false)] {
            assert!(!paths.is_empty(), "{} edits a member", kind.name());
            for path in paths {
                let record = built(kind, &edit_at(&path));
                assert_ne!(
                    record.sha256(),
                    committed.sha256(),
                    "{path:?} edits the record"
                );
                let found =
                    fixed(kind, record.document()).unwrap_or_else(|fault| panic!("{fault}"));
                assert_eq!(found == digest, keeps, "{} {path:?}", kind.name());
            }
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Change {
    Remove,
    List,
    Text,
}

fn changed(kind: RecordKind, path: &[&str], change: Change) -> Value {
    let mut document = document(kind).clone();
    let (last, parents) = path.split_last().expect("a member");
    let parent = object_mut(at(&mut document, parents));
    match change {
        Change::Remove => {
            parent.remove(last).expect("the member stands");
        }
        Change::List => parent.insert(*last, Value::Array(Vec::new())),
        Change::Text => parent.insert(*last, Value::String("ab".into())),
    }
    document
}

/// Each member `fixed` reads as an object, with the changes that make it absent or of another type.
/// The term, outcome row and budget class cases take their names from the record's own keys.
fn read_as_objects() -> Vec<(RecordKind, Vec<String>, Vec<Change>)> {
    let both = || vec![Change::Remove, Change::List];
    let all = || vec![Change::Remove, Change::List, Change::Text];
    let mut cases = Vec::new();
    let frame = document(RecordKind::Frame);
    for key in ["envelope", "population", "parent", "hit_gate"] {
        cases.push((RecordKind::Frame, path(&[key]), both()));
    }
    for (part, _) in PARENTS {
        cases.push((RecordKind::Frame, path(&["parent", part]), both()));
    }
    for section in ["fields", "stages", "calibration"] {
        cases.push((RecordKind::Frame, path(&[section]), both()));
        for term in every(frame, &[section], &[]) {
            cases.push((RecordKind::Frame, term, vec![Change::List]));
        }
    }
    for key in ["horizon", "sample_size"] {
        cases.push((RecordKind::Statistics, path(&[key]), both()));
    }
    let policy = document(RecordKind::Policy);
    for key in ["outcomes", "f", "h", "budgets"] {
        cases.push((RecordKind::Policy, path(&[key]), both()));
    }
    cases.push((RecordKind::Policy, path(&["h", "edge"]), both()));
    for key in ["readiness", "request_tail_edge_ms"] {
        cases.push((RecordKind::Policy, path(&[key]), all()));
    }
    for row in every(policy, &["outcomes"], &[]) {
        cases.push((RecordKind::Policy, row, vec![Change::List]));
    }
    for class in every(policy, &["budgets"], &[]) {
        cases.push((RecordKind::Policy, class, vec![Change::List, Change::Text]));
    }
    cases
}

#[test]
fn each_member_fixed_reads_as_an_object_faults_alone_when_absent_or_of_another_type() {
    let objects = read_as_objects();
    let cases: Vec<(RecordKind, Vec<&str>, Change)> = objects
        .iter()
        .flat_map(|(kind, path, changes)| {
            changes
                .iter()
                .map(move |change| (*kind, path.iter().map(String::as_str).collect(), *change))
        })
        .collect();
    for (kind, path, change) in &cases {
        assert!(
            fixed(*kind, document(*kind)).is_ok(),
            "the committed {} is taken",
            kind.name()
        );
        let refusal = fixed(*kind, &changed(*kind, path, *change)).expect_err("a fault");
        let named = path.join(".");
        let sentence = match change {
            Change::Remove => format!("the {} record lacks {named}", kind.name()),
            _ => format!("the {} record's {named} is not an object", kind.name()),
        };
        assert_eq!(refusal, Refusal::fault(Text::from(sentence)));
    }
    let mut both = changed(RecordKind::Frame, &["calibration"], Change::Remove);
    let term = keys(document(RecordKind::Frame), &["fields"]).remove(0);
    *at(&mut both, &["fields", &term]) = Value::Array(Vec::new());
    assert_eq!(
        fixed(RecordKind::Frame, &both),
        Err(Refusal::fault("the frame record lacks calibration".into())),
        "every section is read before a term"
    );
    for kind in RecordKind::ALL {
        let refusal = fixed(kind, &Value::Array(Vec::new())).expect_err("a fault");
        let sentence = format!("the {} record is not an object", kind.name());
        assert_eq!(refusal, Refusal::fault(Text::from(sentence)));
    }
}

#[test]
fn pin_gives_the_version_and_the_digest_and_faults_without_a_version() {
    let (records, log) = committed();
    for kind in RecordKind::ALL {
        let entries = items(
            members(log)
                .get(kind.name())
                .expect("the log lists the kind"),
        );
        let pinned = pin(records, kind).expect("a committed record has a version");
        assert!(
            equal(&pinned, entries.last().expect("an entry")),
            "{}",
            kind.name()
        );
        let keys: Vec<String> = members(&pinned)
            .iter()
            .map(|(key, _)| key.to_string())
            .collect();
        assert_eq!(keys, ["version", "sha256"]);
    }
    let record = |document: Value| Record::of(document, "0".repeat(64));
    let mut unversioned = document(RecordKind::Policy).clone();
    object_mut(&mut unversioned).remove("version");
    for document in [Value::Array(Vec::new()), unversioned] {
        let fake = Records::of([
            committed().0.get(RecordKind::Frame).clone(),
            committed().0.get(RecordKind::Statistics).clone(),
            record(document),
        ]);
        assert_eq!(
            pin(&fake, RecordKind::Policy),
            Err(Refusal::fault("the policy record holds no version".into()))
        );
        assert!(
            pin(&fake, RecordKind::Frame).is_ok(),
            "the frame keeps its version"
        );
    }
    let mut unset = document(RecordKind::Policy).clone();
    *at(&mut unset, &["version"]) = Value::Null;
    let fake = Records::of([
        committed().0.get(RecordKind::Frame).clone(),
        committed().0.get(RecordKind::Statistics).clone(),
        record(unset),
    ]);
    let pinned = pin(&fake, RecordKind::Policy).expect("a null version is pinned");
    let mut expected = Object::new();
    expected.insert("version", Value::Null);
    expected.insert("sha256", Value::String("0".repeat(64).into()));
    assert_eq!(pinned, Value::Object(expected));
}

#[test]
fn build_keeps_an_unedited_record_and_relogs_an_edited_one() {
    let (records, log) = committed();
    let (same, same_log) = build(None, None, None, true);
    assert_eq!(&same, records, "an unedited record keeps its file's digest");
    assert!(
        equal(&same_log, log),
        "the relogged log of unedited records is the committed one"
    );
    let (unlogged, kept_log) = build(None, None, None, false);
    assert_eq!(&unlogged, records);
    assert_eq!(&kept_log, log);
    let bump = |document: &mut Value| {
        let version = match at(document, &["version"]) {
            Value::Integer(version) => version.to_string().parse::<u64>().expect("a version"),
            other => panic!("a version, not {other:?}"),
        };
        *at(document, &["version"]) = Value::Integer((version + 1).into());
    };
    let (edited, edited_log) = build(Some(&bump), None, None, true);
    let frame = edited.get(RecordKind::Frame);
    assert_eq!(
        frame.sha256(),
        crate::python::hexdigest(json::dump(frame.document()).as_bytes())
    );
    assert_ne!(frame.sha256(), records.get(RecordKind::Frame).sha256());
    let pinned = pin(&edited, RecordKind::Frame).expect("a version");
    let policy = members(edited.get(RecordKind::Policy).document());
    assert!(equal(
        policy.get("frame").expect("the policy pins the frame"),
        &pinned
    ));
    assert_ne!(
        edited.get(RecordKind::Policy).sha256(),
        records.get(RecordKind::Policy).sha256()
    );
    assert_eq!(
        edited.get(RecordKind::Statistics),
        records.get(RecordKind::Statistics)
    );
    let frames = items(members(&edited_log).get("frame").expect("the frame's log"));
    let committed_frames = items(members(log).get("frame").expect("the frame's log"));
    assert_eq!(frames.len(), committed_frames.len() + 1);
    assert!(equal(frames.last().expect("an entry"), &pinned));
    assert!(equal(
        members(&edited_log)
            .get("statistics")
            .expect("the statistics log"),
        members(log).get("statistics").expect("the statistics log"),
    ));
    let (unrelogged, unrelogged_log) = build(Some(&bump), None, None, false);
    assert_eq!(
        unrelogged.get(RecordKind::Policy),
        records.get(RecordKind::Policy)
    );
    assert_eq!(&unrelogged_log, log);
    let (both, both_log) = build(None, Some(&bump), Some(&bump), true);
    let statistics = pin(&both, RecordKind::Statistics).expect("a version");
    let policy = members(both.get(RecordKind::Policy).document());
    assert!(equal(
        policy
            .get("statistics")
            .expect("the policy pins the statistics"),
        &statistics
    ));
    for (kind, pinned) in [
        (RecordKind::Statistics, statistics),
        (
            RecordKind::Policy,
            pin(&both, RecordKind::Policy).expect("a version"),
        ),
    ] {
        let entries = items(members(&both_log).get(kind.name()).expect("the log"));
        let committed_entries = items(members(log).get(kind.name()).expect("the log"));
        assert_eq!(
            entries.len(),
            committed_entries.len() + 1,
            "{}",
            kind.name()
        );
        assert!(
            equal(
                &Value::Array(entries[..committed_entries.len()].to_vec()),
                &Value::Array(committed_entries.to_vec())
            ),
            "{} keeps its committed entries",
            kind.name()
        );
        assert!(
            equal(entries.last().expect("an entry"), &pinned),
            "{}",
            kind.name()
        );
    }
    let (kept, kept_version_log) = build(Some(&bump), None, None, true);
    let policies = items(members(&kept_version_log).get("policy").expect("the log"));
    let committed_policies = items(members(log).get("policy").expect("the log"));
    assert_eq!(
        policies.len(),
        committed_policies.len(),
        "the policy keeps its version"
    );
    assert!(equal(
        &Value::Array(policies[..policies.len() - 1].to_vec()),
        &Value::Array(committed_policies[..committed_policies.len() - 1].to_vec())
    ));
    let policy_pin = pin(&kept, RecordKind::Policy).expect("a version");
    assert!(equal(policies.last().expect("an entry"), &policy_pin));
    assert!(!equal(
        &policy_pin,
        committed_policies.last().expect("an entry")
    ));
}

#[test]
fn load_gives_each_committed_document_with_the_digest_of_its_bytes() {
    let (records, _) = committed();
    let directory = top().join(RECORDS_PATH);
    for kind in RecordKind::ALL {
        let data =
            fs::read(directory.join(format!("{}.json", kind.name()))).expect("the file reads");
        let record = records.get(kind);
        assert_eq!(record.sha256(), crate::python::hexdigest(&data));
        let parsed = json::parse(std::str::from_utf8(&data).expect("UTF-8")).expect("JSON");
        assert_eq!(record.document(), &parsed, "{}", kind.name());
    }
    let data = fs::read(directory.join("revisions.json")).expect("the log reads");
    let parsed = json::parse(std::str::from_utf8(&data).expect("UTF-8")).expect("JSON");
    assert_eq!(committed().1, parsed);
}

fn copy_records(directory: &Path) {
    let source = top().join(RECORDS_PATH);
    for name in ["frame", "statistics", "policy", "revisions"] {
        let file = format!("{name}.json");
        fs::copy(source.join(&file), directory.join(&file)).expect("the record copies");
    }
}

fn put(path: &Path, how: &str) {
    fs::remove_file(path).expect("the copied file goes");
    match how {
        "absent" => {}
        "directory" => fs::create_dir(path).expect("the directory is made"),
        "fifo" => fifo(path),
        "text" => fs::write(path, b"{\n").expect("the file is written"),
        "large" => fs::File::create_new(path)
            .and_then(|file| file.set_len(READ_LIMIT + 1))
            .expect("the sparse file is made"),
        other => panic!("a state, not {other}"),
    }
}

#[test]
fn load_refuses_each_state_of_each_file_alone_under_its_name_and_the_first_bad_file_wins() {
    let scratch = Scratch::new("records-load");
    let taken = scratch.0.join("taken");
    fs::create_dir(&taken).expect("the directory is made");
    copy_records(&taken);
    assert!(
        load(&taken).is_ok(),
        "a copy of the committed records loads"
    );
    for (index, row) in rows("load").iter().enumerate() {
        let [changes, sentence] = items(row) else {
            panic!("a row of changes and a sentence, not {row:?}");
        };
        let directory = scratch.0.join(format!("load{index}"));
        fs::create_dir(&directory).expect("the directory is made");
        copy_records(&directory);
        for change in items(changes) {
            let [name, how] = items(change) else {
                panic!("a file and its state, not {change:?}");
            };
            put(
                &directory.join(format!("{}.json", string(name))),
                &string(how).to_string(),
            );
        }
        let refusal = load(&directory).expect_err("the changed records are refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{changes:?}");
        assert_eq!(
            cut(refusal.sentence(), &directory),
            string(sentence).to_string(),
            "{changes:?}"
        );
    }
}

#[test]
fn load_passes_on_the_fault_of_a_read() {
    let scratch = Scratch::new("records-fault");
    copy_records(&scratch.0);
    fs::remove_file(scratch.0.join("statistics.json")).expect("the copy goes");
    symlink("/proc/self/mem", scratch.0.join("statistics.json")).expect("the link is made");
    let refusal = load(&scratch.0).expect_err("the read faults");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal}");
    assert!(
        refusal.sentence().to_string().contains("statistics.json"),
        "{refusal}"
    );
}

#[test]
fn load_refuses_a_record_in_utf16_or_utf32_as_no_json() {
    let scratch = Scratch::new("records-utf16");
    copy_records(&scratch.0);
    let frame = scratch.0.join("frame.json");
    let text = fs::read_to_string(&frame).expect("the frame reads");
    let mut sixteen = vec![0xff, 0xfe];
    sixteen.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let mut thirty_two = vec![0xff, 0xfe, 0, 0];
    thirty_two.extend(text.chars().flat_map(|code| u32::from(code).to_le_bytes()));
    for data in [sixteen, thirty_two] {
        fs::write(&frame, data).expect("the frame is written");
        let refusal = load(&scratch.0).expect_err("the frame is refused");
        assert_eq!(cut(refusal.sentence(), &scratch.0), "frame is not JSON: ");
    }
    fs::write(&frame, text).expect("the frame is written");
    assert!(load(&scratch.0).is_ok(), "the same record in UTF-8 loads");
}

fn placed(value: &Value, place: &Path) -> Value {
    let shown = Text::from_os(place.as_os_str());
    match value {
        Value::String(text) => Value::String(text.replace(&Text::from("<dir>"), &shown)),
        Value::Object(object) => {
            let mut placed_object = Object::new();
            for (key, member) in object.iter() {
                placed_object.insert(key.clone(), placed(member, place));
            }
            Value::Object(placed_object)
        }
        other => other.clone(),
    }
}

struct Unlocked(PathBuf);

impl Drop for Unlocked {
    fn drop(&mut self) {
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
    }
}

fn tree(scratch: &Path) -> (PathBuf, bool) {
    let root = scratch.join("tree");
    fs::create_dir(&root).expect("the root is made");
    fs::write(scratch.join("outside.rs"), "o\n").expect("the file is written");
    for name in ["a.rs", "b.rs"] {
        fs::write(root.join(name), name).expect("the file is written");
    }
    fs::create_dir(root.join("dir")).expect("the directory is made");
    fs::write(root.join("dir/c.rs"), "c").expect("the file is written");
    fs::create_dir(scratch.join("treex")).expect("the directory is made");
    fs::write(scratch.join("treex/a.rs"), "t").expect("the file is written");
    fs::write(root.join(std::ffi::OsStr::from_bytes(b"\x80")), "e").expect("the file is written");
    fs::create_dir(root.join("locked")).expect("the directory is made");
    fs::write(root.join("locked/x.rs"), "x").expect("the file is written");
    fifo(&root.join("pipe"));
    let absolute = root.join("b.rs");
    for (link, target) in [
        ("self", Path::new("self")),
        ("ping", Path::new("pong")),
        ("pong", Path::new("ping")),
        ("inlink", Path::new("dir/c.rs")),
        ("outlink", Path::new("../outside.rs")),
        ("dangling", Path::new("missing.rs")),
        ("dirlink", Path::new("dir")),
        ("absolute", absolute.as_path()),
    ] {
        symlink(target, root.join(link)).expect("the link is made");
    }
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o000))
        .expect("the mode is set");
    let refused = fs::symlink_metadata(root.join("locked/x.rs")).is_err();
    (root, refused)
}

fn reason_of(path: &Text) -> Option<&'static str> {
    let shown = path.to_string();
    Some(match shown.as_str() {
        "missing.rs" | "dangling" | "\\udc81" => "No such file or directory",
        "a.rs/x" => "Not a directory",
        "locked/x.rs" => "Permission denied",
        "a\0.rs" => "file name contained an unexpected NUL byte",
        "\\ud800" => SURROGATE,
        "self" | "ping" | "self/x" => "symlink loop from ",
        _ if shown.len() > 255 => "File name too long",
        _ => return None,
    })
}

#[test]
fn repository_path_gives_the_recorded_target_or_problem_of_each_path() {
    let scratch = Scratch::new("records-paths");
    let (root, refused) = tree(&scratch.0);
    let _unlocked = Unlocked(root.join("locked"));
    let mut outcomes = [false; 2];
    let mut reasons = 0;
    for row in rows("repository_path") {
        let [path, result] = items(row) else {
            panic!("a row of a path and its result, not {row:?}");
        };
        let path = string(&placed(path, &scratch.0)).clone();
        let found = repository_path(&root, &path);
        if path.to_str() == Some("locked/x.rs") && !refused {
            assert_eq!(
                found,
                Ok(root.join("locked/x.rs")),
                "a privileged search resolves"
            );
            continue;
        }
        match items(result) {
            [how, target] if *string(how) == "path" => {
                let target = root.join(string(target).to_os().expect("bytes"));
                assert_eq!(found, Ok(target), "{path:?}");
                outcomes[0] = true;
            }
            [how, sentence] if *string(how) == "problem" => {
                let problem = found.expect_err("a problem");
                assert_eq!(
                    cut(&problem, &scratch.0),
                    string(sentence).to_string(),
                    "{path:?}"
                );
                if let Some(reason) = reason_of(&path) {
                    assert!(problem.to_string().contains(reason), "{path:?}: {problem}");
                    reasons += 1;
                }
                outcomes[1] = true;
            }
            other => panic!("a target or a problem, not {other:?}"),
        }
    }
    assert_eq!(outcomes, [true; 2], "the rows hold a target and a problem");
    assert_eq!(
        reasons,
        10 + usize::from(refused),
        "each row of a known reason is read"
    );
}

#[test]
fn evidence_problem_gives_the_recorded_bytes_or_problem_of_each_reference() {
    let scratch = Scratch::new("records-evidence");
    let evidence = scratch.0.join("evidence");
    fs::create_dir(&evidence).expect("the directory is made");
    fs::write(evidence.join("data"), b"evidence\n").expect("the file is written");
    fs::create_dir(evidence.join("dir")).expect("the directory is made");
    fifo(&evidence.join("pipe"));
    let what = Text::from("the evidence");
    let mut outcomes = [false; 2];
    for row in rows("evidence_problem") {
        let [reference, result] = items(row) else {
            panic!("a row of a reference and its result, not {row:?}");
        };
        let reference = placed(reference, &evidence);
        let found = evidence_problem(&reference, &what).expect("no fault");
        match items(result) {
            [how, data] if *string(how) == "bytes" => {
                assert_eq!(
                    found,
                    Ok(string(data).to_string().into_bytes()),
                    "{reference:?}"
                );
                outcomes[0] = true;
            }
            [how, sentence] if *string(how) == "problem" => {
                let problem = found.expect_err("a problem");
                assert_eq!(
                    cut(&problem, &evidence),
                    string(sentence).to_string(),
                    "{reference:?}"
                );
                outcomes[1] = true;
            }
            other => panic!("bytes or a problem, not {other:?}"),
        }
    }
    assert_eq!(outcomes, [true; 2], "the rows hold bytes and a problem");
}

fn reference(path: &str, sha256: &str) -> Value {
    let mut members = Object::new();
    members.insert("path", Value::String(path.into()));
    members.insert("sha256", Value::String(sha256.into()));
    Value::Object(members)
}

#[test]
fn evidence_problem_reads_a_relative_path_from_the_working_directory_and_passes_on_a_fault() {
    let what = Text::from("the evidence");
    let data = fs::read("Cargo.toml").expect("the manifest reads from the working directory");
    let digest = crate::python::hexdigest(&data);
    assert_eq!(
        evidence_problem(&reference("Cargo.toml", &digest), &what),
        Ok(Ok(data))
    );
    let fault = evidence_problem(&reference("/proc/self/mem", &digest), &what)
        .expect_err("the read faults");
    assert_eq!(fault.kind(), Kind::Fault, "{fault}");
}
