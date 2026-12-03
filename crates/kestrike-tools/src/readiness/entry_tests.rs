//! The cases hold [`read_index`], [`check_rehearsal`] and [`check_entry`] to the results that
//! `entry_recorded.json` records for each arrangement. A row of [`check_entry`] runs over a scratch
//! tree of the recorded sources, tracked with git, with the row's runbooks and README written beside
//! them, and builds its `Sources` with stand-ins for Cargo, the lister and the Python command.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::{GUIDE, check_entry, check_rehearsal, read_index};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::paths::tests::Scratch;
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::sources::tests::{ModuleStandIns, built, module_stand_ins, python, stand_in};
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
    read(&VALUES)
}

/// `read` panics on a row with a key outside [`KEYS`], on a `result` or a `differs` that
/// [`outcome`] refuses, and on two rows of one name.
fn read(values: &'static Object) -> Vec<Row> {
    let Some(Value::Array(rows)) = values.get("rows") else {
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
            let result = row
                .get("result")
                .unwrap_or_else(|| panic!("{name} holds a result"));
            for held in [Some(result), row.get("differs")].into_iter().flatten() {
                outcome(held).unwrap_or_else(|why| panic!("{name}: {why}"));
            }
            Row {
                name,
                used: word(row.get("use"), name),
                case: row.get("case").map(|case| word(Some(case), name)),
                files: row.get("files").map(|files| object(Some(files), name)),
                args: object(row.get("args"), name),
                pair: row.get("pair").map(|pair| word(Some(pair), name)),
                result,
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
    refusing: std::ffi::OsString,
}

/// The stand-ins write these names to the start log.
const STAND_INS: [&str; 4] = ["python", "cargo", "lister", "refusing-lister"];

/// `planted` writes the recorded sources under a fresh scratch directory, tracks them with git and
/// writes two sets of stand-ins beside the tree. The second set's lister writes `the lister did not
/// run` to standard error and exits with status 1. Each row then writes its documents under `docs/`.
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
    let refusing = scratch.0.join("refusing");
    fs::create_dir(&refusing).expect("the refusing lister's directory is made");
    let failing = module_stand_ins(&refusing, &declared);
    stand_in(
        &refusing.join("lister"),
        "refusing-lister",
        &tools.log,
        "echo 'the lister did not run' >&2\nexit 1\n",
    );
    Planted {
        scratch,
        root,
        tools,
        refusing: failing.cargo,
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

/// `appended` returns the lines of `log` from byte offset `from`.
fn appended(log: &Path, from: u64) -> Vec<String> {
    let mut text = String::new();
    match fs::File::open(log) {
        Ok(mut file) => {
            file.seek(SeekFrom::Start(from))
                .and_then(|_| file.read_to_string(&mut text))
                .unwrap_or_else(|error| panic!("{}: {error}", log.display()));
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", log.display()),
    }
    text.lines().map(str::to_owned).collect()
}

fn length(log: &Path) -> u64 {
    match fs::metadata(log) {
        Ok(metadata) => metadata.len(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
        Err(error) => panic!("{}: {error}", log.display()),
    }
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
/// entries ask for in all. A row whose `readme` is a list of texts gives the README's reader one
/// reply for each read in turn, and its sections check takes the reply of the latest read.
struct Ran {
    got: Result<Value, Refusal>,
    readme: usize,
    sections: usize,
}

fn entries_ran(row: &Row, root: &Path, sources: &mut Sources) -> Ran {
    let (readme_calls, sections_calls) = (Cell::new(0_usize), Cell::new(0_usize));
    let (readme_mode, replies) = match row.args.get("readme") {
        None => (None, None),
        Some(Value::Array(replies)) => {
            let replies: Vec<&str> = replies
                .iter()
                .map(|reply| word(Some(reply), row.name))
                .collect();
            (None, Some(replies))
        }
        Some(mode) => match text_of(Some(mode)) {
            Some(mode @ ("fault" | "second")) => (Some(mode), None),
            _ => panic!("{}: the README's reader {mode:?}", row.name),
        },
    };
    let reply = || {
        let replies = replies.as_ref()?;
        let read = readme_calls.get();
        let reply = read.checked_sub(1).and_then(|at| replies.get(at));
        Some(*reply.unwrap_or_else(|| panic!("{}: read {read} has no reply", row.name)))
    };
    let sections_faults = match row.args.get("sections_call") {
        None => false,
        Some(mode) if text_of(Some(mode)) == Some("fault") => true,
        Some(mode) => panic!("{}: the sections check {mode:?}", row.name),
    };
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
            if let Some(reply) = reply() {
                return Ok(Some(reply.to_owned()));
            }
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
            let held = match reply() {
                Some(reply) => Some(reply.to_owned()),
                None => readme_text(root, INPUT_LIMIT)?,
            };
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
            let entry = object(Some(member(row.args, "entry")), row.name);
            let entry = match row.args.get("nested") {
                None => entry.clone(),
                Some(levels) => deepened(entry, object(Some(levels), row.name), row.name),
            };
            alone(check_rehearsal(name, &entry, &defined).map(|()| Value::Null))
        }
        "check_entry" => {
            let planted = planted.expect("a row of check_entry runs over a tree");
            laid(&planted.root, row);
            let refusing = text_of(row.args.get("lister")) == Some("refusing");
            let mut sources = built(&planted.root, &planted.tools);
            let cargo = if refusing {
                sources = sources.with_cargo(planted.refusing.clone());
                &planted.refusing
            } else {
                &planted.tools.cargo
            };
            assert_eq!(sources.python(), planted.tools.python.as_os_str());
            assert_eq!(sources.cargo(), cargo.as_os_str());
            let before = length(&planted.tools.log);
            let got = entries_ran(row, &planted.root, &mut sources);
            let logged = appended(&planted.tools.log, before);
            assert_eq!(
                logged.iter().any(|start| start == "refusing-lister"),
                refusing,
                "{}: {logged:?}",
                row.name
            );
            assert!(
                logged
                    .iter()
                    .all(|start| STAND_INS.contains(&start.as_str())),
                "{}: {logged:?}",
                row.name
            );
            got
        }
        other => panic!("{}: the function {other}", row.name),
    }
}

/// `outcome` returns the kind and the payload of `outcome`, an object of one member whose key is
/// `value`, `refused` or `raised`, and an error for every other value.
fn outcome(outcome: &Value) -> Result<(&'static str, &Value), String> {
    let Value::Object(members) = outcome else {
        return Err(format!("an outcome is an object, not {outcome:?}"));
    };
    let mut members = members.iter();
    let (Some((key, value)), None) = (members.next(), members.next()) else {
        return Err(format!("an outcome holds one member, not {outcome:?}"));
    };
    let key = match key.to_str() {
        Some("value") => "value",
        Some("refused") => "refused",
        Some("raised") => "raised",
        other => {
            return Err(format!(
                "an outcome's kind is value, refused or raised, not {other:?}"
            ));
        }
    };
    Ok((key, value))
}

/// `deepened` returns `entry` with each member that `levels` names set to a list nested as many
/// levels as `levels` specifies, with an empty innermost list. The JSON reader parses each
/// replacement in a single-member object, so each returned replacement fits the reader's nesting
/// limit.
fn deepened(entry: &Object, levels: &Object, name: &str) -> Object {
    let mut entry = entry.clone();
    for (key, levels) in levels.iter() {
        let key = key.to_str().expect("a nested member's key is a text");
        let levels = count(Some(levels));
        let nested = format!("{{{key:?}: {}{}}}", "[".repeat(levels), "]".repeat(levels));
        let Ok(Value::Object(mut read)) = crate::json::parse(&nested) else {
            panic!("{name}: the reader takes {key} nested {levels} levels");
        };
        entry.insert(key, read.remove(key).expect("the member read"));
    }
    entry
}

/// `expected` uses `row.differs` when present, and the row's recorded `result` otherwise.
fn expected(row: &Row) -> (&'static str, &'static Value) {
    outcome(row.differs.unwrap_or(row.result)).unwrap_or_else(|why| panic!("{}: {why}", row.name))
}

fn count(value: Option<&Value>) -> usize {
    match value {
        Some(Value::Integer(count)) => count.to_string().parse().expect("a count fits a usize"),
        other => panic!("a count is an integer, not {other:?}"),
    }
}

/// `identical` compares two values in order and by variant, and two floats by their bits, any two
/// `NaN` being equal.
fn identical(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Float(left), Value::Float(right)) => {
            left.to_bits() == right.to_bits() || left.is_nan() && right.is_nan()
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| identical(l, r))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|((lk, lv), (rk, rv))| lk == rk && identical(lv, rv))
        }
        (left, right) => left == right,
    }
}

