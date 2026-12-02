//! The cases hold [`read_index`], [`check_rehearsal`] and [`check_entry`] to the results that
//! `entry_recorded.json` records for each arrangement. A row of [`check_entry`] runs over a scratch
//! tree of the recorded sources, tracked with git, with the row's runbooks and README written beside
//! them, and builds its `Sources` with stand-ins for Cargo, the lister and the Python command.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::{GUIDE, check_entry, check_rehearsal, read_index};
use crate::environ::{Environ, get, remove, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::paths::tests::Scratch;
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::sources::tests::{ModuleStandIns, module_stand_ins, python};
use crate::readiness::{INPUT_LIMIT, Seen, check_sections, readme_text};
use crate::text::Text;

const RECORDED: &str = include_str!("entry_recorded.json");

static VALUES: std::sync::LazyLock<Object> = std::sync::LazyLock::new(|| {
    documents_support::admitted(RECORDED).unwrap_or_else(|why| panic!("{why}"))
});

struct Row {
    name: &'static str,
    used: &'static str,
    case: Option<&'static str>,
    files: Option<&'static Object>,
    args: &'static Object,
    pair: Option<&'static str>,
    result: &'static Value,
    differs: Option<&'static Value>,
    calls: Option<&'static Object>,
}

const KEYS: [&str; 9] = [
    "name", "use", "case", "files", "args", "pair", "result", "differs", "calls",
];

fn object<'v>(value: Option<&'v Value>, what: &str) -> &'v Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn word<'v>(value: Option<&'v Value>, what: &str) -> &'v str {
    text_of(value).unwrap_or_else(|| panic!("{what} is a text"))
}

fn rows() -> Vec<Row> {
    let Some(Value::Array(rows)) = VALUES.get("rows") else {
        panic!("the values file holds an array rows");
    };
    let rows: Vec<Row> = rows
        .iter()
        .map(|row| {
            let row = object(Some(row), "a row");
            for (key, _) in row.iter() {
                assert!(KEYS.iter().any(|name| key == name), "the key {key:?}");
            }
            let name = word(row.get("name"), "a row's name");
            Row {
                name,
                used: word(row.get("use"), name),
                case: row.get("case").map(|case| word(Some(case), name)),
                files: row.get("files").map(|files| object(Some(files), name)),
                args: object(row.get("args"), name),
                pair: row.get("pair").map(|pair| word(Some(pair), name)),
                result: row
                    .get("result")
                    .unwrap_or_else(|| panic!("{name} holds a result")),
                differs: row.get("differs"),
                calls: row.get("calls").map(|calls| object(Some(calls), name)),
            }
        })
        .collect();
    let names: BTreeSet<&str> = rows.iter().map(|row| row.name).collect();
    assert_eq!(names.len(), rows.len(), "each row has a name of its own");
    rows
}

fn tree() -> &'static Object {
    object(VALUES.get("tree"), "the tree")
}

/// `latin` decodes recorded file bytes and panics on any code point above U+00FF.
fn latin(text: &str) -> Vec<u8> {
    text.chars()
        .map(|code| {
            u8::try_from(u32::from(code)).expect("each code point of a file's text is a byte")
        })
        .collect()
}

fn unbodied(text: &str) -> String {
    match text.strip_prefix("<body>") {
        Some(rest) => format!("{}{rest}", word(tree().get("body"), "the body")),
        None => text.to_owned(),
    }
}

fn written(root: &Path, path: &Text, content: &Value) {
    let at = root.join(path.to_os().expect("a recorded path has an encoding"));
    let content = word(Some(content), "a recorded file");
    if content == "<dir>" {
        fs::create_dir_all(&at).expect("the directory is made");
        return;
    }
    fs::create_dir_all(at.parent().expect("a file has a directory"))
        .expect("the file's directory is made");
    fs::write(&at, latin(&unbodied(content))).expect("the file is written");
}

struct Planted {
    scratch: Scratch,
    root: PathBuf,
    tools: ModuleStandIns,
    traps: PathBuf,
    refusing: std::ffi::OsString,
}

/// The command names a trap takes at the front of a case's `PATH`, so a command started by one of
/// these names without a path runs the trap.
const TRAPPED: [&str; 3] = ["python3", "python", "cargo"];

/// The stand-ins write these names to the start log; a trap writes `real-<name>`.
const STAND_INS: [&str; 4] = ["python", "cargo", "lister", "refusing-lister"];

