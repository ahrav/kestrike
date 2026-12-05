//! The cases hold [`contradictions`], [`check_gates`] and [`check`] to the outcomes that
//! `check_recorded.json` records for each row: a row's record, pinned files and context members
//! are the recorded base with the row's edits applied, and a row of the whole check runs over the
//! runbooks' scratch tree with the documents the row names and stand-ins for Cargo, the lister and
//! the Python command. A recorded outcome is compared as [`spoken`] words it.

use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use super::{check, check_gates, contradictions};
use crate::acceptance::context_support;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::edits_support::apply;
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::python;
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::runbooks::tests::{self as runbooks, Planted, laid, named, planted};
use crate::readiness::sources::tests::{built, module_stand_ins};
use crate::readiness::{Committed, DEFERRED, GAMEDAY_JUDGES, record_support};
use crate::text::Text;

const RECORDED: &str = include_str!("check_recorded.json");
const RECEIPTS: &str = include_str!("receipt_recorded.json");
const RUNBOOK_ROWS: &str = include_str!("runbooks_recorded.json");
const NO_ROOT: &str = "/nonexistent-check-root";
const STAND_INS: [&str; 3] = ["cargo", "lister", "python"];

/// The library's own sentence for each row whose recorded outcome is a fault of the script: the
/// sentence names the member read and the step reading it, which a fault's kind leaves open.
const FAULTS: [(&str, &str); 55] = [
    (
        "a prefixed platform row a list",
        "platform row aarch64-r8gb-4xlarge-ebs of type list reads no member by name",
    ),
    (
        "an end case a list",
        "a member of type list is tested as a key of the Quint manifest's blocked",
    ),
    (
        "an end case a number against a text",
        "the Quint manifest's blocked of type str is tested for a member of type int",
    ),
    (
        "an end case an object",
        "a member of type dict is tested as a key of the Quint manifest's blocked",
    ),
    (
        "check_gates: a deferred gate outside the gates",
        "the gate map holds no gate other-gate",
    ),
    (
        "check_gates: budgets of a number beside authority lifted over a text",
        "the reasons of gate budgets hold a value of type int, which joins into no sentence",
    ),
    (
        "check_gates: gate budgets lifted over reasons of a list holding a number",
        "the reasons of gate budgets hold a value of type int, which joins into no sentence",
    ),
    (
        "check_gates: gate budgets lifted over reasons of a list holding null",
        "the reasons of gate budgets hold a value of type NoneType, which joins into no sentence",
    ),
    (
        "check_gates: gate budgets lifted over reasons of a number",
        "the reasons of gate budgets hold a value of type int, which joins into no sentence",
    ),
    (
        "check_gates: gate budgets unlifted over reasons of a list holding a number",
        "the reasons of gate budgets hold a value of type int, which joins into no sentence",
    ),
    (
        "check_gates: gate budgets unlifted over reasons of a list holding null",
        "the reasons of gate budgets hold a value of type NoneType, which joins into no sentence",
    ),
    (
        "check_gates: gate budgets unlifted over reasons of a number",
        "the reasons of gate budgets hold a value of type int, which joins into no sentence",
    ),
    (
        "check_gates: the record without gates",
        "the readiness record holds no member gates",
    ),
    (
        "contradictions: judged gamedays a text under a set pin",
        "the reasons of gate gamedays are of type str, which joins no array",
    ),
    (
        "contradictions: judged gamedays an object under a set pin",
        "the reasons of gate gamedays are of type dict, which joins no array",
    ),
    (
        "contradictions: judged gamedays null under a set pin",
        "the reasons of gate gamedays are of type NoneType, which joins no array",
    ),
    (
        "contradictions: judged without authority",
        "the judged reasons hold no gate authority",
    ),
    (
        "contradictions: judged without budgets",
        "the judged reasons hold no gate budgets",
    ),
    (
        "contradictions: judged without evidence-age",
        "the judged reasons hold no gate evidence-age",
    ),
    (
        "contradictions: the alarm pin null with judged monitors a number",
        "the reasons of gate monitors are of type int, which gives no members",
    ),
    (
        "contradictions: the alarm pin null with judged monitors null",
        "the reasons of gate monitors are of type NoneType, which gives no members",
    ),
    (
        "contradictions: the alarm pin null with judged monitors true",
        "the reasons of gate monitors are of type bool, which gives no members",
    ),
    (
        "contradictions: the alarm pin set with no judged monitors",
        "the judged reasons hold no gate monitors",
    ),
    (
        "contradictions: the files without the alarm file under a null pin",
        "the pinned files hold no member alarms_sha256",
    ),
    (
        "contradictions: the pins a list",
        "the readiness record's member pins is of type list, which holds no member gamedays_sha256",
    ),
    (
        "contradictions: the pins without the alarm pin",
        "the readiness record's member pins holds no member alarms_sha256",
    ),
    (
        "contradictions: the record without pins",
        "the readiness record holds no member pins",
    ),
    (
        "the Quint manifest's blocked null",
        "the Quint manifest's blocked of type NoneType is tested for a member of type str",
    ),
    (
        "the acceptance record without a parent",
        "the acceptance record holds no member parent",
    ),
    (
        "the acceptance record without a parent beside a parent member extra",
        "the acceptance record holds no member parent",
    ),
    (
        "the acceptance record without unrun",
        "the acceptance record holds no member unrun",
    ),
    (
        "the acceptance record's parent a text",
        "the acceptance record's parent is of type str, which holds no member digest",
    ),
    (
        "the acceptance record's parent without a contract",
        "the acceptance record's parent holds no member contract",
    ),
    (
        "the acceptance record's parent without a digest",
        "the acceptance record's parent holds no member digest",
    ),
    (
        "the acceptance record's unrun a number",
        "the acceptance record's unrun of type int is tested for a member of type str",
    ),
    (
        "the document a list",
        "the hardware manifest is of type list, which holds no member qualification",
    ),
    (
        "the document without a qualification",
        "the hardware manifest holds no member qualification",
    ),
    (
        "the document without platforms",
        "the hardware manifest holds no member platforms",
    ),
    (
        "the document without profiles, over one supported row",
        "the hardware manifest holds no member profiles",
    ),
    (
        "the platforms a list",
        "the hardware manifest's platforms of type list reads no member by name",
    ),
    (
        "the preservation without qualified",
        "the preservation qualification holds no member qualified",
    ),
    (
        "the profile without platforms, over one supported row",
        "the qualification's profile holds no member platforms",
    ),
    (
        "the profile's platforms a list, over one supported row",
        "the qualification's profile platforms of type list reads no member by name",
    ),
    (
        "the profiles a list read at a text, over one supported row",
        "the hardware manifest's profiles of type list holds no member 'hit-gate'",
    ),
    (
        "the profiles a list read past its end, over one supported row",
        "the hardware manifest's profiles of type list holds no member 99",
    ),
    (
        "the profiles a text, over one supported row",
        "the hardware manifest's profiles of type str holds no member 0",
    ),
    (
        "the profiles without the qualification's profile can't, over one supported row",
        "the hardware manifest's profiles of type dict holds no member \"can't\"",
    ),
    (
        "the profiles without the qualification's profile of a line feed, over one supported row",
        "the hardware manifest's profiles of type dict holds no member 'a\\nb'",
    ),
    (
        "the profiles without the qualification's profile, over one supported row",
        "the hardware manifest's profiles of type dict holds no member 'absent'",
    ),
    (
        "the qualification without a preservation",
        "the hardware manifest's qualification holds no member preservation",
    ),
    (
        "the qualification without a profile, over one supported row",
        "the hardware manifest's qualification holds no member profile",
    ),
    (
        "the qualification's profile a list, over one supported row",
        "the hardware manifest's profiles of type dict holds no member of type list",
    ),
    (
        "the qualification's profile a number, over one supported row",
        "the hardware manifest's profiles of type dict holds no member 1",
    ),
    (
        "the qualification's profile an object, over one supported row",
        "the hardware manifest's profiles of type dict holds no member of type dict",
    ),
    (
        "the unqualified preservation without an obligation",
        "the preservation qualification holds no member obligation",
    ),
];