fn holds(row: &Row, got: &Ran) {
    let (key, value) = expected(row);
    match (key, &got.got) {
        ("value", Ok(got)) if row.used == "read_index" => {
            assert!(
                identical(got, value),
                "{}: {got:?} against {value:?}",
                row.name
            );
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
            let sentence = raised.strip_prefix("fault ").unwrap_or_else(|| {
                panic!("{}: {raised} names no fault's whole sentence", row.name)
            });
            assert_eq!(refusal.sentence(), &Text::from(sentence), "{}", row.name);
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
    let mut sources = built(&planted.root, &planted.tools);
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
    let mut elsewhere =
        built(&planted.root, &planted.tools).with_python(other.join("python").into_os_string());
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
    assert_eq!(rows.len(), 756);
    guarded(&overrides(&rows)).unwrap_or_else(|why| panic!("{why}"));
}

/// A row that holds a `differs`: its name, the outcome kind of its recorded result, the outcome kind
/// of its `differs`, and the text of its `differs`, or `None` where that is the value null.
type Stated = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

/// Each row that holds a `differs`, with the library's whole outcome; an override that is missing
/// here, or that differs here in its name, in either kind or in its text, fails [`guarded`].
const STATED: [Stated; 39] = [
    (
        "bytes that are no JSON are refused",
        "refused",
        "refused",
        Some("runbook index is not JSON: expected a value at byte 10"),
    ),
    (
        "zero bytes are refused as no JSON",
        "refused",
        "refused",
        Some("runbook index is not JSON: expected a value at byte 0"),
    ),
    (
        "an index whose entry holds the UTF-8 bytes of a lone surrogate",
        "value",
        "refused",
        Some("runbook index is not JSON: the bytes are not UTF-8 from byte 74"),
    ),
    (
        "an unknown alarm that holds an unassigned code point is refused with it",
        "refused",
        "refused",
        Some("malformed runbook index: runbook RB-hold-device names unknown alarms ['a\u{378}']"),
    ),
    (
        "a fault of the README read passes on",
        "raised",
        "raised",
        Some("fault the README read faults"),
    ),
    (
        "a fault of the second README read passes on where every anchor resolves",
        "raised",
        "raised",
        Some("fault the README read faults"),
    ),
    (
        "a fault of the second README read passes on where an anchor is missing",
        "raised",
        "raised",
        Some("fault the README read faults"),
    ),
    (
        "a fault of the sections list passes on",
        "raised",
        "raised",
        Some("fault the sections list faults"),
    ),
    (
        "a decimal reference of 4,301 digits is a fault of the decoding",
        "raised",
        "raised",
        Some(
            "fault a decimal character reference of 4301 digits passes the 4300 digits that an integer's text holds",
        ),
    ),
    (
        "a runbook in a folder whose name holds an escaped byte",
        "value",
        "raised",
        Some(
            "fault the directory of runbook RB-hold-device's file 'docs/runbooks/failover/\\udcff/hold.md' holds a lone surrogate",
        ),
    ),
    (
        "an entry without a status is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no status"),
    ),
    (
        "an entry without a file is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no file"),
    ),
    (
        "a status outside the three is a fault behind the paths",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device status 'DONE' is no verified status"),
    ),
    (
        "paths of a number are a fault",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths are no iterable"),
    ),
    (
        "paths of a number and a text are a fault as they sort",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold members that Python cannot order"),
    ),
    (
        "a path that is a list is a fault",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold a member that has no hash"),
    ),
    (
        "rungs of a number are a fault",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device rungs are no container"),
    ),
    (
        "an entry without rehearsal is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no rehearsal"),
    ),
    (
        "an entry without paths is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no paths"),
    ),
    (
        "an entry without limitations is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no limitations"),
    ),
    (
        "an entry without rungs is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no rungs"),
    ),
    (
        "an entry without verified_sha256 is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no verified_sha256"),
    ),
    (
        "an entry without verified_revision is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no verified_revision"),
    ),
    (
        "more than twenty unknown texts and numbers are a fault as they sort",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold members that Python cannot order"),
    ),
    (
        "a NaN beside other unknown numbers is refused with their list",
        "refused",
        "raised",
        Some("fault runbook RB-hold-device paths hold a NaN beside another number"),
    ),
    (
        "more than twenty unknown texts and numbers mixed in each half are a fault",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold members that Python cannot order"),
    ),
    (
        "a null path beside an unknown number is a fault",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold members that Python cannot order"),
    ),
    (
        "a null path beside an unknown text is a fault",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold members that Python cannot order"),
    ),
    (
        "a NaN path beside one unknown number is a fault",
        "refused",
        "raised",
        Some("fault runbook RB-hold-device paths hold a NaN beside another number"),
    ),
    (
        "a DRAFT entry without a file is a fault",
        "raised",
        "raised",
        Some("fault the runbook index entry holds no file"),
    ),
    (
        "paths of a number ahead of no file are a fault of the paths",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths are no iterable"),
    ),
    (
        "a percent-escaped decimal reference of 4,301 digits in a README fragment is a fault of the anchors",
        "raised",
        "raised",
        Some(
            "fault a decimal character reference of 4301 digits passes the 4300 digits that an integer's text holds",
        ),
    ),
    (
        "a section label that holds a lone surrogate is a fault of the digest",
        "raised",
        "raised",
        Some("fault the source part '\\udcff' holds a lone surrogate"),
    ),
    (
        "an untracked link whose destination escapes an unassigned code point is refused with it",
        "refused",
        "refused",
        Some(
            "malformed runbook index: runbook RB-hold-device links the source files ['scripts/hit\u{378}.py'], which git does not track: a local link to a `.rs` or `.py` file names a file of the revision by its path from the runbook's directory",
        ),
    ),
    (
        "a runbook that is no UTF-8 is refused by its read",
        "refused",
        "refused",
        Some(
            "malformed runbook index: runbook RB-hold-device names docs/runbooks/failover/hold-device.md, which is no UTF-8 text: the bytes are not UTF-8 from byte 450",
        ),
    ),
    (
        "a DRAFT entry with no path whose file is a list nested 999 levels",
        "raised",
        "value",
        None,
    ),
    (
        "a NaN beside an unknown number and an unknown text is a fault as they sort",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold members that Python cannot order"),
    ),
    (
        "a NaN beside null is a fault as they sort",
        "raised",
        "raised",
        Some("fault runbook RB-hold-device paths hold members that Python cannot order"),
    ),
    (
        "a file that is a list of an unassigned code point is written with it beside an unknown path",
        "refused",
        "refused",
        Some(
            "malformed runbook index: runbook RB-hold-device paths ['x'] are no anchors of ['\u{378}']",
        ),
    ),
];