/// `planted` writes the recorded sources under a fresh scratch directory, tracks them with git and
/// writes the stand-ins beside the tree, with a trap for each name of [`TRAPPED`] that appends
/// `real-<name>` to the stand-ins' log and fails; each row then writes its documents under `docs/`.
fn planted() -> Planted {
    let scratch = Scratch::new("entry");
    let root = scratch.0.join("tree");
    for (path, content) in object(tree().get("sources"), "the sources").iter() {
        written(&root, path, content);
    }
    tracked_tree::tracked_tree(&root);
    let Some(Value::Array(declared)) = tree().get("declared") else {
        panic!("the tree declares a list");
    };
    let declared: Vec<&str> = declared
        .iter()
        .map(|line| word(Some(line), "a declaration"))
        .collect();
    let tools = module_stand_ins(&scratch.0, &declared);
    let traps = scratch.0.join("traps");
    fs::create_dir(&traps).expect("the traps' directory is made");
    let log = tools.log.to_str().expect("a scratch path is UTF-8");
    for name in TRAPPED {
        script(
            &traps.join(name),
            &format!("#!/bin/sh\necho real-{name} >> '{log}'\nexit 1\n"),
        );
    }
    let refusing = scratch.0.join("refusing");
    fs::create_dir(&refusing).expect("the refusing lister's directory is made");
    let (cargo, lister) = (refusing.join("cargo"), refusing.join("lister"));
    let shown = lister.to_str().expect("a scratch path is UTF-8");
    script(
        &cargo,
        &format!(
            "#!/bin/sh\necho cargo >> '{log}'\necho '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"source-anchors\"}},\"executable\":\"{shown}\"}}'\n"
        ),
    );
    script(
        &lister,
        &format!("#!/bin/sh\necho refusing-lister >> '{log}'\nexit 1\n"),
    );
    Planted {
        scratch,
        root,
        tools,
        traps,
        refusing: cargo.into_os_string(),
    }
}

/// `laid` replaces the documents under `docs/` with the recorded ones and the row's overrides, a null
/// override removing a recorded document. `laid` panics on a `.rs` or `.py` document path, so the
/// tracked tree's source listing stays the one git made.
fn laid(root: &Path, row: &Row) {
    let mut documents: BTreeMap<Text, &Value> = object(tree().get("docs"), "the documents")
        .iter()
        .map(|(path, content)| (path.clone(), content))
        .collect();
    for (path, content) in row.files.into_iter().flat_map(Object::iter) {
        match content {
            Value::Null => documents.remove(path),
            content => documents.insert(path.clone(), content),
        };
    }
    match fs::remove_dir_all(root.join("docs")) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => panic!("{error}"),
        _ => {}
    }
    for (path, content) in documents {
        assert!(
            path.starts_with(&Text::from("docs/"))
                && !path.ends_with(&Text::from(".rs"))
                && !path.ends_with(&Text::from(".py")),
            "{}: the document {path:?}",
            row.name
        );
        written(root, &path, content);
    }
}

/// `trapped` removes `PYTHONEXECUTABLE` and `__PYVENV_LAUNCHER__` from the frame's test environment,
/// since either one stops the frame from starting Python, and puts the traps' directory first on
/// `PATH`.
fn trapped(planted: &Planted) -> Environ {
    let mut environ = tracked_tree::environ();
    for name in ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"] {
        remove(&mut environ, name);
    }
    let mut path = planted.traps.clone().into_os_string();
    if let Some(rest) = get(&environ, "PATH") {
        path.push(":");
        path.push(rest);
    }
    set(&mut environ, "PATH", path);
    environ
}

fn sourced(planted: &Planted, cargo: std::ffi::OsString, python: std::ffi::OsString) -> Sources {
    Sources::new(planted.root.clone(), planted.root.clone(), trapped(planted))
        .with_cargo(cargo)
        .with_python(python)
}

fn member<'a>(args: &'a Object, key: &str) -> &'a Value {
    args.get(key)
        .unwrap_or_else(|| panic!("the arguments hold {key}"))
}

fn linked_of(value: Option<&Value>) -> Option<BTreeMap<Text, Vec<Text>>> {
    match value {
        None | Some(Value::Null) => None,
        Some(Value::Object(linked)) => Some(
            linked
                .iter()
                .map(|(slug, ids)| {
                    let Value::Array(ids) = ids else {
                        panic!("the linked ids of {slug:?} are a list");
                    };
                    let ids = ids
                        .iter()
                        .map(|id| match id {
                            Value::String(id) => id.clone(),
                            other => panic!("an alarm id is a text, not {other:?}"),
                        })
                        .collect();
                    (slug.clone(), ids)
                })
                .collect(),
        ),
        Some(other) => panic!("the linked ids are an object, not {other:?}"),
    }
}