static VALUES: LazyLock<Object> =
    LazyLock::new(|| admitted(RECORDED).unwrap_or_else(|why| panic!("{why}")));

static ACCEPTANCE: LazyLock<crate::acceptance::Context> = LazyLock::new(context_support::context);

/// `admitted` returns the values file when [`documents_support::admitted`] admits it and its
/// `recorded` object names the recorded context and the runbooks' rows file each by its name and the
/// SHA-256 of its bytes, and the commit the recorded context names. The error names the first member
/// that differs.
fn admitted(values: &str) -> Result<Object, String> {
    let values = documents_support::admitted(values)?;
    let Some(Value::Object(named)) = values.get("recorded") else {
        return Err("a values file holds an object recorded".to_owned());
    };
    let commit = text_of(record_support::recorded().get("commit"))
        .ok_or("the recorded context names a commit")?;
    let context_digest = python::hexdigest(record_support::CONTEXT.as_bytes());
    let rows_digest = python::hexdigest(RUNBOOK_ROWS.as_bytes());
    for (key, expected) in [
        ("context", record_support::CONTEXT_FILE),
        ("context_sha256", context_digest.as_str()),
        ("context_commit", commit),
        ("runbooks", "runbooks_recorded.json"),
        ("runbooks_sha256", rows_digest.as_str()),
    ] {
        if text_of(named.get(key)) != Some(expected) {
            return Err(format!(
                "the values file names another {key}: {:?}",
                named.get(key)
            ));
        }
    }
    Ok(values)
}

fn object<'v>(value: Option<&'v Value>, what: &str) -> &'v Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn items<'v>(value: Option<&'v Value>, what: &str) -> &'v [Value] {
    match value {
        Some(Value::Array(items)) => items,
        other => panic!("{what} is an array, not {other:?}"),
    }
}

fn word<'v>(value: Option<&'v Value>, what: &str) -> &'v str {
    text_of(value).unwrap_or_else(|| panic!("{what} is a text"))
}

pub(crate) struct Row {
    name: &'static str,
    used: &'static str,
    pub(crate) case: Option<&'static str>,
    pub(crate) value: &'static Object,
    control: Option<&'static str>,
}

const KEYS: [&str; 15] = [
    "name", "use", "case", "record", "files", "context", "judged", "deferred", "owners",
    "runbooks", "docs", "members", "control", "result", "differs",
];

pub(crate) fn rows() -> Vec<Row> {
    items(VALUES.get("rows"), "the rows")
        .iter()
        .map(|row| {
            let value = object(Some(row), "a row");
            for (key, _) in value.iter() {
                assert!(KEYS.iter().any(|name| key == name), "the key {key:?}");
            }
            let name = word(value.get("name"), "a row's name");
            Row {
                name,
                used: word(value.get("use"), name),
                case: value.get("case").map(|case| word(Some(case), name)),
                value,
                control: value
                    .get("control")
                    .map(|control| word(Some(control), name)),
            }
        })
        .collect()
}

fn table(
    value: Option<&'static Value>,
    committed: &[(&'static str, &'static str)],
) -> Vec<(&'static str, &'static str)> {
    let Some(value) = value else {
        return committed.to_vec();
    };
    items(Some(value), "a table")
        .iter()
        .map(|pair| {
            let pair = items(Some(pair), "a pair");
            (word(pair.first(), "a key"), word(pair.get(1), "a value"))
        })
        .collect()
}

fn texts(value: Option<&Value>, what: &str) -> Vec<Text> {
    items(value, what)
        .iter()
        .map(|item| match item {
            Value::String(text) => text.clone(),
            other => panic!("{what} holds a text, not {other:?}"),
        })
        .collect()
}