fn overrides(rows: &[Row]) -> Vec<Stated> {
    rows.iter()
        .filter_map(|row| {
            let kinds = |held| outcome(held).unwrap_or_else(|why| panic!("{}: {why}", row.name));
            let ((script, _), (library, given)) = (kinds(row.result), kinds(row.differs?));
            let given = match given {
                Value::Null => None,
                given => Some(word(Some(given), row.name)),
            };
            Some((row.name, script, library, given))
        })
        .collect()
}

/// `guarded` returns an error naming the first override that [`STATED`] lacks, or the first entry of
/// [`STATED`] that no override matches.
fn guarded(overrides: &[Stated]) -> Result<(), String> {
    if let Some(outside) = overrides.iter().find(|held| !STATED.contains(held)) {
        return Err(format!("{outside:?} is no stated difference"));
    }
    if let Some(missing) = STATED.iter().find(|stated| !overrides.contains(stated)) {
        return Err(format!("{missing:?} stands in no row"));
    }
    Ok(())
}

#[test]
fn a_difference_outside_the_stated_ones_fails_the_guard() {
    let rows = rows();
    let held = overrides(&rows);
    assert_eq!(held.len(), STATED.len());
    assert_eq!(guarded(&held), Ok(()));
    let unstated = "a DRAFT entry over its runbook reads no reason";
    assert!(named(&rows, unstated).differs.is_none());
    let outside = |changed: &[Stated], at: usize| {
        let named = format!("{:?} is no stated difference", changed[at]);
        assert_eq!(guarded(changed), Err(named));
    };
    let other = |kind: &str| {
        if kind == "raised" {
            "refused"
        } else {
            "raised"
        }
    };
    let mut texts = 0;
    for at in 0..held.len() {
        let (name, script, library, given) = held[at];
        let mut changes = vec![
            (unstated, script, library, given),
            (name, other(script), library, given),
            (name, script, other(library), given),
            (
                name,
                script,
                library,
                given.map_or(Some("a text"), |_| None),
            ),
        ];
        if let Some(given) = given {
            changes.push((name, script, library, Some(&given[1..])));
            texts += 1;
        }
        for changed in changes {
            assert_ne!(changed, held[at], "{name}");
            let mut one = held.clone();
            one[at] = changed;
            outside(&one, at);
        }
        let mut dropped = held.clone();
        dropped.remove(at);
        let missing = format!("{:?} stands in no row", held[at]);
        assert_eq!(guarded(&dropped), Err(missing));
    }
    assert_eq!(texts, held.len() - 1);
    let mut added = held.clone();
    added.push((unstated, "value", "refused", Some("a refusal")));
    outside(&added, held.len());
}