/// Each entry of a row runs through [`check_entry`] in turn with one [`Seen`] and one `Sources`, as
/// the runbook check reads an index, and `Ran` counts the README reads and sections checks the
/// entries ask for in all.
struct Ran {
    got: Result<Value, Refusal>,
    readme: usize,
    sections: usize,
}

fn entries_ran(row: &Row, root: &Path, sources: &mut Sources) -> Ran {
    let (readme_calls, sections_calls) = (Cell::new(0), Cell::new(0));
    let mode = |key: &str| text_of(row.args.get(key));
    let (readme_mode, sections_faults) = (mode("readme"), mode("sections_call") == Some("fault"));
    let listed = row
        .args
        .get("sections")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    let linked = linked_of(row.args.get("linked"));
    let Value::Array(entries) = member(row.args, "entries") else {
        panic!("{}: the entries are a list", row.name);
    };
    let mut seen = Seen::default();
    let mut whys = Vec::new();
    let mut got = Ok(());
    for entry in entries {
        let readme = || {
            readme_calls.set(readme_calls.get() + 1);
            if readme_mode == Some("fault")
                || readme_mode == Some("second") && readme_calls.get() == 2
            {
                return Err(Refusal::fault(Text::from("the README read faults")));
            }
            readme_text(root, INPUT_LIMIT)
        };
        let sections = |readme: Option<&str>, seen: &mut Seen, sources: &mut Sources| {
            sections_calls.set(sections_calls.get() + 1);
            if sections_faults {
                return Err(Refusal::fault(Text::from("the sections list faults")));
            }
            let held = readme_text(root, INPUT_LIMIT)?;
            assert_eq!(
                readme,
                held.as_deref(),
                "{}: the README handed in",
                row.name
            );
            check_sections(&listed, readme, seen, sources)
        };
        match check_entry(
            entry,
            linked.as_ref(),
            root,
            readme,
            sections,
            &mut seen,
            sources,
        ) {
            Ok((why, content)) => {
                let Some(Value::String(file)) = (match entry {
                    Value::Object(entry) => entry.get("file"),
                    _ => None,
                }) else {
                    panic!("{}: a checked entry names its file", row.name);
                };
                let at = root.join(file.to_os().expect("a file's path has an encoding"));
                let held = fs::read(&at).expect("the runbook is read");
                assert_eq!(content.as_bytes(), held, "{}: the returned text", row.name);
                whys.push(why.map_or(Value::Null, Value::String));
            }
            Err(refusal) => {
                got = Err(refusal);
                break;
            }
        }
    }
    Ran {
        got: got.map(|()| Value::Array(whys)),
        readme: readme_calls.get(),
        sections: sections_calls.get(),
    }
}

fn ran(row: &Row, planted: Option<&Planted>) -> Ran {
    let alone = |got| Ran {
        got,
        readme: 0,
        sections: 0,
    };
    match row.used {
        "read_index" => {
            let data = match row.args.get("data") {
                Some(Value::Null) => None,
                Some(Value::String(_)) => Some(latin(word(row.args.get("data"), row.name))),
                other => panic!("{}: the data is a text or null, not {other:?}", row.name),
            };
            alone(read_index(data.as_deref()).map(|(entries, sections)| {
                Value::Array(vec![Value::Array(entries), Value::Array(sections)])
            }))
        }
        "check_rehearsal" => {
            let Value::String(name) = member(row.args, "name") else {
                panic!("{}: the name is a text", row.name);
            };
            let Value::Array(defined) = member(row.args, "defined") else {
                panic!("{}: the anchors are a list", row.name);
            };
            let defined: BTreeSet<String> = defined
                .iter()
                .map(|anchor| word(Some(anchor), row.name).to_owned())
                .collect();
            let decoded;
            let entry = match row.args.get("entry_json") {
                Some(text) => {
                    decoded = crate::json::parse(word(Some(text), row.name))
                        .unwrap_or_else(|why| panic!("{}: {why:?}", row.name));
                    object(Some(&decoded), row.name)
                }
                None => object(Some(member(row.args, "entry")), row.name),
            };
            alone(check_rehearsal(name, entry, &defined).map(|()| Value::Null))
        }
        "check_entry" => {
            let planted = planted.expect("a row of check_entry runs over a tree");
            laid(&planted.root, row);
            let refusing = text_of(row.args.get("lister")) == Some("refusing");
            let cargo = if refusing {
                &planted.refusing
            } else {
                &planted.tools.cargo
            };
            let mut sources = sourced(planted, cargo.clone(), planted.tools.python.clone());
            assert_eq!(sources.python(), planted.tools.python.as_os_str());
            assert_eq!(sources.cargo(), cargo.as_os_str());
            let before = starts(&planted.tools.log).len();
            let got = entries_ran(row, &planted.root, &mut sources);
            let logged = starts(&planted.tools.log);
            assert_eq!(
                logged[before..]
                    .iter()
                    .any(|start| start == "refusing-lister"),
                refusing,
                "{}: {logged:?}",
                row.name
            );
            got
        }
        other => panic!("{}: the function {other}", row.name),
    }
}