fn edits(row: &Row, key: &str) -> Value {
    row.value
        .get(key)
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

/// `world` returns the recorded record and a [`Committed`] over the recorded context, each with the
/// row's edits applied: `record` to the record, `files` to the pinned files, and `context` to an
/// object of the acceptance record, the fault-injection profiles, the game-day catalog and the five
/// further members of `committed`. `context.root` is `root`, which runbook files resolve under;
/// `acceptance_ctx` is the acceptance context of its test support and `log` is null.
pub(crate) fn world(row: &Row, root: &Path) -> (Value, Committed) {
    let mut files = Object::new();
    files.insert("files", edits(row, "files"));
    let (_, mut context) = record_support::edited(&Value::Object(files), root.to_path_buf());
    let mut record = Object::new();
    record.insert("record", edits(row, "record"));
    let [record, _] = record_support::edited_documents(&Value::Object(record));
    let mut members = object(VALUES.get("committed"), "the committed members").clone();
    members.insert("acceptance", context.acceptance.clone());
    members.insert("fis", context.fis.clone());
    members.insert("gamedays", context.gamedays.clone().unwrap_or(Value::Null));
    let mut members = Value::Object(members);
    apply(&mut members, &edits(row, "context"));
    let members = object(Some(&members), "the edited members");
    let member = |key: &str| {
        members
            .get(key)
            .cloned()
            .unwrap_or_else(|| panic!("the members hold {key}"))
    };
    context.acceptance = member("acceptance");
    context.fis = member("fis");
    context.gamedays = match member("gamedays") {
        Value::Null => None,
        gamedays => Some(gamedays),
    };
    let committed = Committed {
        context,
        acceptance_gates: texts(members.get("acceptance_gates"), "the acceptance gates"),
        document: member("document"),
        hit_gate_open: texts(members.get("hit_gate_open"), "the hit gate's items"),
        quint_blocked: member("quint_blocked"),
        end_cases: items(members.get("end_cases"), "the end cases").to_vec(),
        acceptance_ctx: ACCEPTANCE.clone(),
        log: Value::Null,
    };
    (record, committed)
}

/// `shaped` returns `report` whole for a row without `members`, and otherwise an object of the value
/// at each member path under the path joined by `/`. A path ending in `*` reads the keys of the object
/// it reaches; `shaped` omits paths that reach no member.
fn shaped(report: Object, members: Option<&Value>) -> Value {
    let Some(members) = members else {
        return Value::Object(report);
    };
    let report = Value::Object(report);
    let mut found = Object::new();
    for path in items(Some(members), "the members") {
        let path: Vec<&str> = items(Some(path), "a member path")
            .iter()
            .map(|key| word(Some(key), "a member key"))
            .collect();
        let mut value = Some(report.clone());
        for key in &path {
            value = match (value, *key) {
                (Some(Value::Object(object)), "*") => Some(Value::Array(
                    object
                        .iter()
                        .map(|(name, _)| Value::String(name.clone()))
                        .collect(),
                )),
                (Some(Value::Object(object)), key) => object.get(key).cloned(),
                _ => None,
            };
        }
        if let Some(value) = value {
            found.insert(path.join("/"), value);
        }
    }
    Value::Object(found)
}

/// When `row` names a runbooks' row, `lay` writes that row's documents. Otherwise, `lay` checks the
/// path and text of every document in the row's `docs`, then removes `docs` and `elsewhere.json`
/// under `planted.root` where present, then creates those documents.
fn lay(planted: &Planted, row: &Row, runbook_rows: &[runbooks::Row]) {
    if let Some(name) = row.value.get("runbooks") {
        assert!(row.value.get("docs").is_none(), "{}", row.name);
        laid(planted, named(runbook_rows, word(Some(name), row.name)));
        return;
    }
    let mut documents = Vec::new();
    if let Some(docs) = row.value.get("docs") {
        for (path, content) in object(Some(docs), "the documents").iter() {
            let relative = path.to_os().expect("a document path has an encoding");
            let content = word(Some(content), "a document");
            assert!(
                Path::new(&relative)
                    .components()
                    .all(|part| matches!(part, std::path::Component::Normal(_)))
                    && (path.starts_with(&Text::from("docs/")) || *path == "elsewhere.json")
                    && !path.ends_with(&Text::from(".rs"))
                    && !path.ends_with(&Text::from(".py"))
                    && content.is_ascii()
                    && !content.starts_with('<'),
                "{}: the document {path:?}",
                row.name
            );
            documents.push((relative, content));
        }
    }
    for gone in ["docs", "elsewhere.json"] {
        let at = planted.root.join(gone);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_dir() => fs::remove_dir_all(&at).expect("the documents go"),
            Ok(_) => fs::remove_file(&at).expect("the document goes"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!("{}: {error}", at.display()),
        }
    }
    for (relative, content) in documents {
        let at = planted.root.join(relative);
        fs::create_dir_all(at.parent().expect("a document has a directory"))
            .expect("the document's directory is made");
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&at)
            .expect("the document is created");
        std::io::Write::write_all(&mut file, content.as_bytes()).expect("the document is written");
    }
}

/// When `root` and the refusal sentence are valid UTF-8, `rooted` replaces each occurrence of `root`
/// with `<root>`, the form the rows record a scratch path in.
fn rooted(got: Result<Value, Refusal>, root: &Path) -> Result<Value, Refusal> {
    got.map_err(|refusal| {
        let (Some(sentence), Some(shown)) = (refusal.sentence().to_str(), root.to_str()) else {
            return refusal;
        };
        let sentence = Text::from(sentence.replace(shown, "<root>"));
        match refusal.kind() {
            Kind::Refused => Refusal::refused(sentence),
            Kind::Fault => Refusal::fault(sentence),
        }
    })
}

/// `ran` returns the outcome of the row's function over the row's world. A row of the whole check
/// lays its documents on `planted` and builds its `Sources` from the stand-ins; the deferred gates
/// and the owning judges are the row's tables, or the committed ones where the row holds none.
fn ran(
    row: &Row,
    planted: Option<&Planted>,
    runbook_rows: &[runbooks::Row],
) -> Result<Value, Refusal> {
    if row.used == "check" {
        let planted = planted.expect("a row of the whole check runs over a tree");
        lay(planted, row, runbook_rows);
        let mut sources = built(&planted.root, &planted.tools);
        assert_eq!(sources.python(), planted.tools.python.as_os_str());
        assert_eq!(sources.cargo(), planted.tools.cargo.as_os_str());
        return whole(row, &planted.root, &mut sources);
    }
    let deferred = table(row.value.get("deferred"), &DEFERRED);
    let (record, ctx) = world(row, Path::new(NO_ROOT));
    let record = object(Some(&record), row.name);
    let judged = object(row.value.get("judged"), row.name);
    match row.used {
        "contradictions" => contradictions(record, &ctx, judged, &deferred),
        "check_gates" => check_gates(record, &ctx, judged, &deferred),
        other => panic!("{}: the function {other}", row.name),
    }
    .map(Value::Object)
}