fn panicked(payload: Box<dyn std::any::Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => (*payload
            .downcast::<&str>()
            .expect("a panic's message is a text"))
        .to_owned(),
    }
}

#[test]
fn an_outcome_that_holds_no_one_member_of_a_known_kind_is_refused_by_the_reader() {
    static FILES: std::sync::LazyLock<Vec<Object>> = std::sync::LazyLock::new(|| {
        [
            r#""result": {"raised": "OSError"}, "differs": {"raised": "fault x"}"#,
            r#""result": {"raised": "OSError", "value": null}, "differs": {"raised": "fault x"}"#,
            r#""result": {"raised": "OSError"}, "differs": {"raised": "fault x", "value": null}"#,
            r#""result": {}, "differs": {"raised": "fault x"}"#,
            r#""result": {"raised": "OSError"}, "differs": {"given": "fault x"}"#,
            r#""result": {"raised": "OSError"}, "differs": ["raised", "fault x"]"#,
        ]
        .iter()
        .map(|outcomes| {
            let row =
                format!(r#"{{"name": "a row", "use": "read_index", "args": {{}}, {outcomes}}}"#);
            documents_support::object(&format!(r#"{{"rows": [{row}]}}"#))
                .unwrap_or_else(|why| panic!("{why}"))
        })
        .collect()
    });
    let read_at =
        |at: usize| std::panic::catch_unwind(|| overrides(&read(&FILES[at]))).map_err(panicked);
    assert_eq!(
        read_at(0),
        Ok(vec![("a row", "raised", "raised", Some("fault x"))])
    );
    for (at, words) in [
        (1, "a row: an outcome holds one member, not "),
        (2, "a row: an outcome holds one member, not "),
        (3, "a row: an outcome holds one member, not "),
        (
            4,
            "a row: an outcome's kind is value, refused or raised, not ",
        ),
        (5, "a row: an outcome is an object, not "),
    ] {
        let refusal = read_at(at).expect_err("the file is refused");
        assert!(refusal.starts_with(words), "{at}: {refusal}");
    }
}

const SECOND: [&str; 5] = [
    "the bound sources are those of the second README read",
    "a stale entry names the bound sources of the second README read",
    "a missing anchor's reason names the form where the second README read is out of its form",
    "a missing anchor's reason names the README where the second README read keeps its form",
    "the sections list is checked over the second README read, which cites no source",
];

/// `replied` runs [`check_entry`] over the one entry of `row` with a README reader that returns
/// `replies` in turn and a sections check over the row's sections list. It panics unless the
/// sections check runs once, behind the second read, with the second reply.
fn replied(row: &Row, planted: &Planted, replies: [&str; 2]) -> Result<Option<Text>, Refusal> {
    laid(&planted.root, row);
    let Value::Array(entries) = member(row.args, "entries") else {
        panic!("{}: the entries are a list", row.name);
    };
    let [entry] = entries.as_slice() else {
        panic!("{}: the row holds one entry", row.name);
    };
    let listed = member(row.args, "sections");
    let (reads, checks) = (Cell::new(0), Cell::new(0));
    let mut sources = built(&planted.root, &planted.tools);
    let mut seen = Seen::default();
    let got = check_entry(
        entry,
        None,
        &planted.root,
        || {
            let at = reads.get();
            reads.set(at + 1);
            Ok(Some(replies[at].to_owned()))
        },
        |readme, seen, sources| {
            checks.set(checks.get() + 1);
            assert_eq!(reads.get(), 2, "{}", row.name);
            assert_eq!(readme, Some(replies[1]), "{}", row.name);
            check_sections(listed, readme, seen, sources)
        },
        &mut seen,
        &mut sources,
    );
    assert_eq!((reads.get(), checks.get()), (2, 1), "{}", row.name);
    got.map(|(why, _)| why)
}

/// The first reply cites no source in the linked section and the second cites one. The digest of
/// the first row covers the section's bytes in the first reply and the source the second reply
/// binds, so the entry reads no reason only where the section's bytes come from the first read and
/// the sections check and the bound sources from the second. With the replies in the other order
/// the sections check refuses the list.
#[test]
fn the_sections_list_takes_the_text_of_the_second_readme_read() {
    let rows = rows();
    let held = SECOND.map(|name| named(&rows, name));
    let [bound, stale, formless, lacking, uncited] = held;
    let replies = |row: &Row| {
        let Some(Value::Array(replies)) = row.args.get("readme") else {
            panic!("{}: the README's replies are a list", row.name);
        };
        let [first, second] = replies.as_slice() else {
            panic!("{}: the README's reader gives two replies", row.name);
        };
        let replies = [first, second].map(|reply| word(Some(reply), row.name));
        assert_ne!(replies[0], replies[1], "{}", row.name);
        replies
    };
    let planted = planted();
    let [first, second] = replies(bound);
    assert_eq!(replies(stale), [first, second]);
    assert_eq!(replies(uncited), [second, first]);
    assert_eq!(replied(bound, &planted, [first, second]), Ok(None));
    let reason = replied(stale, &planted, [first, second])
        .expect("the entry is checked")
        .expect("the entry reads stale");
    let cited = " or a source those sections cite ['scripts/hit-gate.py'] changed after";
    assert!(reason.contains(&Text::from(cited)), "{reason:?}");
    let refusal = replied(bound, &planted, [second, first]).expect_err("the list is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert!(
        refusal
            .sentence()
            .ends_with(&Text::from(", which cites no such source")),
        "{refusal:?}"
    );
    let sentence = |row: &Row| match expected(row) {
        ("value", Value::Array(whys)) => match whys.as_slice() {
            [why] => word(Some(why), row.name),
            _ => panic!("{}: the row holds one reason", row.name),
        },
        other => panic!("{}: {other:?}", row.name),
    };
    let [out_of_form, absent] = [
        "which resolve only while the README keeps the form",
        "which the README no longer holds",
    ];
    let [in_form, formed_out] = replies(formless);
    assert_eq!(replies(lacking), [formed_out, in_form]);
    assert!(sentence(formless).contains(out_of_form) && !sentence(formless).contains(absent));
    assert!(sentence(lacking).contains(absent) && !sentence(lacking).contains(out_of_form));
    checked(&held);
}

/// One parser reads both the row and its expectation, so the case asserts the signs directly as well.
#[test]
fn an_index_keeps_a_zero_s_sign_and_a_nan_in_its_lists() {
    let rows = rows();
    let row = named(&rows, "an index keeps a zero's sign and a NaN in its lists");
    let got = ran(row, None);
    let Ok(Value::Array(lists)) = &got.got else {
        panic!("{:?}", got.got);
    };
    let [Value::Array(entries), Value::Array(sections)] = lists.as_slice() else {
        panic!("{lists:?}");
    };
    assert!(
        matches!(entries.as_slice(), [Value::Float(zero), Value::Float(nan)]
            if zero.is_sign_negative() && *zero == 0.0 && nan.is_nan()),
        "{entries:?}"
    );
    assert!(
        matches!(sections.as_slice(), [Value::Float(zero)] if zero.is_sign_positive() && *zero == 0.0),
        "{sections:?}"
    );
    assert!(!identical(&Value::Float(-0.0), &Value::Float(0.0)));
    assert!(identical(&Value::Float(f64::NAN), &Value::Float(-f64::NAN)));
    assert!(!identical(
        &Value::Float(1.0),
        &Value::Integer(1_u64.into())
    ));
    holds(row, &got);
}

#[test]
fn each_row_of_no_carried_case_gives_the_script_s_result_or_its_stated_difference() {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case.is_none()).collect();
    assert_eq!(held.len(), 214);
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
    assert_eq!(paired, 135);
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