/// `expected` uses `row.differs` when present, and the row's recorded `result` otherwise.
fn expected(row: &Row) -> (&'static str, &'static Value) {
    let outcome = object(Some(row.differs.unwrap_or(row.result)), row.name);
    let mut members = outcome.iter();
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

fn count(value: Option<&Value>) -> usize {
    match value {
        Some(Value::Integer(count)) => count.to_string().parse().expect("a count fits a usize"),
        other => panic!("a count is an integer, not {other:?}"),
    }
}

fn holds(row: &Row, got: &Ran) {
    let (key, value) = expected(row);
    match (key, &got.got) {
        ("value", Ok(got)) if row.used == "read_index" => {
            assert_eq!(got, value, "{}", row.name);
        }
        ("value", Ok(got)) => assert!(
            crate::python::equal(got, value),
            "{}: {got:?} against {value:?}",
            row.name
        ),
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
            let raised = word(Some(value), row.name);
            let named = raised
                .strip_prefix("KeyError ")
                .or_else(|| raised.strip_prefix("fault "));
            if let Some(words) = named {
                assert!(
                    refusal.sentence().contains(&Text::from(words)),
                    "{}: {refusal:?} holds {words}",
                    row.name
                );
            }
            for (key, injected) in [
                ("readme", "the README read faults"),
                ("sections_call", "the sections list faults"),
            ] {
                if row.args.get(key).is_some() {
                    assert_eq!(refusal.sentence(), &Text::from(injected), "{}", row.name);
                }
            }
        }
        (key, got) => panic!("{}: {got:?} where the outcome is {key} {value:?}", row.name),
    }
    if let Some(calls) = row.calls {
        let recorded = (count(calls.get("readme")), count(calls.get("sections")));
        assert_eq!(
            (got.readme, got.sections),
            recorded,
            "{}: the calls",
            row.name
        );
    }
}

fn checked(rows: &[&Row]) {
    let planted = rows
        .iter()
        .any(|row| row.used == "check_entry")
        .then(planted);
    for row in rows {
        holds(row, &ran(row, planted.as_ref()));
    }
    if let Some(planted) = planted {
        let logged = starts(&planted.tools.log);
        assert!(
            logged
                .iter()
                .all(|start| STAND_INS.contains(&start.as_str())),
            "{logged:?}"
        );
    }
}

fn named<'r>(rows: &'r [Row], name: &str) -> &'r Row {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("the values file holds the row {name}"))
}

fn case_rows(case: &str, count: usize) {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case == Some(case)).collect();
    assert_eq!(held.len(), count, "{case}");
    checked(&held);
}