fn whole(row: &Row, root: &Path, sources: &mut Sources) -> Result<Value, Refusal> {
    let deferred = table(row.value.get("deferred"), &DEFERRED);
    let owners = table(row.value.get("owners"), &GAMEDAY_JUDGES);
    let (record, ctx) = world(row, root);
    let got = check(&record, &ctx, sources, &deferred, &owners)
        .map(|report| shaped(report, row.value.get("members")));
    rooted(got, root)
}

/// Two recorded reasons name the acceptance check by a script's file name, and the library names
/// that check by the tool `acceptance`.
const RECORDED_LISTS: &str = "acceptance.py check lists";
const LISTS: &str = "acceptance check lists";

/// What a text holds ahead of its first reason: nothing where the text is a reason of a report or
/// of a receipt, and the words of a refused lift up to its reasons for each of the two gates that
/// take a reason opening with [`LISTS`].
const OPENINGS: [&str; 3] = [
    "",
    "malformed readiness record: gate store-qualification is lifted while ",
    "malformed readiness record: gate acceptance is lifted while ",
];

/// `spoken` returns `recorded` as the library writes it: [`LISTS`] where a text of `recorded` holds
/// [`RECORDED_LISTS`] directly behind one of [`OPENINGS`], with every key, every other member and
/// every other byte of such a text as recorded.
pub(crate) fn spoken(recorded: &Value) -> Value {
    match recorded {
        Value::String(text) => {
            for lead in OPENINGS {
                let mut opening = Text::from(lead);
                opening.push_str(RECORDED_LISTS);
                if text.starts_with(&opening) {
                    let mut named = Text::from(lead);
                    named.push_str(LISTS);
                    named.push_range(text, opening.as_bytes().len()..text.as_bytes().len());
                    return Value::String(named);
                }
            }
            recorded.clone()
        }
        Value::Array(items) => Value::Array(items.iter().map(spoken).collect()),
        Value::Object(object) => {
            let mut found = Object::new();
            for (key, value) in object.iter() {
                found.insert(key.clone(), spoken(value));
            }
            Value::Object(found)
        }
        other => other.clone(),
    }
}

/// `outcome` reads the row's `differs` where it holds one: the library's own outcome on an input
/// where it differs from the script's recorded `result`.
fn outcome(row: &Row) -> (&'static str, &'static Value) {
    let result = object(
        row.value.get("differs").or_else(|| row.value.get("result")),
        row.name,
    );
    let mut members = result.iter();
    let (Some((key, value)), None) = (members.next(), members.next()) else {
        panic!("{}: an outcome holds one member", row.name);
    };
    let key = match key.to_str() {
        Some("value") => "value",
        Some("refused") => "refused",
        Some("raised") => "raised",
        other => panic!("{}: the outcome {other:?}", row.name),
    };
    (key, value)
}

/// `holds` asserts the recorded outcome as [`spoken`] gives it: the value, the refusal with its
/// sentence, or a fault with the library's sentence of [`FAULTS`]. A recorded `KeyError` names a key
/// that the sentence ends in behind `no member` or `no gate`, bare or as [`Text::repr`] writes it;
/// every other recorded class is `TypeError`, `AttributeError` or `IndexError`.
fn holds(row: &Row, got: &Result<Value, Refusal>) {
    let (key, value) = outcome(row);
    let value = &spoken(value);
    match (key, got) {
        ("value", Ok(got)) => assert_eq!(got, value, "{}", row.name),
        ("refused", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{}", row.name);
            assert_eq!(
                &Value::String(refusal.sentence().clone()),
                value,
                "{}",
                row.name
            );
        }
        ("raised", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{}: {refusal:?}", row.name);
            let sentence = FAULTS
                .iter()
                .find(|(name, _)| *name == row.name)
                .map(|(_, sentence)| *sentence)
                .unwrap_or_else(|| panic!("{}: the fault's sentence is listed", row.name));
            assert_eq!(refusal.sentence(), &Text::from(sentence), "{}", row.name);
            let Value::String(raised) = value else {
                panic!("{}: the raised class is a text", row.name);
            };
            if raised.starts_with(&Text::from("KeyError ")) {
                let (_, key) = raised.partition(b' ');
                let sentence = Text::from(sentence);
                assert!(
                    !key.is_empty()
                        && [key.clone(), Text::from(key.repr())].iter().any(|shown| {
                            [" no member ", " no gate "].iter().any(|lead| {
                                let mut tail = Text::from(*lead);
                                tail.push_text(shown);
                                sentence.ends_with(&tail)
                            })
                        }),
                    "{}: {sentence:?} names the key {key:?}",
                    row.name
                );
            } else {
                assert!(
                    ["TypeError", "AttributeError", "IndexError"]
                        .iter()
                        .any(|class| *raised == *class),
                    "{}: the raised class {raised:?}",
                    row.name
                );
            }
        }
        (key, got) => panic!("{}: {got:?} where the outcome is {key} {value:?}", row.name),
    }
}

fn checked(rows: &[&Row]) {
    let tree = rows.iter().any(|row| row.used == "check");
    let planted = tree.then(planted);
    let runbook_rows = if tree { runbooks::rows() } else { Vec::new() };
    for row in rows {
        holds(row, &ran(row, planted.as_ref(), &runbook_rows));
    }
}

fn case_rows(case: &str, count: usize) {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case == Some(case)).collect();
    assert_eq!(held.len(), count, "{case}");
    checked(&held);
}

#[test]
fn the_base_record_lists_every_gate_open_and_reads_not_ready() {
    case_rows(
        "the_base_record_lists_every_gate_open_and_reads_not_ready",
        1,
    );
}

#[test]
fn a_gate_dropped_added_or_reshaped_is_refused() {
    case_rows("a_gate_dropped_added_or_reshaped_is_refused", 10);
}

#[test]
fn a_lift_the_repository_evidence_contradicts_is_refused() {
    case_rows("a_lift_the_repository_evidence_contradicts_is_refused", 16);
}