/// The separate logs distinguish two executables that both record `python`.
#[test]
fn the_stand_ins_start_where_the_sources_name_the_commands() {
    let rows = rows();
    let row = named(&rows, "a DRAFT entry over its runbook reads no reason");
    let planted = planted();
    laid(&planted.root, row);
    let mut sources = sourced(
        &planted,
        planted.tools.cargo.clone(),
        planted.tools.python.clone(),
    );
    assert_eq!(sources.python(), planted.tools.python.as_os_str());
    assert_eq!(sources.cargo(), planted.tools.cargo.as_os_str());
    holds(row, &entries_ran(row, &planted.root, &mut sources));
    let logged = starts(&planted.tools.log);
    assert!(logged.iter().any(|start| start == "python"), "{logged:?}");
    assert!(
        logged
            .iter()
            .all(|start| STAND_INS.contains(&start.as_str())),
        "{logged:?}"
    );
    let other = planted.scratch.0.join("other");
    fs::create_dir(&other).expect("the other stand-in's directory is made");
    let other_log = other.join("starts.log");
    python(&other.join("python"), &other_log, &["def check"]);
    let mut elsewhere = sourced(
        &planted,
        planted.tools.cargo.clone(),
        other.join("python").into_os_string(),
    );
    holds(row, &entries_ran(row, &planted.root, &mut elsewhere));
    assert_eq!(starts(&other_log), ["python"]);
    assert_eq!(starts(&planted.tools.log), logged);
    let placed = named(&rows, "a tail two sources share is refused");
    laid(&planted.root, placed);
    holds(placed, &entries_ran(placed, &planted.root, &mut sources));
    let placing = starts(&planted.tools.log);
    for tool in ["cargo", "lister"] {
        assert!(placing.iter().any(|start| start == tool), "{placing:?}");
    }
    assert!(
        placing
            .iter()
            .all(|start| STAND_INS.contains(&start.as_str())),
        "{placing:?}"
    );
    laid(&planted.root, row);
    let mut named_alone = Sources::new(
        planted.root.clone(),
        planted.root.clone(),
        trapped(&planted),
    );
    entries_ran(row, &planted.root, &mut named_alone);
    let reached = starts(&planted.tools.log);
    assert_eq!(reached[..placing.len()], placing[..]);
    assert_eq!(reached[placing.len()..], ["real-python3"]);
}

#[test]
fn the_route_guide_pattern_matches_a_whole_guide_name() {
    for name in ["RB-route-device.md", "RB-route-a_b-c.md", "RB-route-0.md"] {
        assert!(GUIDE.is_match(name), "{name}");
    }
    for name in [
        "RB-route-device.md.bak",
        "xRB-route-device.md",
        "RB-route-.md",
        "RB-route-a b.md",
        "RB-route-device",
        "RB-route-\u{e9}.md",
    ] {
        assert!(!GUIDE.is_match(name), "{name}");
    }
}

#[test]
fn the_values_are_recorded_by_the_release_at_the_documents_commit() {
    let head = object(VALUES.get("recorded"), "the head");
    assert_eq!(text_of(head.get("python")), Some("3.9.25"));
    assert_eq!(
        text_of(head.get("commit")),
        Some(documents_support::head("commit"))
    );
    let rows = rows();
    assert_eq!(rows.len(), 709);
    assert_eq!(rows.iter().filter(|row| row.differs.is_some()).count(), 12);
}

#[test]
fn each_row_of_no_carried_case_gives_the_script_s_result_or_its_stated_difference() {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case.is_none()).collect();
    assert_eq!(held.len(), 167);
    checked(&held);
}

fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => crate::python::equal(left, right),
        (left, right) => left.is_none() && right.is_none(),
    }
}

fn wrapped(object: Option<&Object>) -> Option<Value> {
    object.map(|object| Value::Object(object.clone()))
}

/// `differing` counts the leaves in which `left` and `right` differ: the members of two objects by
/// key and the items of two lists of one length, a missing member counting as one leaf.
fn differing(left: Option<&Value>, right: Option<&Value>) -> usize {
    match (left, right) {
        (Some(Value::Object(left)), Some(Value::Object(right))) => {
            let keys: BTreeSet<&Text> = left
                .iter()
                .chain(right.iter())
                .map(|(key, _)| key)
                .collect();
            keys.into_iter()
                .map(|key| differing(left.get_text(key), right.get_text(key)))
                .sum()
        }
        (Some(Value::Array(left)), Some(Value::Array(right))) if left.len() == right.len() => left
            .iter()
            .zip(right)
            .map(|(left, right)| differing(Some(left), Some(right)))
            .sum(),
        (left, right) => usize::from(!same(left, right)),
    }
}

/// The outcome of a pair holds the calls of the README and of the sections list beside the result, so
/// a control that differs in its calls alone differs in its outcome.
#[test]
fn each_pair_differs_from_its_row_in_one_input_and_in_its_outcome() {
    let rows = rows();
    let mut paired = 0;
    for row in &rows {
        let Some(pair) = row.pair else { continue };
        let control = named(&rows, pair);
        assert_eq!(row.used, control.used, "{}", row.name);
        let arguments = differing(
            wrapped(Some(row.args)).as_ref(),
            wrapped(Some(control.args)).as_ref(),
        );
        let files = differing(
            wrapped(row.files)
                .as_ref()
                .or(Some(&Value::Object(Object::new()))),
            wrapped(control.files)
                .as_ref()
                .or(Some(&Value::Object(Object::new()))),
        );
        assert_eq!(arguments + files, 1, "{} against {pair}", row.name);
        let (key, value) = expected(row);
        let (other_key, other_value) = expected(control);
        let calls = !same(wrapped(row.calls).as_ref(), wrapped(control.calls).as_ref());
        assert!(
            key != other_key || !crate::python::equal(value, other_value) || calls,
            "{} gives the outcome of {pair}",
            row.name
        );
        paired += 1;
    }
    assert_eq!(paired, 102);
}

/// Each rule site's words, with the row that breaks that rule alone, in the order the checks run.
const SITES: [(&str, &str); 32] = [
    ("the index is not", "a version of 3 is refused"),
    (
        "an entry is not",
        "an entry with a key beyond the index's is refused",
    ),
    ("is no slug", "an id that is no slug is refused"),
    ("names no file", "an entry that names no file is refused"),
    (
        "kind is neither procedure nor investigation",
        "a kind of neither procedure nor investigation is refused",
    ),
    (
        "route guide: a file",
        "an investigation over a procedure's file is refused",
    ),
    ("status is none of", "a status outside the three is refused"),
    ("actions are no", "actions that are no list are refused"),
    (
        "cites a Rust source this check cannot place",
        "an unplaced Rust source is refused",
    ),
    (
        "which git does not track",
        "a link to a file git does not track is refused",
    ),
    (
        "on a line this check does not read in full",
        "a source named on a line read in part is refused",
    ),
    (
        "each of which names more than one production source",
        "a tail two sources share is refused",
    ),
    (
        "which no action of its entry anchors",
        "a cited source no action anchors is refused",
    ),
    (
        "alarms are no list of alarm ids",
        "alarms that are no list are refused",
    ),
    (
        "names unknown alarms",
        "an unknown alarm is refused beside the catalog",
    ),
    (
        "but the alarm catalog rows that link it are",
        "an entry naming another row's alarm is refused",
    ),
    (
        "verified_sha256 is neither null nor a SHA-256",
        "a verified digest of 63 digits is refused",
    ),
    (
        "verified_revision is neither null nor a commit",
        "a revision that is no commit is refused",
    ),
    (
        "rungs are no distinct list of",
        "a rung outside the three is refused",
    ),
    (
        "paths and limitations are no lists of text",
        "paths that are no list are refused",
    ),
    (
        "rehearsal is neither null nor",
        "a rehearsal that is no object is refused",
    ),
    (
        "rehearsal record_sha256 is no SHA-256",
        "a record digest of 63 digits is refused",
    ),
    (
        "rehearsal names no executor and author handle",
        "a blank executor is refused",
    ),
    (
        "rehearsal date is no YYYY-MM-DD calendar date",
        "a date of no calendar form is refused",
    ),
    (
        "rehearsal result is none of",
        "a result outside the four is refused",
    ),
    (
        "was rehearsed by its author",
        "a rehearsal its author executed is refused",
    ),
    (
        "are no anchors of",
        "a path that is no anchor of the file is refused",
    ),
    (
        "without a MET rehearsal",
        "a VERIFIED entry without a MET rehearsal is refused",
    ),
    (
        "reads VERIFIED with limitations",
        "a VERIFIED entry with limitations is refused",
    ),
    (
        "without the tabletop rung",
        "a VERIFIED entry without the tabletop rung is refused",
    ),
    (
        "but its rehearsal names no path of",
        "a VERIFIED entry that names no path is refused",
    ),
    (
        "without a verified digest and revision",
        "a VERIFIED entry without a revision is refused",
    ),
];

/// Each site's row is refused with that site's words and no other site's, and its control, which
/// differs from it in one input, is refused by no site.
#[test]
fn each_rule_fires_alone_in_a_row_beside_its_control() {
    let rows = rows();
    let sentence = |row: &Row| match expected(row) {
        ("refused", value) => Some(word(Some(value), row.name).to_owned()),
        _ => None,
    };
    let mut held = Vec::new();
    for (words, name) in SITES {
        let row = named(&rows, name);
        let refusal = sentence(row).unwrap_or_else(|| panic!("{name} is refused"));
        for (other, _) in SITES {
            assert_eq!(refusal.contains(other), other == words, "{name}: {other}");
        }
        let control = named(&rows, row.pair.expect("a site's row names its control"));
        assert_eq!(sentence(control), None, "{name}: {}", control.name);
        held.extend([row, control]);
    }
    checked(&held);
}