#[test]
fn a_lift_is_admitted_once_the_evidence_that_contradicted_it_is_gone() {
    case_rows(
        "a_lift_is_admitted_once_the_evidence_that_contradicted_it_is_gone",
        7,
    );
}

#[test]
fn each_hardware_gate_keeps_its_own_contradiction_on_a_supported_row() {
    case_rows(
        "each_hardware_gate_keeps_its_own_contradiction_on_a_supported_row",
        18,
    );
}

#[test]
fn a_row_counts_only_with_its_prefix_its_machine_and_supported() {
    case_rows(
        "a_row_counts_only_with_its_prefix_its_machine_and_supported",
        15,
    );
}

#[test]
fn a_lift_the_repository_holds_no_evidence_for_leaves_the_gate_off_the_open_list() {
    case_rows(
        "a_lift_the_repository_holds_no_evidence_for_leaves_the_gate_off_the_open_list",
        4,
    );
}

#[test]
fn a_null_pin_is_an_open_item_and_never_a_match() {
    case_rows("a_null_pin_is_an_open_item_and_never_a_match", 8);
}

#[test]
fn the_parent_is_the_contract_the_acceptance_record_pins_and_the_plan() {
    case_rows(
        "the_parent_is_the_contract_the_acceptance_record_pins_and_the_plan",
        8,
    );
}

#[test]
fn the_record_shape_kinds_and_version_are_fixed() {
    case_rows("the_record_shape_kinds_and_version_are_fixed", 7);
}

#[test]
fn a_container_of_another_json_type_is_refused_by_its_own_rule() {
    case_rows(
        "a_container_of_another_json_type_is_refused_by_its_own_rule",
        6,
    );
}

#[test]
fn a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift() {
    case_rows(
        "a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift",
        2,
    );
}

#[test]
fn a_null_max_age_prints_policy_undefined_under_evidence_age() {
    case_rows(
        "a_null_max_age_prints_policy_undefined_under_evidence_age",
        4,
    );
}

#[test]
fn every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open() {
    case_rows(
        "every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open",
        5,
    );
}

#[test]
fn a_not_applicable_item_is_reported_and_stays_open_until_approved() {
    case_rows(
        "a_not_applicable_item_is_reported_and_stays_open_until_approved",
        4,
    );
}

#[test]
fn the_index_is_judged_from_the_bytes_its_pin_covers() {
    case_rows("the_index_is_judged_from_the_bytes_its_pin_covers", 9);
}

#[test]
fn an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused() {
    case_rows(
        "an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused",
        4,
    );
}

#[test]
fn an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check() {
    case_rows(
        "an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check",
        3,
    );
}

#[test]
fn a_paging_slug_with_no_index_entry_is_refused() {
    case_rows("a_paging_slug_with_no_index_entry_is_refused", 4);
}

#[test]
fn an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open() {
    case_rows("an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open", 6);
}

#[test]
fn an_entry_naming_an_unknown_alarm_is_refused() {
    case_rows("an_entry_naming_an_unknown_alarm_is_refused", 1);
}

#[test]
fn a_runbook_edited_after_verification_reads_stale_and_exits_clean() {
    case_rows(
        "a_runbook_edited_after_verification_reads_stale_and_exits_clean",
        6,
    );
}

#[test]
fn a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale() {
    case_rows(
        "a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale",
        6,
    );
}

#[test]
fn a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations() {
    case_rows(
        "a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations",
        3,
    );
}

#[test]
fn entries_sharing_a_file_agree_on_verification_and_rehearsal() {
    case_rows(
        "entries_sharing_a_file_agree_on_verification_and_rehearsal",
        23,
    );
}

#[test]
fn a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors() {
    case_rows(
        "a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors",
        7,
    );
}

#[test]
fn a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open() {
    case_rows(
        "a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open",
        6,
    );
}

#[test]
fn every_ticket_row_without_an_entry_is_listed() {
    case_rows("every_ticket_row_without_an_entry_is_listed", 3);
}

#[test]
fn an_entry_and_the_catalog_rows_that_link_it_name_each_other() {
    case_rows(
        "an_entry_and_the_catalog_rows_that_link_it_name_each_other",
        10,
    );
}

#[test]
fn one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id() {
    case_rows(
        "one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id",
        3,
    );
}

#[test]
fn entries_sharing_a_file_name_the_same_actions() {
    case_rows("entries_sharing_a_file_name_the_same_actions", 7);
}

#[test]
fn a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate() {
    case_rows(
        "a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate",
        11,
    );
}

#[test]
fn a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line() {
    case_rows(
        "a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line",
        15,
    );
}

#[test]
fn the_base_context_checks_when_the_committed_catalog_names_a_runbook() {
    case_rows(
        "the_base_context_checks_when_the_committed_catalog_names_a_runbook",
        1,
    );
}

#[test]
fn set_budgets_and_met_prerequisites_unblock_the_packages() {
    case_rows("set_budgets_and_met_prerequisites_unblock_the_packages", 2);
}

#[test]
fn an_unpinned_catalog_keeps_the_budgets_gate_open() {
    case_rows("an_unpinned_catalog_keeps_the_budgets_gate_open", 2);
}

#[test]
fn an_absent_catalog_lists_no_package_and_keeps_its_gates_open() {
    case_rows(
        "an_absent_catalog_lists_no_package_and_keeps_its_gates_open",
        4,
    );
}

#[test]
fn a_paging_runbook_rehearsed_at_the_tabletop_alone_never_reads_ready() {
    case_rows(
        "a_paging_runbook_rehearsed_at_the_tabletop_alone_never_reads_ready",
        1,
    );
}

/// The library's outcome differs from the script's on the rows that record it in `differs`: an
/// obligation containing a code point that Unicode 13.0 leaves unassigned retains the code point,
/// which the script's `repr` escapes.
#[test]
fn the_differing_rows_hold_another_outcome_than_the_script_s() {
    let rows = rows();
    let differing: Vec<&Row> = rows
        .iter()
        .filter(|row| row.value.get("differs").is_some())
        .collect();
    assert_eq!(
        differing.iter().map(|row| row.name).collect::<Vec<_>>(),
        [
            "an unqualified preservation whose obligation is a list of an unassigned code point",
            "gate suffix-damage lifted over an obligation that is a list of an unassigned code point",
        ]
    );
    for row in &differing {
        assert_ne!(
            row.value.get("differs"),
            row.value.get("result"),
            "{}",
            row.name
        );
    }
    checked(&differing);
}