/// Each tuple gives the earlier and later rules' refusal fragments, in that order, and the suffix of
/// the row that breaks both.
const ORDER: [(&str, &str, &str); 33] = [
    (
        "an entry is not",
        "is no slug",
        "an extra key ahead of an id that is no slug",
    ),
    (
        "is no slug",
        "names no file",
        "an id that is no slug ahead of no file",
    ),
    (
        "which is no file under",
        "kind is neither procedure nor investigation",
        "a file outside the runbooks ahead of a kind of neither",
    ),
    (
        "kind is neither procedure nor investigation",
        "route guide: a file",
        "a kind of neither ahead of a kind against a guide's name",
    ),
    (
        "route guide: a file",
        "status is none of",
        "a kind against the file's name ahead of a status outside the three",
    ),
    (
        "status is none of",
        "actions are no",
        "a status outside the three ahead of actions that are no list",
    ),
    (
        "actions are no",
        "cites a Rust source this check cannot place",
        "actions that are no list ahead of an unplaced source",
    ),
    (
        "actions are no",
        "is DRAFT with the sha256",
        "the actions' shape ahead of an earlier action's refusal",
    ),
    (
        "is DRAFT with the sha256",
        "cites a Rust source this check cannot place",
        "an action's refusal ahead of an unplaced source",
    ),
    (
        "cites a Rust source this check cannot place",
        "which git does not track",
        "an unplaced source ahead of an untracked link",
    ),
    (
        "which git does not track",
        "on a line this check does not read in full",
        "an untracked link ahead of a line read in part",
    ),
    (
        "on a line this check does not read in full",
        "each of which names more than one production source",
        "a line read in part ahead of a shared tail",
    ),
    (
        "each of which names more than one production source",
        "which no action of its entry anchors",
        "a shared tail ahead of a loose citation",
    ),
    (
        "which no action of its entry anchors",
        "alarms are no list of alarm ids",
        "a loose citation ahead of alarms that are no list",
    ),
    (
        "alarms are no list of alarm ids",
        "names unknown alarms",
        "alarms that are no list ahead of an unknown alarm",
    ),
    (
        "names unknown alarms",
        "but the alarm catalog rows that link it are",
        "an unknown alarm ahead of alarms the rows differ from",
    ),
    (
        "but the alarm catalog rows that link it are",
        "verified_sha256 is neither null nor a SHA-256",
        "alarms the rows differ from ahead of a verified digest of 63 digits",
    ),
    (
        "verified_sha256 is neither null nor a SHA-256",
        "verified_revision is neither null nor a commit",
        "a verified digest of 63 digits ahead of a revision that is no commit",
    ),
    (
        "verified_revision is neither null nor a commit",
        "rungs are no distinct list of",
        "a revision that is no commit ahead of a rung outside the three",
    ),
    (
        "rungs are no distinct list of",
        "paths and limitations are no lists of text",
        "a rung outside the three ahead of paths that are no list",
    ),
    (
        "paths and limitations are no lists of text",
        "rehearsal is neither null nor",
        "paths that are no list ahead of a rehearsal that is no object",
    ),
    (
        "rehearsal is neither null nor",
        "rehearsal record_sha256 is no SHA-256",
        "a rehearsal of another shape ahead of a record digest of 63 digits",
    ),
    (
        "rehearsal record_sha256 is no SHA-256",
        "rehearsal names no executor and author handle",
        "a record digest of 63 digits ahead of a blank executor",
    ),
    (
        "rehearsal names no executor and author handle",
        "rehearsal date is no YYYY-MM-DD calendar date",
        "a blank executor ahead of a date of no calendar form",
    ),
    (
        "rehearsal date is no YYYY-MM-DD calendar date",
        "rehearsal result is none of",
        "a date of no calendar form ahead of a result outside the four",
    ),
    (
        "rehearsal result is none of",
        "was rehearsed by its author",
        "a result outside the four ahead of a rehearsal its author executed",
    ),
    (
        "was rehearsed by its author",
        "are no anchors of",
        "a rehearsal its author executed ahead of a path that is no anchor",
    ),
    (
        "are no anchors of",
        "without a MET rehearsal",
        "a path that is no anchor ahead of no MET rehearsal",
    ),
    (
        "without a MET rehearsal",
        "reads VERIFIED with limitations",
        "no MET rehearsal ahead of limitations",
    ),
    (
        "reads VERIFIED with limitations",
        "without the tabletop rung",
        "limitations ahead of no tabletop rung",
    ),
    (
        "without the tabletop rung",
        "but its rehearsal names no path of",
        "no tabletop rung ahead of no path",
    ),
    (
        "but its rehearsal names no path of",
        "without a verified digest and revision",
        "no path ahead of no revision",
    ),
    (
        "without a verified digest and revision",
        "is no file in its own spelling",
        "no revision ahead of a README that is a directory",
    ),
];