/// A pinned file held twice is a fault under a null pin, where the same files holding it once give
/// the null pin's reason.
#[test]
fn a_pinned_file_held_twice_is_a_fault_beside_one_held_once() {
    let rows = rows();
    let row = rows
        .iter()
        .find(|row| row.name == "contradictions: the alarm pin null over no file")
        .expect("the null pin's row");
    holds(row, &ran(row, None, &[]));
    let (record, mut ctx) = world(row, Path::new(NO_ROOT));
    ctx.context
        .files
        .push(("alarms_sha256", Some(b"{\"rows\": []}".to_vec())));
    let judged = object(row.value.get("judged"), row.name);
    let refusal = contradictions(object(Some(&record), row.name), &ctx, judged, &[])
        .expect_err("a file held twice");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence(),
        &Text::from("the pinned files hold the member alarms_sha256 twice")
    );
}

/// A check whose `Sources` stands over another scratch root than its context's is a fault naming
/// both roots, for an index entry that anchors an action and for a record the keys rule refuses, and
/// returns before launching a stand-in or Git; over one root, the anchored row starts the Python
/// stand-in and Git's listing and gives the recorded report, and the other row gives the recorded
/// refusal.
#[test]
fn a_check_over_two_roots_is_a_fault() {
    let rows = rows();
    let runbook_rows = runbooks::rows();
    let arrangement = "the_index_is_judged_from_the_bytes_its_pin_covers 1";
    let row = |name: &str| {
        rows.iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("the row {name}"))
    };
    let (anchored, keyed) = (
        row(&format!("{arrangement}: the whole check")),
        row("record: a key extra"),
    );
    let (one, other) = (planted(), planted());
    laid(&one, named(&runbook_rows, arrangement));
    laid(&other, named(&runbook_rows, arrangement));
    let trace = one.scratch.0.join("git.trace");
    let traced = |planted: &Planted| {
        let mut environ = tracked_tree::environ();
        environ.push(("GIT_TRACE".into(), trace.clone().into_os_string()));
        Sources::new(planted.root.clone(), planted.root.clone(), environ)
            .with_cargo(planted.tools.cargo.clone())
            .with_python(planted.tools.python.clone())
    };
    let two_roots = crate::text::text!(
        "the sources' root ",
        other.root.as_path(),
        " is not the context's root ",
        one.root.as_path()
    );
    for row in [anchored, keyed] {
        let (record, ctx) = world(row, &one.root);
        let refusal = check(
            &record,
            &ctx,
            &mut traced(&other),
            &DEFERRED,
            &GAMEDAY_JUDGES,
        )
        .expect_err("two roots");
        assert_eq!(refusal.kind(), Kind::Fault, "{}", row.name);
        assert_eq!(refusal.sentence(), &two_roots, "{}", row.name);
    }
    assert_eq!(starts(&other.tools.log), Vec::<String>::new());
    assert_eq!(starts(&one.tools.log), Vec::<String>::new());
    assert_eq!(starts(&trace), Vec::<String>::new());
    holds(keyed, &whole(keyed, &one.root, &mut traced(&one)));
    holds(anchored, &whole(anchored, &one.root, &mut traced(&one)));
    assert!(starts(&one.tools.log).iter().any(|start| start == "python"));
    let traced_starts = starts(&trace);
    assert!(
        traced_starts.iter().any(|line| line.contains("ls-files")),
        "{traced_starts:?}"
    );
}

/// A gate that two pairs of `deferred` name takes both reasons in the pairs' order, and its lift is
/// refused with both joined; one pair gives its reason alone.
#[test]
fn a_gate_deferred_twice_takes_both_reasons() {
    let rows = rows();
    let row = rows
        .iter()
        .find(|row| row.name == "contradictions: no evidence contradicts")
        .expect("the quiet row");
    let (record, ctx) = world(row, Path::new(NO_ROOT));
    let judged = object(row.value.get("judged"), row.name);
    let (first, second) = ("a first reason", "a second reason");
    let reasons = |deferred: &[(&str, &str)]| {
        contradictions(object(Some(&record), row.name), &ctx, judged, deferred)
            .expect("the contradictions")
            .get("models")
            .cloned()
    };
    let listed = |names: &[&str]| {
        Value::Array(
            names
                .iter()
                .map(|name| Value::String(Text::from(*name)))
                .collect(),
        )
    };
    assert_eq!(reasons(&[("models", first)]), Some(listed(&[first])));
    let twice = [("models", first), ("models", second)];
    assert_eq!(reasons(&twice), Some(listed(&[first, second])));
    let mut lifted = object(Some(&record), row.name).clone();
    let Some(Value::Object(gates)) = lifted.get_mut("gates") else {
        panic!("the record holds its gates");
    };
    let Some(Value::Object(models)) = gates.get_mut("models") else {
        panic!("the gates hold models");
    };
    models.insert("lifted", Value::Bool(true));
    let refusal = check_gates(&lifted, &ctx, judged, &twice).expect_err("a deferred lift");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence(),
        &Text::from(
            "malformed readiness record: gate models is lifted while a first reason; a second reason"
        )
    );
}

const STORE_GATE: &str =
    "acceptance check lists the store gate 'Conditional: #123 records no ST1 to ST8 qualification'";
const ONE_OPEN: &str = "acceptance check lists 1 open gates, so no receipt is accepted";

/// The library gives the store gate's reason and the open gates' count under [`LISTS`], in a list
/// of reasons and as the first reason of a refused lift, where the rows hold the same sentences
/// under [`RECORDED_LISTS`]. The two rows files hold [`RECORDED_LISTS`] 17 and 4 times, each time
/// directly behind one of [`OPENINGS`], and [`LISTS`] nowhere, so [`spoken`] changes that one word
/// of 21 texts. The recorded word stays as written behind a text's first reason, behind the lead
/// of another gate's lift, and in a key.
#[test]
fn the_reasons_of_the_open_acceptance_gates_are_given_under_the_tool_s_name() {
    let rows = rows();
    let row = |name: &str| {
        rows.iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("the row {name}"))
    };
    let text = |written: &str| Value::String(Text::from(written));
    let recorded = |sentence: &str| text(&sentence.replacen(LISTS, RECORDED_LISTS, 1));
    let unlifted = row("check_gates: gate store-qualification unlifted over its reason");
    let reasons = |written: &dyn Fn(&str) -> Value| {
        let mut reasons = Object::new();
        reasons.insert(
            "store-qualification",
            Value::Array(vec![written(STORE_GATE)]),
        );
        reasons.insert("acceptance", Value::Array(vec![written(ONE_OPEN)]));
        Value::Object(reasons)
    };
    let found = ran(unlifted, None, &[]).expect("the unlifted gates check");
    assert_eq!(found, reasons(&text));
    assert_eq!(outcome(unlifted), ("value", &reasons(&recorded)));
    for (name, gate, reason) in [
        (
            "check_gates: gate store-qualification lifted over its reason",
            "store-qualification",
            STORE_GATE,
        ),
        (
            "check_gates: acceptance and suffix-damage lifted, acceptance first among the reasons",
            "acceptance",
            ONE_OPEN,
        ),
    ] {
        let lifted = row(name);
        let refusal = ran(lifted, None, &[]).expect_err("a contradicted lift");
        let sentence = format!("malformed readiness record: gate {gate} is lifted while {reason}");
        assert_eq!(refusal.kind(), Kind::Refused, "{name}");
        assert_eq!(refusal.sentence().to_string(), sentence, "{name}");
        assert_eq!(outcome(lifted), ("refused", &recorded(&sentence)), "{name}");
    }
    for (written, named) in [
        (
            "acceptance.py check lists the store gate 'acceptance.py check lists'",
            "acceptance check lists the store gate 'acceptance.py check lists'",
        ),
        (
            "malformed readiness record: gate acceptance is lifted while acceptance.py check lists 1 open gates; acceptance.py check lists",
            "malformed readiness record: gate acceptance is lifted while acceptance check lists 1 open gates; acceptance.py check lists",
        ),
    ] {
        assert_eq!(spoken(&text(written)), text(named));
    }
    for kept in [
        "a first reason; acceptance.py check lists 1 open gates",
        "malformed readiness record: gate acceptance is lifted while a first reason; acceptance.py check lists 1 open gates",
        "malformed readiness record: gate models is lifted while acceptance.py check lists 1 open gates",
    ] {
        assert_eq!(spoken(&text(kept)), text(kept));
    }
    let keyed = |reason: &str| {
        let mut keyed = Object::new();
        keyed.insert(
            RECORDED_LISTS,
            Value::Array(vec![text(reason), Value::Null]),
        );
        Value::Object(keyed)
    };
    assert_eq!(
        spoken(&keyed("acceptance.py check lists 2 open gates")),
        keyed("acceptance check lists 2 open gates")
    );
    for (file, held) in [(RECORDED, 17), (RECEIPTS, 4)] {
        assert_eq!(file.matches(RECORDED_LISTS).count(), held);
        assert!(!file.contains(LISTS));
        let document = json::parse_unique(file).expect("a rows file is JSON");
        let written = json::line(&spoken(&document));
        assert_eq!(written.matches(LISTS).count(), held);
        assert!(!written.contains(RECORDED_LISTS));
    }
}

#[test]
fn the_first_owners_pair_for_a_package_names_its_judge() {
    let rows = rows();
    let runbook_rows = runbooks::rows();
    let row = rows
        .iter()
        .find(|row| {
            row.case == Some("a_paging_runbook_rehearsed_at_the_tabletop_alone_never_reads_ready")
        })
        .expect("the tabletop row");
    let owners = table(row.value.get("owners"), &GAMEDAY_JUDGES);
    let (id, _) = *owners
        .iter()
        .find(|(_, judge)| *judge == "scripts/stand-in-judge.py")
        .expect("a stand-in judge's pair");
    let another = (id, "scripts/another-judge.py");
    let planted = planted();
    lay(&planted, row, &runbook_rows);
    let deferred = table(row.value.get("deferred"), &DEFERRED);
    let (record, ctx) = world(row, &planted.root);
    let run = |owners: &[(&str, &str)]| {
        let mut sources = built(&planted.root, &planted.tools);
        let got = check(&record, &ctx, &mut sources, &deferred, owners)
            .map(|report| shaped(report, row.value.get("members")));
        rooted(got, &planted.root)
    };
    let behind: Vec<_> = owners.iter().copied().chain([another]).collect();
    holds(row, &run(&behind));
    let ahead: Vec<_> = [another]
        .into_iter()
        .chain(owners.iter().copied())
        .collect();
    let refusal = run(&ahead).expect_err("another judge first");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(
        refusal.sentence(),
        &Text::from(
            "malformed game-day catalog: GD-1 judge is not 'scripts/another-judge.py', the owning \
             judge GAMEDAY_JUDGES fixes: a package names its owning judge by the receipt's key, that \
             of the judge `judge` reruns over its records, or null when none does"
        )
    );
}

#[test]
fn the_values_are_recorded_by_the_release_at_the_documents_commit() {
    let head = object(VALUES.get("recorded"), "the head");
    assert_eq!(word(head.get("python"), "the release"), "3.9.25");
    assert_eq!(
        word(head.get("commit"), "the commit"),
        documents_support::head("commit")
    );
    assert!(word(head.get("program"), "the program").contains("def run(row):"));
    let mut other = RECORDED.replacen("context_sha256\": \"", "context_sha256\": \"0", 1);
    assert!(admitted(&other).is_err(), "another context digest");
    other = RECORDED.replacen("runbooks_sha256\": \"", "runbooks_sha256\": \"0", 1);
    assert!(admitted(&other).is_err(), "another runbooks' rows digest");
    assert!(admitted(RECORDED).is_ok());
}