#[test]
fn of_two_broken_rules_the_one_the_script_runs_first_refuses() {
    let rows = rows();
    let mut held = Vec::new();
    for (ahead, behind, suffix) in ORDER {
        let row = named(&rows, &format!("the rule ahead fires first: {suffix}"));
        let ("refused", value) = expected(row) else {
            panic!("{} is refused", row.name);
        };
        let refusal = word(Some(value), row.name);
        assert!(refusal.contains(ahead), "{}: {ahead}", row.name);
        assert!(!refusal.contains(behind), "{}: {behind}", row.name);
        held.push(row);
    }
    checked(&held);
}

#[test]
fn an_entry_that_cites_no_anchor_reads_neither_the_readme_nor_the_sections_list() {
    let rows = rows();
    let row = named(
        &rows,
        "an entry that cites no anchor reads neither the README nor the sections list",
    );
    let control = named(&rows, row.pair.expect("the row names its control"));
    let planted = planted();
    let calls = |row: &Row| {
        let got = ran(row, Some(&planted));
        holds(row, &got);
        (got.readme, got.sections)
    };
    assert_eq!(calls(row), (0, 0));
    assert_eq!(calls(control), (2, 1));
}

#[test]
fn the_index_is_judged_from_the_bytes_its_pin_covers() {
    case_rows("the_index_is_judged_from_the_bytes_its_pin_covers", 6);
}

#[test]
fn an_entry_naming_an_unknown_alarm_is_refused() {
    case_rows("an_entry_naming_an_unknown_alarm_is_refused", 1);
}

#[test]
fn an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale() {
    case_rows(
        "an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale",
        3,
    );
}

#[test]
fn a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form() {
    case_rows(
        "a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form",
        128,
    );
}

#[test]
fn bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale() {
    case_rows(
        "bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale",
        1,
    );
}

#[test]
fn a_readme_link_in_any_spelling_cites_what_its_destination_names() {
    case_rows(
        "a_readme_link_in_any_spelling_cites_what_its_destination_names",
        33,
    );
}

#[test]
fn an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading() {
    case_rows(
        "an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading",
        6,
    );
}

#[test]
fn a_draft_entry_holds_no_action_digest() {
    case_rows("a_draft_entry_holds_no_action_digest", 3);
}

#[test]
fn a_rehearsal_names_its_executor_and_author() {
    case_rows("a_rehearsal_names_its_executor_and_author", 2);
}

#[test]
fn a_rehearsal_executed_by_its_author_is_refused() {
    case_rows("a_rehearsal_executed_by_its_author_is_refused", 2);
}

#[test]
fn an_entry_takes_each_kind_rung_and_rehearsal_result_the_index_names() {
    case_rows(
        "an_entry_takes_each_kind_rung_and_rehearsal_result_the_index_names",
        14,
    );
}

#[test]
fn a_verified_entry_names_a_rehearsed_path_and_each_path_is_an_anchor_of_its_file() {
    case_rows(
        "a_verified_entry_names_a_rehearsed_path_and_each_path_is_an_anchor_of_its_file",
        3,
    );
}

#[test]
fn an_entry_shape_outside_the_index_contract_is_refused() {
    case_rows("an_entry_shape_outside_the_index_contract_is_refused", 44);
}

#[test]
fn an_entry_and_the_catalog_rows_that_link_it_name_each_other() {
    case_rows(
        "an_entry_and_the_catalog_rows_that_link_it_name_each_other",
        4,
    );
}

#[test]
fn a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths() {
    case_rows(
        "a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths",
        19,
    );
}

#[test]
fn a_rehearsal_path_names_an_anchor_the_index_sees_rendered() {
    case_rows(
        "a_rehearsal_path_names_an_anchor_the_index_sees_rendered",
        6,
    );
}

#[test]
fn a_rehearsal_path_the_file_lacks_is_refused() {
    case_rows("a_rehearsal_path_the_file_lacks_is_refused", 3);
}

#[test]
fn a_production_source_a_runbook_cites_by_path_is_anchored_by_its_entry() {
    case_rows(
        "a_production_source_a_runbook_cites_by_path_is_anchored_by_its_entry",
        263,
    );
}

#[test]
fn a_runbook_item_of_another_kind_and_a_junk_entry_are_refused() {
    case_rows(
        "a_runbook_item_of_another_kind_and_a_junk_entry_are_refused",
        1,
    );
}