/// The recorded tables are the library's, so a row that holds no table runs under the committed
/// ones.
#[test]
fn the_recorded_deferred_gates_and_owning_judges_are_the_library_s() {
    assert_eq!(table(VALUES.get("deferred"), &[]), DEFERRED.to_vec());
    assert_eq!(table(VALUES.get("owners"), &[]), GAMEDAY_JUDGES.to_vec());
}

#[test]
fn each_row_of_no_carried_case_gives_the_script_s_result() {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case.is_none()).collect();
    assert_eq!(held.len(), 188);
    checked(&held);
}

/// Before comparing outcomes, the test selects the row's `members` from the control's full report
/// when only the row specifies `members`.
#[test]
fn each_row_holds_another_outcome_than_its_control() {
    let rows = rows();
    let mut controlled = 0;
    for row in &rows {
        let Some(control) = row.control else {
            continue;
        };
        let control = rows
            .iter()
            .find(|other| other.name == control)
            .unwrap_or_else(|| panic!("{}: the control {control}", row.name));
        let mut outcome = object(control.value.get("result"), control.name).clone();
        if let (Some(Value::Object(report)), Some(members), None) = (
            outcome.get("value").cloned(),
            row.value.get("members"),
            control.value.get("members"),
        ) {
            outcome.insert("value", shaped(report, Some(members)));
        }
        assert_ne!(
            row.value.get("result"),
            Some(&Value::Object(outcome)),
            "{}",
            row.name
        );
        controlled += 1;
    }
    assert!(controlled > 200, "{controlled}");
}

/// For each named arrangement where the whole check returns a report, alone or with a gate lifted,
/// the report's `runbooks` and `alarm_cross_check` match the runbook check's `statuses` and
/// `cross_check` over the same arrangement.
#[test]
fn the_whole_check_reports_the_runbook_check_s_statuses_and_cross_check() {
    let rows = rows();
    let runbook_rows = runbooks::rows();
    let planted = planted();
    let mut compared = 0;
    for row in &rows {
        let Some(name) = row.value.get("runbooks") else {
            continue;
        };
        let name = word(Some(name), row.name);
        if !row.name.starts_with(&format!("{name}: ")) {
            continue;
        }
        let Ok(Value::Object(report)) = ran(row, Some(&planted), &runbook_rows) else {
            continue;
        };
        let Ok(Value::Object(checked)) = runbooks::ran(named(&runbook_rows, name), Some(&planted))
        else {
            panic!(
                "{}: the runbook check passes where the whole check does",
                row.name
            );
        };
        assert_eq!(
            report.get("runbooks"),
            checked.get("statuses"),
            "{}",
            row.name
        );
        assert_eq!(
            report.get("alarm_cross_check"),
            checked.get("cross_check"),
            "{}",
            row.name
        );
        compared += 1;
    }
    assert_eq!(compared, 49);
}

/// The shims' directory leads `PATH` and holds a `cargo` and a `python3` that log their starts. Over
/// one laid tree, `Sources` configured with explicit stand-in paths starts no command for the base
/// record, whose index is empty, and starts the Python stand-in for an index entry that anchors an
/// action, with the shims' log empty; when configured with the bare names `cargo` and `python3`,
/// `Sources` starts the shim for that entry, confirming that the log detects `PATH` lookup.
#[test]
fn a_check_starts_the_stand_ins_alone() {
    let rows = rows();
    let runbook_rows = runbooks::rows();
    let row = |name: &str| {
        rows.iter()
            .find(|row| row.name == name)
            .unwrap_or_else(|| panic!("the row {name}"))
    };
    let arrangement = "the_index_is_judged_from_the_bytes_its_pin_covers 1";
    let (base, entry) = (
        row("the base record"),
        row(&format!("{arrangement}: the whole check")),
    );
    let planted = planted();
    laid(&planted, named(&runbook_rows, arrangement));
    let shims = planted.scratch.0.join("shims");
    std::os::unix::fs::DirBuilderExt::mode(&mut fs::DirBuilder::new(), 0o700)
        .create(&shims)
        .expect("the shims' directory is made");
    let tree = object(
        documents_support::object(RUNBOOK_ROWS)
            .expect("the runbooks' rows parse")
            .get("tree"),
        "the tree",
    )
    .clone();
    let declared: Vec<&str> = items(tree.get("declared"), "the declarations")
        .iter()
        .map(|line| word(Some(line), "a declaration"))
        .collect();
    let shim = module_stand_ins(&shims, &declared);
    std::os::unix::fs::symlink(&shim.python, shims.join("python3")).expect("python3 is linked");
    let mut environ = tracked_tree::environ();
    let path = std::env::join_paths(
        std::iter::once(shims.clone()).chain(
            environ
                .iter()
                .filter(|(name, _)| name == "PATH")
                .flat_map(|(_, value)| std::env::split_paths(value).collect::<Vec<_>>()),
        ),
    )
    .expect("the path joins");
    environ.retain(|(name, _)| name != "PATH");
    environ.push(("PATH".into(), path));
    let trace = planted.scratch.0.join("git.trace");
    environ.push(("GIT_TRACE".into(), trace.clone().into_os_string()));
    let by_name = || Sources::new(planted.root.clone(), planted.root.clone(), environ.clone());
    let by_path = || {
        by_name()
            .with_cargo(planted.tools.cargo.clone())
            .with_python(planted.tools.python.clone())
    };
    holds(base, &whole(base, &planted.root, &mut by_path()));
    assert_eq!(starts(&planted.tools.log), Vec::<String>::new());
    assert_eq!(starts(&trace), Vec::<String>::new());
    holds(entry, &whole(entry, &planted.root, &mut by_path()));
    let traced = starts(&trace);
    assert!(
        traced.iter().any(|line| line.contains("ls-files")),
        "{traced:?}"
    );
    let logged = starts(&planted.tools.log);
    assert!(logged.iter().any(|start| start == "python"), "{logged:?}");
    assert!(
        logged
            .iter()
            .all(|start| STAND_INS.contains(&start.as_str())),
        "{logged:?}"
    );
    assert_eq!(starts(&shim.log), Vec::<String>::new());
    holds(entry, &whole(entry, &planted.root, &mut by_name()));
    assert_eq!(starts(&shim.log), ["python"]);
    assert_eq!(starts(&planted.tools.log), logged);
}
