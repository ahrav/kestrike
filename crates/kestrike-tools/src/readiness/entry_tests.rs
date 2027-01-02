//! The cases hold [`read_index`], [`check_rehearsal`] and [`check_entry`] to the results that
//! `entry_recorded.json` records for each arrangement. A row of [`check_entry`] runs over a scratch
//! tree of the recorded sources, tracked with git, with the row's runbooks and README written beside
//! them, and builds its `Sources` with stand-ins for Cargo and the lister. A row whose `readme` is a
//! list hands its texts to the README's reader in place of a README on disk.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::{GUIDE, check_entry, check_rehearsal, entry_place, fields, read_index};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{MAX_DEPTH, Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::paths::tests::Scratch;
use crate::readiness::documents_support::{self, text_of};
use crate::readiness::sources::tests::{ModuleStandIns, built, module_stand_ins, stand_in};
use crate::readiness::{INPUT_LIMIT, Seen, check_sections, readme_text};
use crate::text::Text;

const RECORDED: &str = include_str!("entry_recorded.json");

static VALUES: std::sync::LazyLock<Object> = std::sync::LazyLock::new(|| {
    documents_support::admitted(RECORDED).unwrap_or_else(|why| panic!("{why}"))
});

/// How a row's README reader answers: with the README of the scratch tree, with a fault on every
/// read, with a fault on the row's second read alone, or with one text for each read in turn.
enum Readme {
    Tree,
    Faults,
    FaultsSecond,
    Replies(Vec<&'static str>),
}

/// An outcome's kind, `value`, `refused` or `raised`, and its payload.
type Outcome = (&'static str, &'static Value);

struct Row {
    name: &'static str,
    used: &'static str,
    case: Option<&'static str>,
    files: Option<&'static Object>,
    args: &'static Object,
    readme: Readme,
    sections_fault: bool,
    refusing: bool,
    nested: Vec<(&'static Text, usize)>,
    pair: Option<&'static str>,
    result: Outcome,
    differs: Option<Outcome>,
    calls: Option<(usize, usize)>,
}

const KEYS: [&str; 9] = [
    "name", "use", "case", "files", "args", "pair", "result", "differs", "calls",
];

/// Each function a row can use, with the keys its `args` can hold.
const ARGS: [(&str, &[&str]); 3] = [
    ("read_index", &["data"]),
    ("check_rehearsal", &["name", "entry", "defined", "nested"]),
    (
        "check_entry",
        &[
            "entries",
            "linked",
            "lister",
            "sections",
            "readme",
            "sections_call",
        ],
    ),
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

/// `read` panics on a key outside [`KEYS`], on a `use` outside [`ARGS`] or an `args` key outside
/// that function's keys, on a `result` or a `differs` that [`outcome`] refuses, on a `readme` that
/// is neither a list of texts, `fault` nor `second`, on a `sections_call` other than `fault`, on a
/// `lister` other than `refusing`, on a `nested` that is empty or holds a count [`depth`] refuses,
/// on a row of [`check_entry`] without its two `calls` counts and a row of another function with
/// `calls`, and on two rows of one name.
fn read(values: &'static Object) -> Vec<Row> {
    let Some(Value::Array(rows)) = values.get("rows") else {
        panic!("the values file holds an array rows");
    };
    let rows: Vec<Row> = rows.iter().map(row_of).collect();
    let names: BTreeSet<&str> = rows.iter().map(|row| row.name).collect();
    assert_eq!(names.len(), rows.len(), "each row has a name of its own");
    rows
}

fn row_of(row: &'static Value) -> Row {
    let row = object(Some(row), "a row");
    for (key, _) in row.iter() {
        assert!(KEYS.iter().any(|name| key == name), "the key {key:?}");
    }
    let name = word(row.get("name"), "a row's name");
    let held = |key: &str| {
        let value = row.get(key)?;
        Some(outcome(value).unwrap_or_else(|why| panic!("{name}: {why}")))
    };
    let used = word(row.get("use"), name);
    let Some((_, keys)) = ARGS.iter().find(|(function, _)| *function == used) else {
        panic!("{name}: the function {used}");
    };
    let args = object(row.get("args"), name);
    for (key, _) in args.iter() {
        assert!(
            keys.iter().any(|known| key == known),
            "{name}: {used} takes no argument {key:?}"
        );
    }
    let flag = |key: &str, set: &str| match args.get(key) {
        None => false,
        Some(mode) if text_of(Some(mode)) == Some(set) => true,
        Some(mode) => panic!("{name}: the argument {key} is {set} or absent, not {mode:?}"),
    };
    let readme = match args.get("readme") {
        None => Readme::Tree,
        Some(Value::Array(replies)) => Readme::Replies(
            replies
                .iter()
                .map(|reply| word(Some(reply), name))
                .collect(),
        ),
        Some(mode) => match text_of(Some(mode)) {
            Some("fault") => Readme::Faults,
            Some("second") => Readme::FaultsSecond,
            _ => panic!("{name}: the README's reader {mode:?}"),
        },
    };
    let nested = match args.get("nested") {
        None => Vec::new(),
        Some(levels) => {
            let levels = object(Some(levels), name);
            assert!(!levels.is_empty(), "{name}: nested names no member");
            let leveled = |(key, levels): &'static (Text, Value)| match depth(levels) {
                Ok(levels) => (key, levels),
                Err(why) => panic!("{name}: nested {key:?}: {why}"),
            };
            levels.iter().map(leveled).collect()
        }
    };
    let calls = row.get("calls").map(|calls| {
        let calls = object(Some(calls), name);
        let count = |key: &str| match calls.get(key).map(whole) {
            Some(Ok(count)) => count,
            other => panic!("{name}: the calls hold a count {key}, not {other:?}"),
        };
        assert_eq!(calls.len(), 2, "{name}: the calls hold two counts");
        (count("readme"), count("sections"))
    });
    assert_eq!(
        calls.is_some(),
        used == "check_entry",
        "{name}: a row of check_entry, and no other, holds its calls"
    );
    Row {
        name,
        used,
        case: row.get("case").map(|case| word(Some(case), name)),
        files: row.get("files").map(|files| object(Some(files), name)),
        args,
        readme,
        sections_fault: flag("sections_call", "fault"),
        refusing: flag("lister", "refusing"),
        nested,
        pair: row.get("pair").map(|pair| word(Some(pair), name)),
        result: held("result").unwrap_or_else(|| panic!("{name} holds a result")),
        differs: held("differs"),
        calls,
    }
}

/// `whole` returns `Ok(n)` for an integer token whose value `n` fits in `usize`, and `Err`
/// otherwise.
fn whole(value: &Value) -> Result<usize, String> {
    match value {
        Value::Integer(whole) => whole
            .to_string()
            .parse()
            .map_err(|_| format!("{whole} is no count")),
        other => Err(format!("{other:?} is no whole number")),
    }
}

/// `depth` returns `Ok(n)` for an integer nesting level `n` from 1 to one less than [`MAX_DEPTH`],
/// so a list of `n` levels nests within the JSON reader's limit inside its entry.
fn depth(value: &Value) -> Result<usize, String> {
    match whole(value)? {
        levels if (1..MAX_DEPTH).contains(&levels) => Ok(levels),
        levels => Err(format!(
            "{levels} levels stand outside 1 to {}",
            MAX_DEPTH - 1
        )),
    }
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
const STAND_INS: [&str; 3] = ["cargo", "lister", "refusing-lister"];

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
    let tools = module_stand_ins(&scratch.0);
    let refusing = scratch.0.join("refusing");
    fs::create_dir(&refusing).expect("the refusing lister's directory is made");
    let failing = module_stand_ins(&refusing);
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
/// entries ask for in all. For [`Readme::Replies`] the sections check takes the reply of the latest
/// read. The sections check panics unless its entry has read the README twice.
struct Ran {
    got: Result<Value, Refusal>,
    readme: usize,
    sections: usize,
}

fn entries_ran(row: &Row, root: &Path, sources: &mut Sources) -> Ran {
    let (readme_calls, sections_calls) = (Cell::new(0_usize), Cell::new(0_usize));
    let entry_reads = Cell::new(0_usize);
    let latest = || {
        let Readme::Replies(replies) = &row.readme else {
            return None;
        };
        let read = readme_calls.get();
        let reply = read.checked_sub(1).and_then(|at| replies.get(at));
        Some(*reply.unwrap_or_else(|| panic!("{}: read {read} has no reply", row.name)))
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
        entry_reads.set(0);
        let readme = || {
            readme_calls.set(readme_calls.get() + 1);
            entry_reads.set(entry_reads.get() + 1);
            let fault = || Err(Refusal::fault(Text::from("the README read faults")));
            match &row.readme {
                Readme::Replies(_) => Ok(latest().map(str::to_owned)),
                Readme::Faults => fault(),
                Readme::FaultsSecond if readme_calls.get() == 2 => fault(),
                Readme::Tree | Readme::FaultsSecond => readme_text(root, INPUT_LIMIT),
            }
        };
        let sections = |readme: Option<&str>, seen: &mut Seen, sources: &mut Sources| {
            sections_calls.set(sections_calls.get() + 1);
            assert_eq!(
                entry_reads.get(),
                2,
                "{}: the README reads of the entry ahead of its sections check",
                row.name
            );
            if row.sections_fault {
                return Err(Refusal::fault(Text::from("the sections list faults")));
            }
            let held = match latest() {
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
            alone(
                rehearsed(name, entry, &defined, &row.nested)
                    .0
                    .map(|()| Value::Null),
            )
        }
        "check_entry" => {
            let planted = planted.expect("a row of check_entry runs over a tree");
            laid(&planted.root, row);
            let refusing = row.refusing;
            let mut sources = built(&planted.root, &planted.tools);
            let cargo = if refusing {
                sources = sources.with_cargo(planted.refusing.clone());
                &planted.refusing
            } else {
                &planted.tools.cargo
            };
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
fn outcome(outcome: &'static Value) -> Result<Outcome, String> {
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

/// `listed_deep` returns a list of depth `levels.max(1)`; both 0 and 1 produce an empty list.
fn listed_deep(levels: usize) -> Value {
    let mut value = Value::Array(Vec::new());
    for _ in 1..levels {
        value = Value::Array(vec![value]);
    }
    value
}

/// `levels_of` returns the levels of a list that holds one list at each level and an empty list
/// at its last, and `None` for every other value.
fn levels_of(value: &Value) -> Option<usize> {
    let (mut at, mut levels) = (value, 0);
    loop {
        let Value::Array(items) = at else {
            return None;
        };
        levels += 1;
        match items.as_slice() {
            [] => return Some(levels),
            [inner] => at = inner,
            _ => return None,
        }
    }
}

fn deepened(entry: &Object, nested: &[(&Text, usize)]) -> Object {
    let mut entry = entry.clone();
    for &(key, levels) in nested {
        entry.insert(key.clone(), listed_deep(levels));
    }
    entry
}

/// Stack size in bytes for the thread that builds, checks, and drops an entry with a nested
/// member.
const DEEP_STACK: usize = 16 << 20;

/// `rehearsed` returns what [`check_rehearsal`] gives for `entry` with the members of `nested`
/// deepened, and the bytes that call requests from the allocator. When `nested` contains a key,
/// a thread with a [`DEEP_STACK`]-byte stack builds, checks, and drops the entry. The call panics
/// unless each key in `nested` maps to a list of the specified depth.
fn rehearsed(
    name: &Text,
    entry: &Object,
    defined: &BTreeSet<String>,
    nested: &[(&Text, usize)],
) -> (Result<(), Refusal>, usize) {
    if nested.is_empty() {
        return crate::heap::asked(|| check_rehearsal(name, entry, defined));
    }
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .stack_size(DEEP_STACK)
            .spawn_scoped(scope, || {
                let entry = deepened(entry, nested);
                for &(key, levels) in nested {
                    let held = entry.get_text(key).and_then(levels_of);
                    assert_eq!(held, Some(levels), "the levels of {key:?}");
                }
                crate::heap::asked(|| check_rehearsal(name, &entry, defined))
            })
            .expect("the thread starts")
            .join()
            .expect("the check returns")
    })
}

/// `expected` uses `row.differs` when present, and the row's recorded `result` otherwise.
fn expected(row: &Row) -> Outcome {
    row.differs.unwrap_or(row.result)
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
    if let Some(recorded) = row.calls {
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

/// The separate logs distinguish two executables that both record `cargo`.
#[test]
fn the_stand_ins_start_where_the_sources_name_the_commands() {
    let rows = rows();
    let row = named(&rows, "a DRAFT entry over its runbook reads no reason");
    let planted = planted();
    laid(&planted.root, row);
    let mut sources = built(&planted.root, &planted.tools);
    assert_eq!(sources.cargo(), planted.tools.cargo.as_os_str());
    holds(row, &entries_ran(row, &planted.root, &mut sources));
    let logged = starts(&planted.tools.log);
    for tool in ["cargo", "lister"] {
        assert!(logged.iter().any(|start| start == tool), "{logged:?}");
    }
    assert!(
        logged
            .iter()
            .all(|start| STAND_INS.contains(&start.as_str())),
        "{logged:?}"
    );
    let other = planted.scratch.0.join("other");
    fs::create_dir(&other).expect("the other stand-in's directory is made");
    let others = module_stand_ins(&other);
    let mut elsewhere = built(&planted.root, &others);
    holds(row, &entries_ran(row, &planted.root, &mut elsewhere));
    assert_eq!(starts(&others.log), logged);
    assert_eq!(starts(&planted.tools.log), logged);
    let placed = named(&rows, "a tail two sources share is refused");
    laid(&planted.root, placed);
    holds(placed, &entries_ran(placed, &planted.root, &mut sources));
    // The log is cumulative, so the placement is held to the starts it adds to the first arm's:
    // the lister's alone, since these sources keep the lister the first arm built.
    let placing = starts(&planted.tools.log);
    let added = &placing[logged.len()..];
    assert!(
        !added.is_empty() && added.iter().all(|start| start == "lister"),
        "{added:?}"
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
    assert_eq!(rows.len(), 765);
    guarded(&overrides(&rows)).unwrap_or_else(|why| panic!("{why}"));
}

/// A row that holds a `differs`: its name, the kind and the payload of its recorded result, and the
/// kind and the payload of its `differs`. Each payload is the text [`crate::json::line`] writes for
/// it.
type Stated = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

/// A row's override in the members of [`Stated`], with its two payloads written from the row.
type Held = (&'static str, &'static str, String, &'static str, String);

/// Each row that holds a `differs`, with the script's whole outcome and the library's; an override
/// that is missing here, or that differs here in its name, in either kind or in either payload,
/// fails [`guarded`].
const STATED: [Stated; 43] = [
    (
        "bytes that are no JSON are refused",
        "refused",
        r#""runbook index is not JSON: Expecting value: line 1 column 11 (char 10)""#,
        "refused",
        r#""runbook index is not JSON: expected a value at byte 10""#,
    ),
    (
        "zero bytes are refused as no JSON",
        "refused",
        r#""runbook index is not JSON: Expecting value: line 1 column 1 (char 0)""#,
        "refused",
        r#""runbook index is not JSON: expected a value at byte 0""#,
    ),
    (
        "an index whose entry holds the UTF-8 bytes of a lone surrogate",
        "value",
        r#"[["\ud800"], []]"#,
        "refused",
        r#""runbook index is not JSON: the bytes are not UTF-8 from byte 74""#,
    ),
    (
        "an unknown alarm that holds an unassigned code point is refused with it",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device names unknown alarms ['a\\u0378']""#,
        "refused",
        r#""malformed runbook index: runbook RB-hold-device names unknown alarms ['a\u0378']""#,
    ),
    (
        "a fault of the README read passes on",
        "raised",
        r#""OSError""#,
        "raised",
        r#""fault the README read faults""#,
    ),
    (
        "a fault of the second README read passes on where every anchor resolves",
        "raised",
        r#""OSError""#,
        "raised",
        r#""fault the README read faults""#,
    ),
    (
        "a fault of the second README read passes on where an anchor is missing",
        "raised",
        r#""OSError""#,
        "raised",
        r#""fault the README read faults""#,
    ),
    (
        "a fault of the sections list passes on",
        "raised",
        r#""OSError""#,
        "raised",
        r#""fault the sections list faults""#,
    ),
    (
        "a decimal reference of 4,301 digits is a fault of the decoding",
        "raised",
        r#""ValueError""#,
        "raised",
        r#""fault a decimal character reference of 4301 digits passes the 4300 digits that an integer's text holds""#,
    ),
    (
        "a runbook in a folder whose name holds an escaped byte",
        "value",
        r#"[null]"#,
        "raised",
        r#""fault the directory of runbook RB-hold-device's file 'docs/runbooks/failover/\\udcff/hold.md' holds a lone surrogate""#,
    ),
    (
        "an entry without a status is a fault",
        "raised",
        r#""KeyError status""#,
        "raised",
        r#""fault the runbook index entry holds no status""#,
    ),
    (
        "an entry without a file is a fault",
        "raised",
        r#""KeyError file""#,
        "raised",
        r#""fault the runbook index entry holds no file""#,
    ),
    (
        "a status outside the three is a fault behind the paths",
        "raised",
        r#""KeyError DONE""#,
        "raised",
        r#""fault runbook RB-hold-device status 'DONE' is no verified status""#,
    ),
    (
        "paths of a number are a fault",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths are no iterable""#,
    ),
    (
        "paths of a number and a text are a fault as they sort",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold members that Python cannot order""#,
    ),
    (
        "a path that is a list is a fault",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold a member that has no hash""#,
    ),
    (
        "rungs of a number are a fault",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device rungs are no container""#,
    ),
    (
        "an entry without rehearsal is a fault",
        "raised",
        r#""KeyError rehearsal""#,
        "raised",
        r#""fault the runbook index entry holds no rehearsal""#,
    ),
    (
        "an entry without paths is a fault",
        "raised",
        r#""KeyError paths""#,
        "raised",
        r#""fault the runbook index entry holds no paths""#,
    ),
    (
        "an entry without limitations is a fault",
        "raised",
        r#""KeyError limitations""#,
        "raised",
        r#""fault the runbook index entry holds no limitations""#,
    ),
    (
        "an entry without rungs is a fault",
        "raised",
        r#""KeyError rungs""#,
        "raised",
        r#""fault the runbook index entry holds no rungs""#,
    ),
    (
        "an entry without verified_sha256 is a fault",
        "raised",
        r#""KeyError verified_sha256""#,
        "raised",
        r#""fault the runbook index entry holds no verified_sha256""#,
    ),
    (
        "an entry without verified_revision is a fault",
        "raised",
        r#""KeyError verified_revision""#,
        "raised",
        r#""fault the runbook index entry holds no verified_revision""#,
    ),
    (
        "more than twenty unknown texts and numbers are a fault as they sort",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold members that Python cannot order""#,
    ),
    (
        "a NaN beside other unknown numbers is refused with their list",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device paths [nan, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 17, 18, 19, 20, 21, 22, 23] are no anchors of docs/runbooks/failover/hold-device.md""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold a NaN beside another number""#,
    ),
    (
        "more than twenty unknown texts and numbers mixed in each half are a fault",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold members that Python cannot order""#,
    ),
    (
        "a null path beside an unknown number is a fault",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold members that Python cannot order""#,
    ),
    (
        "a null path beside an unknown text is a fault",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold members that Python cannot order""#,
    ),
    (
        "a NaN path beside one unknown number is a fault",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device paths [nan, 1] are no anchors of docs/runbooks/failover/hold-device.md""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold a NaN beside another number""#,
    ),
    (
        "a DRAFT entry without a file is a fault",
        "raised",
        r#""KeyError file""#,
        "raised",
        r#""fault the runbook index entry holds no file""#,
    ),
    (
        "paths of a number ahead of no file are a fault of the paths",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths are no iterable""#,
    ),
    (
        "a percent-escaped decimal reference of 4,301 digits in a README fragment is a fault of the anchors",
        "raised",
        r#""ValueError""#,
        "raised",
        r#""fault a decimal character reference of 4301 digits passes the 4300 digits that an integer's text holds""#,
    ),
    (
        "a section label that holds a lone surrogate is a fault of the digest",
        "raised",
        r#""UnicodeEncodeError""#,
        "raised",
        r#""fault the source part '\\udcff' holds a lone surrogate""#,
    ),
    (
        "an untracked link whose destination escapes an unassigned code point is refused with it",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device links the source files ['scripts/hit\\u0378.py'], which git does not track: a local link to a `.rs` or `.py` file names a file of the revision by its path from the runbook's directory""#,
        "refused",
        r#""malformed runbook index: runbook RB-hold-device links the source files ['scripts/hit\u0378.py'], which git does not track: a local link to a `.rs` or `.py` file names a file of the revision by its path from the runbook's directory""#,
    ),
    (
        "a runbook that is no UTF-8 is refused by its read",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device names docs/runbooks/failover/hold-device.md, which is no UTF-8 text: 'utf-8' codec can't decode byte 0xff in position 450: invalid start byte""#,
        "refused",
        r#""malformed runbook index: runbook RB-hold-device names docs/runbooks/failover/hold-device.md, which is no UTF-8 text: the bytes are not UTF-8 from byte 450""#,
    ),
    (
        "a DRAFT entry with no path whose file is a list nested 999 levels",
        "raised",
        r#""RecursionError""#,
        "value",
        r#"null"#,
    ),
    (
        "a VERIFIED entry whose file is a list nested 999 levels",
        "raised",
        r#""RecursionError""#,
        "value",
        r#"null"#,
    ),
    (
        "a VERIFIED entry with limitations whose file is a list nested 999 levels",
        "raised",
        r#""RecursionError""#,
        "refused",
        r#""malformed runbook index: runbook RB-hold-device reads VERIFIED with limitations""#,
    ),
    (
        "a NaN beside an unknown number and an unknown text is a fault as they sort",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold members that Python cannot order""#,
    ),
    (
        "a NaN beside null is a fault as they sort",
        "raised",
        r#""TypeError""#,
        "raised",
        r#""fault runbook RB-hold-device paths hold members that Python cannot order""#,
    ),
    (
        "a file that is a list of an unassigned code point is written with it beside an unknown path",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device paths ['x'] are no anchors of ['\\u0378']""#,
        "refused",
        r#""malformed runbook index: runbook RB-hold-device paths ['x'] are no anchors of ['\u0378']""#,
    ),
    (
        "a file that is an object keyed by an unassigned code point is written with it beside an unknown path",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device paths ['x'] are no anchors of {'\\u0378': 1}""#,
        "refused",
        r#""malformed runbook index: runbook RB-hold-device paths ['x'] are no anchors of {'\u0378': 1}""#,
    ),
    (
        "a file that is an object keyed by an unassigned code point is written with it where a verified entry names no path",
        "refused",
        r#""malformed runbook index: runbook RB-hold-device reads VERIFIED, but its rehearsal names no path of {'\\u0378': 1}""#,
        "refused",
        r#""malformed runbook index: runbook RB-hold-device reads VERIFIED, but its rehearsal names no path of {'\u0378': 1}""#,
    ),
];

fn overrides(rows: &[Row]) -> Vec<Held> {
    rows.iter()
        .filter_map(|row| {
            let ((script, recorded), (library, given)) = (row.result, row.differs?);
            let written = crate::json::line;
            Some((row.name, script, written(recorded), library, written(given)))
        })
        .collect()
}

fn stated(held: &Held, stated: &Stated) -> bool {
    (held.0, held.1, held.2.as_str(), held.3, held.4.as_str()) == *stated
}

/// `guarded` returns an error naming the first override that [`STATED`] lacks, or the first entry of
/// [`STATED`] that no override matches.
fn guarded(overrides: &[Held]) -> Result<(), String> {
    let outside = |held: &&Held| !STATED.iter().any(|entry| stated(held, entry));
    if let Some(outside) = overrides.iter().find(outside) {
        return Err(format!("{outside:?} is no stated difference"));
    }
    let missing = |entry: &&Stated| !overrides.iter().any(|held| stated(held, entry));
    if let Some(missing) = STATED.iter().find(missing) {
        return Err(format!("{missing:?} stands in no row"));
    }
    Ok(())
}

/// For nonempty `text`, `edits` returns five variants in order: remove the last character, append
/// `x`, replace the last character with `x` (`y` if it was `x`), remove the first character, and
/// replace all of `text` with `null` (`"a text"` if `text` was `null`).
fn edits(text: &str) -> [String; 5] {
    let mut cut = text.chars();
    let last = cut.next_back().expect("a payload's text holds a character");
    let mut headless = text.chars();
    headless.next();
    let other = if last == 'x' { 'y' } else { 'x' };
    let replaced = if text == "null" { "\"a text\"" } else { "null" };
    [
        cut.as_str().to_owned(),
        format!("{text}x"),
        format!("{}{other}", cut.as_str()),
        headless.as_str().to_owned(),
        replaced.to_owned(),
    ]
}

#[test]
fn a_difference_outside_the_stated_ones_fails_the_guard() {
    let rows = rows();
    let held = overrides(&rows);
    assert_eq!(held.len(), STATED.len());
    assert_eq!(guarded(&held), Ok(()));
    let unstated = "a DRAFT entry over its runbook reads no reason";
    assert!(named(&rows, unstated).differs.is_none());
    let outside = |changed: &[Held], at: usize| {
        let named = format!("{:?} is no stated difference", changed[at]);
        assert_eq!(guarded(changed), Err(named));
    };
    let others = |kind: &'static str| {
        ["value", "refused", "raised"].map(|other| (other != kind).then_some(other))
    };
    for at in 0..held.len() {
        let (name, script, recorded, library, given) = held[at].clone();
        let mut changes = vec![(unstated, script, recorded.clone(), library, given.clone())];
        for other in others(script).into_iter().flatten() {
            changes.push((name, other, recorded.clone(), library, given.clone()));
        }
        for other in others(library).into_iter().flatten() {
            changes.push((name, script, recorded.clone(), other, given.clone()));
        }
        for edited in edits(&recorded) {
            changes.push((name, script, edited, library, given.clone()));
        }
        for edited in edits(&given) {
            changes.push((name, script, recorded.clone(), library, edited));
        }
        assert_eq!(changes.len(), 15, "{name}");
        for changed in changes {
            assert_ne!(changed, held[at], "{name}");
            let mut one = held.clone();
            one[at] = changed;
            outside(&one, at);
        }
        let unlike = |other: &Held| {
            (other.1, &other.2, other.3, &other.4) != (script, &recorded, library, &given)
        };
        let swap = held.iter().position(unlike).expect("two entries differ");
        let mut swapped = held.clone();
        (swapped[at].0, swapped[swap].0) = (held[swap].0, held[at].0);
        outside(&swapped, at.min(swap));
        let mut dropped = held.clone();
        dropped.remove(at);
        let entry = STATED.iter().find(|entry| stated(&held[at], entry));
        let missing = format!("{:?} stands in no row", entry.expect("the entry is stated"));
        assert_eq!(guarded(&dropped), Err(missing));
    }
    let mut added = held.clone();
    let refusal = "\"a refusal\"".to_owned();
    added.push((unstated, "value", "null".to_owned(), "refused", refusal));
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

/// `files` returns one values file for each text of `rows`, a row without its braces.
fn files(rows: &[&str]) -> Vec<Object> {
    rows.iter()
        .map(|row| {
            documents_support::object(&format!(r#"{{"rows": [{{{row}}}]}}"#))
                .unwrap_or_else(|why| panic!("{why}"))
        })
        .collect()
}

/// `refusal` catches panics from `read(file).len()` and returns the panic message. It panics if
/// the read succeeds.
fn refusal(file: &'static Object) -> String {
    let read = std::panic::catch_unwind(|| read(file).len()).map_err(panicked);
    read.expect_err("the file is refused")
}

#[test]
fn an_outcome_that_holds_no_one_member_of_a_known_kind_is_refused_by_the_reader() {
    static FILES: std::sync::LazyLock<Vec<Object>> = std::sync::LazyLock::new(|| {
        let outcomes = [
            r#""result": {"raised": "OSError"}, "differs": {"raised": "fault x"}"#,
            r#""result": {"raised": "OSError", "value": null}, "differs": {"raised": "fault x"}"#,
            r#""result": {"raised": "OSError"}, "differs": {"raised": "fault x", "value": null}"#,
            r#""result": {}, "differs": {"raised": "fault x"}"#,
            r#""result": {"raised": "OSError"}, "differs": {"given": "fault x"}"#,
            r#""result": {"raised": "OSError"}, "differs": ["raised", "fault x"]"#,
            r#""result": ["raised", "OSError"]"#,
        ];
        let rows = outcomes.map(|outcomes| {
            format!(r#""name": "a row", "use": "read_index", "args": {{"data": null}}, {outcomes}"#)
        });
        files(&rows.each_ref().map(String::as_str))
    });
    let held: Held = (
        "a row",
        "raised",
        "\"OSError\"".to_owned(),
        "raised",
        "\"fault x\"".to_owned(),
    );
    assert_eq!(overrides(&read(&FILES[0])), [held]);
    for (at, words) in [
        (1, "a row: an outcome holds one member, not "),
        (2, "a row: an outcome holds one member, not "),
        (3, "a row: an outcome holds one member, not "),
        (
            4,
            "a row: an outcome's kind is value, refused or raised, not ",
        ),
        (5, "a row: an outcome is an object, not "),
        (6, "a row: an outcome is an object, not "),
    ] {
        let refusal = refusal(&FILES[at]);
        assert!(refusal.starts_with(words), "{at}: {refusal}");
    }
}

#[test]
fn a_row_whose_replay_settings_stand_outside_the_reader_s_form_is_refused() {
    const ENTRY: &str = r#""name": "a row", "use": "check_entry", "result": {"value": [null]}"#;
    const REHEARSAL: &str =
        r#""name": "a row", "use": "check_rehearsal", "result": {"value": null}"#;
    const CALLS: &str = r#""calls": {"readme": 0, "sections": 0}"#;
    const ARGS: &str = r#""entries": [], "linked": null"#;
    const ALONE: &str = r#""name": "RB-x", "entry": {}, "defined": []"#;
    static FILES: std::sync::LazyLock<Vec<Object>> = std::sync::LazyLock::new(|| {
        let entry =
            |args: &str, calls: &str| format!(r#"{ENTRY}, "args": {{{ARGS}{args}}}{calls}"#);
        let rehearsal =
            |args: &str, calls: &str| format!(r#"{REHEARSAL}, "args": {{{ALONE}{args}}}{calls}"#);
        let calls = format!(", {CALLS}");
        let rows = [
            entry("", &calls),
            entry(r#", "readme": ["a", "b"], "lister": "refusing""#, &calls),
            rehearsal("", ""),
            rehearsal(r#", "nested": {"file": 999}"#, ""),
            entry("", ""),
            entry("", r#", "calls": {"readme": 0, "other": 0}"#),
            entry("", r#", "calls": {"readme": 0, "sections": -1}"#),
            entry("", r#", "calls": {"readme": 0, "sections": 0, "other": 0}"#),
            rehearsal("", &calls),
            entry(r#", "nested": {"file": 3}"#, &calls),
            entry(r#", "reader": "fault""#, &calls),
            rehearsal(r#", "readme": "fault""#, ""),
            entry(r#", "lister": "refused""#, &calls),
            entry(r#", "sections_call": "faults""#, &calls),
            entry(r#", "readme": "third""#, &calls),
            entry(r#", "readme": ["a", 1]"#, &calls),
            rehearsal(r#", "nested": {}"#, ""),
            rehearsal(r#", "nested": {"file": 0}"#, ""),
            rehearsal(r#", "nested": {"file": 1000}"#, ""),
            rehearsal(r#", "nested": {"file": 18446744073709551616}"#, ""),
            rehearsal(r#", "nested": {"file": 3.0}"#, ""),
            r#""name": "a row", "use": "check", "args": {}, "result": {"value": null}"#.to_owned(),
        ];
        files(&rows.each_ref().map(String::as_str))
    });
    let plain = read(&FILES[0]);
    assert!(matches!(plain[0].readme, Readme::Tree) && !plain[0].refusing);
    let replies = read(&FILES[1]);
    assert!(matches!(&replies[0].readme, Readme::Replies(replies) if replies == &["a", "b"]));
    assert!(replies[0].refusing && replies[0].calls == Some((0, 0)));
    assert!(read(&FILES[2])[0].nested.is_empty());
    let nested = read(&FILES[3]);
    assert_eq!(nested[0].nested, [(&Text::from("file"), 999)]);
    assert_eq!(nested[0].calls, None);
    for (at, words) in [
        (
            4,
            "a row: a row of check_entry, and no other, holds its calls",
        ),
        (5, "a row: the calls hold a count sections, not None"),
        (6, "a row: the calls hold a count sections, not Some(Err("),
        (7, "a row: the calls hold two counts"),
        (
            8,
            "a row: a row of check_entry, and no other, holds its calls",
        ),
        (9, "a row: check_entry takes no argument 'nested'"),
        (10, "a row: check_entry takes no argument 'reader'"),
        (11, "a row: check_rehearsal takes no argument 'readme'"),
        (12, "a row: the argument lister is refusing or absent, not "),
        (
            13,
            "a row: the argument sections_call is fault or absent, not ",
        ),
        (14, "a row: the README's reader "),
        (15, "a row is a text"),
        (16, "a row: nested names no member"),
        (17, "a row: nested 'file': 0 levels stand outside 1 to 999"),
        (
            18,
            "a row: nested 'file': 1000 levels stand outside 1 to 999",
        ),
        (19, "a row: nested 'file': 18446744073709551616 is no count"),
        (20, "a row: nested 'file': Float(3.0) is no whole number"),
        (21, "a row: the function check"),
    ] {
        let refusal = refusal(&FILES[at]);
        assert!(refusal.contains(words), "{at}: {refusal}");
    }
}

#[test]
fn a_nested_member_is_a_list_of_the_levels_its_row_names() {
    let written = |levels| crate::json::text(&listed_deep(levels));
    assert_eq!(
        [written(1), written(2), written(3)],
        ["[]", "[[]]", "[[[]]]"]
    );
    // Dropping a list of depth `MAX_DEPTH - 1` can overflow the test thread's stack.
    let counted = |levels| {
        std::thread::Builder::new()
            .stack_size(DEEP_STACK)
            .spawn(move || levels_of(&listed_deep(levels)))
            .expect("the thread starts")
            .join()
            .expect("the count returns")
    };
    for levels in [1, 2, 3, MAX_DEPTH - 1] {
        assert_eq!(counted(levels), Some(levels));
    }
    let read = |text: &str| crate::json::parse(text).expect("the text is JSON");
    for other in ["[[], []]", "[[1]]", "[{}]", "1", "{}"] {
        assert_eq!(levels_of(&read(other)), None, "{other}");
    }
    for (count, levels) in [("1", 1), ("999", MAX_DEPTH - 1)] {
        assert_eq!(depth(&read(count)), Ok(levels));
    }
    for count in [
        "0",
        "1000",
        "18446744073709551615",
        "-1",
        "1.0",
        "\"3\"",
        "true",
        "null",
    ] {
        assert!(depth(&read(count)).is_err(), "{count}");
    }
    let key = Text::from("a\u{1}\"");
    let mut entry = Object::new();
    entry.insert(key.clone(), Value::Null);
    entry.insert("kept", Value::Bool(true));
    let deep = deepened(&entry, &[(&key, 2)]);
    assert_eq!(deep.len(), 2);
    assert_eq!(deep.get_text(&key).and_then(levels_of), Some(2));
    assert_eq!(deep.get("kept"), Some(&Value::Bool(true)));
    assert_eq!(entry.get_text(&key), Some(&Value::Null));
}

/// A `DRAFT` rehearsal that passes its paths asks the allocator for the same bytes whether its
/// `file` nests 3 levels or 999, and its refusal that writes `file` requests at least 1,992
/// additional bytes at 999 levels. Each allocation comparison starts with a warm-up call at 3
/// levels.
#[test]
fn a_rehearsal_writes_its_file_into_a_refusal_alone() {
    let rows = rows();
    let file = Text::from("file");
    let asked = |name: &str, levels: usize| {
        let row = named(&rows, name);
        assert_eq!(row.nested, [(&file, 3)], "{name}");
        let Value::String(slug) = member(row.args, "name") else {
            panic!("{name}: the name is a text");
        };
        let Value::Array(defined) = member(row.args, "defined") else {
            panic!("{name}: the anchors are a list");
        };
        let defined: BTreeSet<String> = defined
            .iter()
            .map(|anchor| word(Some(anchor), name).to_owned())
            .collect();
        let entry = object(Some(member(row.args, "entry")), name);
        rehearsed(slug, entry, &defined, &[(&file, levels)])
    };
    let passing = "a DRAFT entry with no path whose file is a list nested 3 levels passes";
    asked(passing, 3).0.expect("the entry passes");
    let (shallow, deep) = (asked(passing, 3), asked(passing, MAX_DEPTH - 1));
    assert_eq!(shallow.0, Ok(()));
    assert_eq!(shallow, deep);
    let verified = "a VERIFIED entry whose file is a list nested 3 levels passes";
    assert_eq!(asked(verified, MAX_DEPTH - 1).0, Ok(()));
    for (refused, counted) in [
        (
            "a DRAFT entry with an unknown path writes its file, a list nested 3 levels",
            true,
        ),
        (
            "a VERIFIED entry that names no path writes its file, a list nested 3 levels",
            false,
        ),
    ] {
        asked(refused, 3).0.expect_err("the entry is refused");
        let ((shallow, few), (deep, many)) = (asked(refused, 3), asked(refused, MAX_DEPTH - 1));
        let sentence = |refusal: Result<(), Refusal>| {
            let refusal = refusal.expect_err("the entry is refused");
            assert_eq!(refusal.kind(), Kind::Refused, "{refused}");
            let sentence = refusal.sentence().to_str();
            sentence.expect("the sentence is UTF-8").to_owned()
        };
        let (shallow, deep) = (sentence(shallow), sentence(deep));
        assert!(shallow.ends_with(" [[[]]]"), "{shallow}");
        let brackets = |levels: usize| format!("{}{}", "[".repeat(levels), "]".repeat(levels));
        assert_eq!(
            deep,
            shallow.replace(&brackets(3), &brackets(MAX_DEPTH - 1))
        );
        assert!(
            !counted || many >= few + 2 * (MAX_DEPTH - 4),
            "{refused}: {few} and {many}"
        );
    }
}

/// `replies` returns the two texts of a row's README reader, which differ.
fn replies(row: &Row) -> [&'static str; 2] {
    let Readme::Replies(replies) = &row.readme else {
        panic!("{}: the README's reader gives replies", row.name);
    };
    let [first, second] = replies.as_slice() else {
        panic!("{}: the README's reader gives two replies", row.name);
    };
    assert_ne!(first, second, "{}", row.name);
    [first, second]
}

/// `reason` returns the one reason of a row that holds one entry which reads stale.
fn reason(row: &Row) -> &'static str {
    match expected(row) {
        ("value", Value::Array(whys)) => match whys.as_slice() {
            [why] => word(Some(why), row.name),
            _ => panic!("{}: the row holds one reason", row.name),
        },
        other => panic!("{}: {other:?}", row.name),
    }
}

/// The first reply cites no source in the linked section and the second cites one. The digest of
/// the first row covers the section's bytes in the first reply and the source the second reply
/// binds, so the entry reads no reason only where the section's bytes come from the first read and
/// the sections check and the bound sources from the second. The third row holds the first row's
/// two replies in the other order, and the sections check refuses its list.
#[test]
fn the_sections_list_takes_the_text_of_the_second_readme_read() {
    let rows = rows();
    let [bound, stale, uncited] = [
        "the bound sources are those of the second README read",
        "a stale entry names the bound sources of the second README read",
        "the sections list is checked over the second README read, which cites no source",
    ]
    .map(|name| named(&rows, name));
    let [first, second] = replies(bound);
    assert_eq!(replies(stale), [first, second]);
    assert_eq!(replies(uncited), [second, first]);
    let (args, turned) = (wrapped(Some(bound.args)), wrapped(Some(uncited.args)));
    assert_eq!(differing(args.as_ref(), turned.as_ref()), 2);
    assert!(same(
        wrapped(bound.files).as_ref(),
        wrapped(uncited.files).as_ref()
    ));
    let planted = planted();
    let ran = |row: &Row| {
        let got = ran(row, Some(&planted));
        holds(row, &got);
        assert_eq!((got.readme, got.sections), (2, 1), "{}", row.name);
        got.got
    };
    assert_eq!(ran(bound), Ok(Value::Array(vec![Value::Null])));
    let cited = " or a source those sections cite ['crates/kestrike/src/storage/store/dynamo.rs'] changed after";
    assert!(reason(stale).contains(cited), "{}", reason(stale));
    assert_eq!(
        ran(stale),
        Ok(Value::Array(vec![Value::String(Text::from(reason(stale)))]))
    );
    let refusal = ran(uncited).expect_err("the list is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert!(
        refusal
            .sentence()
            .ends_with(&Text::from(", which cites no such source")),
        "{refusal:?}"
    );
}

#[test]
fn a_missing_anchor_is_read_from_the_first_readme_read_and_its_reason_from_the_second() {
    let rows = rows();
    let [formless, lacking, absent, resolved] = [
        "a missing anchor's reason names the form where the second README read is out of its form",
        "a missing anchor's reason names the README where the second README read keeps its form",
        "an anchor the first README read lacks is missing where the second read holds it",
        "an anchor the first README read holds resolves where the second read lacks it",
    ]
    .map(|name| named(&rows, name));
    let turned = |row: &Row| {
        let [first, second] = replies(row);
        [second, first]
    };
    assert_eq!(replies(lacking), turned(formless));
    assert_eq!(replies(resolved), turned(absent));
    let [out_of_form, held_no_longer] = [
        "which resolve only while the README keeps the form",
        "which the README no longer holds",
    ];
    for (row, words, other) in [
        (formless, out_of_form, held_no_longer),
        (lacking, held_no_longer, out_of_form),
        (absent, held_no_longer, out_of_form),
    ] {
        let reason = reason(row);
        assert!(
            reason.contains(words) && !reason.contains(other),
            "{reason}"
        );
    }
    let planted = planted();
    for (row, calls) in [
        (formless, (2, 0)),
        (lacking, (2, 0)),
        (absent, (2, 0)),
        (resolved, (2, 1)),
    ] {
        let got = ran(row, Some(&planted));
        holds(row, &got);
        assert_eq!((got.readme, got.sections), calls, "{}", row.name);
    }
    assert_eq!(expected(resolved).0, "value");
    assert!(identical(
        expected(resolved).1,
        &Value::Array(vec![Value::Null])
    ));
}

#[test]
fn a_row_holds_its_calls_beside_its_result() {
    let rows = rows();
    let row = named(
        &rows,
        "an entry that cites an anchor reads the README and the sections list",
    );
    let planted = planted();
    let got = ran(row, Some(&planted));
    holds(row, &got);
    assert_eq!(row.calls, Some((got.readme, got.sections)));
    for (readme, sections) in [
        (got.readme, got.sections + 1),
        (got.readme + 1, got.sections),
    ] {
        let more = Ran {
            got: got.got.clone(),
            readme,
            sections,
        };
        let refusal = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| holds(row, &more)))
            .map_err(panicked)
            .expect_err("the calls differ");
        assert!(refusal.contains(": the calls"), "{refusal}");
    }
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
    assert_eq!(held.len(), 223);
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
        let calls = row.calls != control.calls;
        assert!(
            key != other_key || !crate::python::equal(value, other_value) || calls,
            "{} gives the outcome of {pair}",
            row.name
        );
        paired += 1;
    }
    assert_eq!(paired, 139);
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

/// `paged` checks the entry of the recorded row `the_index_is_judged_from_the_bytes_its_pin_covers 1`
/// with `stored` as its status over the recorded page, in which `edit` replaces `from` with `to`.
fn paged(planted: &Planted, [from, to]: [&str; 2], stored: &str) -> Result<Option<Text>, Refusal> {
    let rows = rows();
    let row = named(&rows, "the_index_is_judged_from_the_bytes_its_pin_covers 1");
    laid(&planted.root, row);
    let Value::Array(entries) = member(row.args, "entries") else {
        panic!("{}: the entries are a list", row.name);
    };
    let mut entry = object(entries.first(), row.name).clone();
    entry.insert("status", Value::String(Text::from(stored)));
    let body = word(tree().get("body"), "the body");
    let page = body.replace(from, to);
    assert_eq!(page == body, from == to, "the page holds {from:?}");
    let file = word(entry.get("file"), row.name);
    fs::write(planted.root.join(file), page).expect("the page is written");
    let mut sources = built(&planted.root, &planted.tools);
    check_entry(
        &Value::Object(entry),
        None,
        &planted.root,
        || Ok(None),
        |_, _, _| panic!("a DRAFT entry reads no sections list"),
        &mut Seen::default(),
        &mut sources,
    )
    .map(|(why, _)| why)
}

const STATUS_ROW: &str = "| Status | x |";

/// A wrong implementation that compares no cell passes the first two rows, one that refuses every
/// cell other than the stored status refuses the row of `x`, and one that reads a `Status` row of
/// any table refuses the last row, whose page opens with another header. A reader of the one
/// spelling `| Status | <cell> |` passes the four padded rows, and one that reads every line up
/// to the next empty line refuses the page whose table ends at a fence.
#[test]
fn a_page_whose_status_cell_names_another_status_than_its_entry_stores_is_refused() {
    let planted = planted();
    let refused = |row: &str, cell: &str, stored: &str| {
        let refusal = paged(&planted, [STATUS_ROW, row], stored).expect_err("the page is refused");
        assert_eq!(refusal.kind(), Kind::Refused, "{row:?} over {stored}");
        assert_eq!(
            refusal.sentence().to_string(),
            format!(
                "malformed runbook index: runbook RB-hold-device's page states the status {cell} \
                 and its index entry stores {stored}"
            ),
            "{row:?}"
        );
    };
    refused("| Status | DRAFT |", "DRAFT", "VERIFIED");
    let limited = "VERIFIED WITH LIMITATIONS";
    refused(
        "| Status | VERIFIED WITH LIMITATIONS |",
        limited,
        "VERIFIED",
    );
    for row in [
        "| Status | VERIFIED |",
        "| Status | VERIFIED | ",
        "| Status | VERIFIED |\t",
        "| Status |\tVERIFIED |",
        "| Status | VERIFIED\t|",
        "| Status | VERIFIED",
    ] {
        refused(row, "VERIFIED", "DRAFT");
    }
    for row in [
        "| Status | DRAFT |",
        "| Status |\tDRAFT\t| ",
        "| Status | x |",
        "| Status | `VERIFIED` |",
        "| Status | VERIFIED until rehearsed |",
        "```\n| Status | VERIFIED |\n```",
    ] {
        assert_eq!(
            paged(&planted, [STATUS_ROW, row], "DRAFT"),
            Ok(None),
            "{row:?}"
        );
    }
    let equal = paged(&planted, [STATUS_ROW, "| Status | VERIFIED |"], "VERIFIED");
    let sentence = equal.expect_err("a later rule refuses the entry");
    let later = "is verified without the sha256 of its action source crates/kestrike/src/config.rs";
    assert!(
        sentence.sentence().to_string().ends_with(later),
        "{sentence}"
    );
    let unheaded = [
        "| Row | Content |\n| --- | --- |\n| Owner | x |\n| Revision | x |\n| Status | x |",
        "| Row | Contents |\n| --- | --- |\n| Owner | x |\n| Revision | x |\n| Status | VERIFIED |",
    ];
    assert_eq!(paged(&planted, unheaded, "DRAFT"), Ok(None));
}

/// The entry is the verified one of a recorded row that passes. Each slip keeps the first line the
/// recorded rows hold for its rule, and its place is worked by hand. A place that names the first
/// entry of the slip's id fails the first slip, whose list holds the passing entry ahead of it.
#[test]
fn a_place_names_each_slip_of_a_recorded_rehearsal_behind_its_first_line() {
    let rows = rows();
    let row = named(
        &rows,
        "a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths 11",
    );
    let Value::Array(entries) = member(row.args, "entries") else {
        panic!("{}: the entries are a list", row.name);
    };
    let passing = object(entries.first(), row.name);
    let name = Text::from("RB-hold-device");
    let defined = ["rb-hold-device", "rb-hold-store"]
        .map(str::to_owned)
        .into();
    assert_eq!(fields(&name, passing), Ok(()));
    assert_eq!(check_rehearsal(&name, passing, &defined), Ok(()));
    let placed = |entries: &[&Object], refusal: &Refusal| {
        let entries: Vec<Value> = entries
            .iter()
            .map(|entry| Value::Object((*entry).clone()))
            .collect();
        entry_place(&entries, refusal).map(|place| place.to_string())
    };
    let mut revised = passing.clone();
    revised.insert("verified_revision", Value::String(Text::from("46")));
    let refusal = fields(&name, &revised).expect_err("a Revision row is no commit");
    assert_eq!(
        refusal.sentence().to_string(),
        "malformed runbook index: runbook RB-hold-device verified_revision is neither null nor a \
         commit"
    );
    assert_eq!(
        placed(&[passing, &revised], &refusal).as_deref(),
        Some(
            "entries[1].verified_revision holds '46', where it takes null or the commit the \
             rehearsal ran at, 40 digits of 0-9 and a-f, which the runbook's Revision row is not"
        )
    );
    let mut undigested = passing.clone();
    let Some(Value::Object(rehearsal)) = undigested.get_mut("rehearsal") else {
        panic!("{}: the entry records a rehearsal", row.name);
    };
    rehearsal.remove("record_sha256");
    let refusal = check_rehearsal(&name, &undigested, &defined).expect_err("a key is absent");
    assert_eq!(
        refusal.sentence().to_string(),
        "malformed runbook index: runbook RB-hold-device rehearsal is neither null nor ['author', \
         'date', 'executor', 'record_sha256', 'result']"
    );
    assert_eq!(
        placed(&[&undigested], &refusal).as_deref(),
        Some("entries[0].rehearsal lacks the key 'record_sha256'")
    );
    assert_eq!(placed(&[passing], &refusal), None);
    let other = Refusal::refused(Text::from("malformed runbook index: another rule"));
    assert_eq!(placed(&[&revised, &undigested], &other), None);
}

/// `stepped` checks the verified entry of a recorded row that passes, with `status`, the
/// limitations `limited` and the paths `more` beside its own two, over the recorded body with
/// `steps` behind it. Where `fresh` holds, the entry records the digest of the page as written,
/// as a rehearsal of that page does. It returns whether the entry reads a stale reason.
fn stepped(
    planted: &Planted,
    status: &str,
    limited: &[&str],
    more: &[&str],
    steps: &str,
    fresh: bool,
) -> Result<bool, Refusal> {
    let rows = rows();
    let row = named(
        &rows,
        "a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths 11",
    );
    let Value::Array(entries) = member(row.args, "entries") else {
        panic!("{}: the entries are a list", row.name);
    };
    let texts = |texts: &[&str]| {
        let texts = texts.iter().map(|text| Value::String(Text::from(*text)));
        Value::Array(texts.collect())
    };
    laid(&planted.root, row);
    let mut entry = object(entries.first(), row.name).clone();
    entry.insert("status", Value::String(Text::from(status)));
    entry.insert("limitations", texts(limited));
    let paths = [&["rb-hold-device", "rb-hold-store"], more].concat();
    entry.insert("paths", texts(&paths));
    let page = format!("{}{steps}", word(tree().get("body"), "the body"));
    if fresh {
        let digest = crate::python::hexdigest(page.as_bytes());
        entry.insert("verified_sha256", Value::String(Text::from(digest)));
    }
    let file = word(entry.get("file"), row.name);
    fs::write(planted.root.join(file), page).expect("the page is written");
    let mut sources = built(&planted.root, &planted.tools);
    check_entry(
        &Value::Object(entry),
        None,
        &planted.root,
        || Ok(None),
        |_, _, _| panic!("the page links no section of the README"),
        &mut Seen::default(),
        &mut sources,
    )
    .map(|(why, _)| why.is_some())
}

const STEPS: &str = "\n### Step 1: Read\n\n### Step 2: Act\n";
const LIMITED: (&str, [&str; 1]) = (
    "VERIFIED WITH LIMITATIONS",
    ["the release path is unrehearsed"],
);

/// The page holds two step headings and the entry's own paths name neither. A rule that holds
/// every verified status to the steps refuses the entry with limitations, one that reads the
/// first step alone passes the entry whose paths name it, and one that runs ahead of the digest
/// refuses the row whose steps were added after its digest was recorded. The last page holds a
/// heading of level three that opens with another word, beside a lettered step and a step whose
/// label holds a hyphen: a rule that takes every anchor that opens with `step` asks for all
/// three, and one that takes a label of letters and one digit alone leaves the third out.
#[test]
fn a_plain_verified_entry_whose_paths_leave_out_a_step_heading_is_refused() {
    let planted = planted();
    let left = |steps: &str| {
        Err(Refusal::refused(Text::from(format!(
            "malformed runbook index: runbook RB-hold-device reads VERIFIED and its paths leave \
             out the steps {steps} of docs/runbooks/failover/hold-device.md: a rehearsal that \
             leaves a step unexercised records VERIFIED WITH LIMITATIONS"
        ))))
    };
    let stepped = |status, limited: &[&str], more: &[&str], steps, fresh| {
        stepped(&planted, status, limited, more, steps, fresh)
    };
    let (plain, both) = ("VERIFIED", ["step-1-read", "step-2-act"]);
    assert_eq!(stepped(plain, &[], &[], "", false), Ok(false));
    let neither = left("['step-1-read', 'step-2-act']");
    assert_eq!(stepped(plain, &[], &[], STEPS, true), neither);
    let second = left("['step-2-act']");
    assert_eq!(stepped(plain, &[], &["step-1-read"], STEPS, true), second);
    assert_eq!(stepped(plain, &[], &both, STEPS, true), Ok(false));
    assert_eq!(stepped(LIMITED.0, &LIMITED.1, &[], STEPS, true), Ok(false));
    assert_eq!(stepped(plain, &[], &[], STEPS, false), Ok(true));
    let titled = "\n### Steps of a rollback\n\n### Step G2: Act\n\n### Step P-2: Close\n";
    let labelled = left("['step-g2-act', 'step-p-2-close']");
    assert_eq!(stepped(plain, &[], &[], titled, true), labelled);
    let hyphened = left("['step-p-2-close']");
    assert_eq!(
        stepped(plain, &[], &["step-g2-act"], titled, true),
        hyphened
    );
    let labels = ["step-g2-act", "step-p-2-close"];
    assert_eq!(stepped(plain, &[], &labels, titled, true), Ok(false));
}

#[test]
fn a_path_names_the_step_heading_whose_anchor_an_explicit_anchor_of_the_page_repeats() {
    let planted = planted();
    let left = |steps: &str| {
        Err(Refusal::refused(Text::from(format!(
            "malformed runbook index: runbook RB-hold-device reads VERIFIED and its paths leave \
             out the steps {steps} of docs/runbooks/failover/hold-device.md: a rehearsal that \
             leaves a step unexercised records VERIFIED WITH LIMITATIONS"
        ))))
    };
    let stepped = |more: &[&str], steps| stepped(&planted, "VERIFIED", &[], more, steps, true);
    let repeated = "\n<a id=\"step-2-act\"></a>\n\n### Step 1: Read\n\n### Step 2: Act\n";
    assert_eq!(stepped(&["step-1-read", "step-2-act"], repeated), Ok(false));
    assert_eq!(stepped(&["step-1-read"], repeated), left("['step-2-act']"));
    let alone = "\n<a id=\"step-2-act\"></a>\n\n### Step 1: Read\n\n### Step 2: Close\n";
    let close = left("['step-2-close']");
    assert_eq!(stepped(&["step-1-read", "step-2-act"], alone), close);
    assert_eq!(stepped(&["step-1-read", "step-2-close"], alone), Ok(false));
}

/// `held` is the refusal of the plain `VERIFIED` entry of [`stepped`] over a page whose line
/// `number`, counted from 1, looks like a step heading and is none; `line` is that line's text as
/// the refusal quotes it.
fn held(number: usize, line: &str) -> Result<bool, Refusal> {
    Err(Refusal::refused(Text::from(format!(
        "malformed runbook index: runbook RB-hold-device reads VERIFIED, and line {number} of \
         docs/runbooks/failover/hold-device.md looks like a step heading that the check counts \
         as none: {line}. The check counts a line that opens with `### Step` and a label of \
         letters, digits and hyphens that holds a digit, outside fenced blocks and comments: \
         write a step so and reword any other line. An entry that reads VERIFIED WITH \
         LIMITATIONS is taken over such a page"
    ))))
}

/// Each page stands behind the recorded body of 23 lines and opens with an empty line, so its
/// first step is line 25, and the entry's paths name that step alone. On each held page a second
/// step, or a line written as one, stands where the scan of the page's headings does not read a
/// step: behind a quote marker with two blanks, behind a list marker, below a run of backticks
/// in a raw HTML block, below a fence that a list item opens at two columns and closes at four,
/// under emphasis marks, with a label of no digit, in lower case, under four hashes, with a
/// hyphen behind the word, in a comment, and in a fence as an example. A rule that counts the
/// steps the scan reads takes each of those entries as
/// naming every step, and one that looks for the literal `### Step` behind a marker passes the
/// first. The controls hold a comment and a first-column fence with no such line and a heading
/// that names a step behind other words: a rule that holds every comment, every fence or every
/// heading with the word refuses them.
#[test]
fn a_plain_verified_entry_is_held_over_a_line_that_looks_like_a_step_heading_and_is_none() {
    let planted = planted();
    let first = ["step-1-read"];
    let plain = |steps: &str| stepped(&planted, "VERIFIED", &[], &first, steps, true);
    let page = |rest: &str| format!("\n### Step 1: Read\n\n{rest}\n");
    let rows = [
        ("> ###  Step 2: Act", 27, "'> ###  Step 2: Act'"),
        ("- ### Step 2: Act", 27, "'- ### Step 2: Act'"),
        (
            "<pre>\n```\n</pre>\n\n### Step 2: Act",
            31,
            "'### Step 2: Act'",
        ),
        (
            "- run:\n\n  ```\n  command\n    ```\n\n### Step 2: Act",
            33,
            "'### Step 2: Act'",
        ),
        ("### **Step 2**: Act", 27, "'### **Step 2**: Act'"),
        ("### Step A: Act", 27, "'### Step A: Act'"),
        ("### step 2: Act", 27, "'### step 2: Act'"),
        ("#### Step 2: Act", 27, "'#### Step 2: Act'"),
        ("## Step 2: Restore", 27, "'## Step 2: Restore'"),
        ("# Step 2: Restore", 27, "'# Step 2: Restore'"),
        ("### S**te**p 2: Act", 27, "'### S**te**p 2: Act'"),
        (
            "> ### S**te**p 2: Restore",
            27,
            "'> ### S**te**p 2: Restore'",
        ),
        (
            "1. - ## S**te**p 2: Restore",
            27,
            "'1. - ## S**te**p 2: Restore'",
        ),
        ("Step 2: Restore\n---------------", 27, "'Step 2: Restore'"),
        ("S**te**p 2: Restore\n===", 27, "'S**te**p 2: Restore'"),
        ("S**te**p\n2: Restore\n---", 27, "'S**te**p'"),
        ("Step 2: Restore\n2. # note\n---", 27, "'Step 2: Restore'"),
        ("Step 2: Restore\n    # note\n---", 27, "'Step 2: Restore'"),
        (
            "> Step 2: Restore\n> 3. # note\n> ---",
            27,
            "'> Step 2: Restore'",
        ),
        ("Restore\n- Step 2: x\n  ---", 28, "'- Step 2: x'"),
        (
            "```\ncommand\n```\nStep 2: Restore\n---",
            30,
            "'Step 2: Restore'",
        ),
        ("_Step_ 2: Restore\n---", 27, "'_Step_ 2: Restore'"),
        ("__Step 2__: Restore\n===", 27, "'__Step 2__: Restore'"),
        ("### _S**te**p 2_: Act", 27, "'### _S**te**p 2_: Act'"),
        ("### &#83;tep 2: Act", 27, "'### &#83;tep 2: Act'"),
        ("> ### S&#116;ep 2: Act", 27, "'> ### S&#116;ep 2: Act'"),
        ("&#83;tep 2: Restore\n---", 27, "'&#83;tep 2: Restore'"),
        (
            "<pre>\n```\n</pre>\n\n### S**te**p 2: Act",
            31,
            "'### S**te**p 2: Act'",
        ),
        (
            "<!--\n### S**te**p 2: Act\n-->",
            28,
            "'### S**te**p 2: Act'",
        ),
        ("> Step 2: Restore\n> ---", 27, "'> Step 2: Restore'"),
        (
            "- Step 2: Restore\n  the host\n  ---",
            27,
            "'- Step 2: Restore'",
        ),
        ("### Step-down of a host", 27, "'### Step-down of a host'"),
        (
            "The page says ## Step 2: Restore here.",
            27,
            "'The page says ## Step 2: Restore here.'",
        ),
        (
            "The page says #-Step 2 here.",
            27,
            "'The page says #-Step 2 here.'",
        ),
        ("See ###step-2 here.", 27, "'See ###step-2 here.'"),
        ("<!--\n### Step 2: Act\n-->", 28, "'### Step 2: Act'"),
        ("```\n### Step 9: Example\n```", 28, "'### Step 9: Example'"),
    ];
    let read: Vec<_> = rows.iter().map(|(rest, ..)| plain(&page(rest))).collect();
    let asked: Vec<_> = rows.iter().map(|(_, at, line)| held(*at, line)).collect();
    assert_eq!(read, asked);
    let nested = page("- run:\n\n  ```\n  command\n    ```\n\n### Step 2: Act");
    let limited = stepped(&planted, LIMITED.0, &LIMITED.1, &first, &nested, true);
    assert_eq!(limited, Ok(false));
    let noted = page("<!-- a note -->\n\n```\ncommand\n```\n\n### Before step 2");
    assert_eq!(plain(&noted), Ok(false));
    let linked = page("See [step 1](#step-1-read) and [the next](RB-x.md#step-2-act).\n\n## Steps");
    assert_eq!(plain(&linked), Ok(false));
    let doubled = page("See [the next](RB-x.md##step-2-act) and the tag ##step-2.\n\n## Steps");
    assert_eq!(plain(&doubled), Ok(false));
    for unstepped in [
        "> ### Before step 2",
        "Restore the host\n---",
        "Step 2 follows.\n\n---",
        "| Step 2 | Restore |\n| --- | --- |",
        "> Steps\n> ===",
        "Step 2 follows.\n- # Note\n---",
        "Step 2 follows.\n> # Note\n> ---",
        "Safety\nStep 2 is optional\n===",
        "> Safety\n> Step 2 is optional\n> ===",
    ] {
        assert_eq!(plain(&page(unstepped)), Ok(false), "{unstepped:?}");
    }
    let fenced = page("```\ncommand\n```\n\n### Step 2: Act");
    let both = ["step-1-read", "step-2-act"];
    assert_eq!(
        stepped(&planted, "VERIFIED", &[], &both, &fenced, true),
        Ok(false)
    );
    let second = plain(&fenced).expect_err("the second step is left out");
    let sentence = second.sentence().to_string();
    assert!(
        sentence.contains("leave out the steps ['step-2-act']"),
        "{sentence}"
    );
}

/// `committed` reads each runbook of the checkout's `docs/runbooks/failover/`, every Markdown
/// file there but the README, as its name and its text, in the order of the names.
fn committed() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover");
    let mut pages = Vec::new();
    for found in fs::read_dir(&folder).expect("the runbooks' directory is read") {
        let name = found
            .expect("an entry of the directory is read")
            .file_name();
        let name = name.to_str().expect("a runbook's name is UTF-8").to_owned();
        if name.ends_with(".md") && name != "README.md" {
            let text = fs::read_to_string(folder.join(&name)).expect("a runbook is read");
            pages.push((name, text));
        }
    }
    pages.sort();
    pages
}

/// The anchor of each line of `page` that opens with `### Step `, worked apart from the scan: the
/// heading's text in lower case, each space as a hyphen and every mark other than a letter, a
/// digit, `-` and `_` left out, as the README writes a path. It holds for a page whose step
/// headings differ and hold no link.
fn written_steps(page: &str) -> Vec<String> {
    page.lines()
        .filter_map(|line| line.strip_prefix("### "))
        .filter(|words| words.starts_with("Step "))
        .map(|words| {
            let kept = |mark: &char| mark.is_alphanumeric() || matches!(mark, '-' | '_' | ' ');
            let slug: String = words.trim().to_lowercase().chars().filter(kept).collect();
            slug.replace(' ', "-")
        })
        .collect()
}

/// `recorded_over` runs the step rule on a plain `VERIFIED` entry of `paths` over `page`.
fn recorded_over(page: &str, paths: &[String]) -> Result<(), Refusal> {
    let paths = paths
        .iter()
        .map(|path| Value::String(Text::from(path.as_str())));
    let mut entry = Object::new();
    entry.insert("paths", Value::Array(paths.collect()));
    let (name, file) = (Text::from("RB-page"), Text::from("the page"));
    let status = Value::String(Text::from("VERIFIED"));
    super::unexercised(&name, &entry, &status, page, &file)
}

/// Each committed runbook is read from the directory, so a page added later is held to the rule:
/// every line of it that looks like a step heading is a step the rule counts, and the steps the
/// rule counts are the lines written `### Step `, each of which a record must name. A rule that
/// holds a page for a fence off the first column refuses `RB-orphan-cleanup.md`, whose fence
/// opens and closes at two columns, and one that counts no step behind such a fence takes the
/// record without a later step. The case names each page whose records read otherwise.
#[test]
fn a_full_record_of_each_committed_runbook_passes_the_step_rule() {
    let pages = committed();
    let orphan = pages
        .iter()
        .find(|(name, _)| name == "RB-orphan-cleanup.md");
    let (_, orphan) = orphan.expect("the directory holds RB-orphan-cleanup.md");
    assert!(written_steps(orphan).len() > 1, "the page holds its steps");
    let mut wrong = Vec::new();
    for (name, page) in &pages {
        let written = written_steps(page);
        if let Err(refusal) = recorded_over(page, &written) {
            wrong.push(format!("{name}: {}", refusal.sentence()));
        }
        for (at, step) in written.iter().enumerate() {
            let mut others = written.clone();
            others.remove(at);
            let named = format!("leave out the steps ['{step}'] of the page");
            match recorded_over(page, &others) {
                Err(refusal) if refusal.sentence().to_string().contains(&named) => {}
                other => wrong.push(format!("{name} without {step}: {other:?}")),
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

const HEADED: &str =
    "| Row | Content |\n| --- | --- |\n| Owner | x |\n| Revision | x |\n| Status | x |";

fn page_refused(planted: &Planted, edit: [&str; 2], cell: &str, stored: &str) {
    let refusal = paged(planted, edit, stored).expect_err("the page is refused");
    assert_eq!(refusal.kind(), Kind::Refused, "{edit:?} over {stored}");
    assert_eq!(
        refusal.sentence().to_string(),
        format!(
            "malformed runbook index: runbook RB-hold-device's page states the status {cell} and \
             its index entry stores {stored}"
        ),
        "{edit:?}"
    );
}

#[test]
fn a_status_row_is_read_behind_a_row_with_no_outer_pipe_or_with_a_leading_blank() {
    let planted = planted();
    for loose in [
        "Note | x |",
        " | Note | x |",
        "| Note | x",
        "Note | x",
        "Note",
        "a note of one cell",
        "<b>Note</b> | x |",
        "<b>Note</b>",
        "<https://example.test> | x",
        "< 5 | x",
        "#tag | x",
    ] {
        let rows = format!("{loose}\n| Status | VERIFIED |");
        page_refused(&planted, [STATUS_ROW, &rows], "VERIFIED", "DRAFT");
    }
    for row in [
        "Status | VERIFIED |",
        " | Status | VERIFIED |",
        "Status | VERIFIED",
        "| Status | VERIFIED | x |",
        "| Status | VERIFIED\u{b} |",
        "| Status |\u{c}VERIFIED |",
        "|\u{b}Status\u{c}| VERIFIED |",
    ] {
        page_refused(&planted, [STATUS_ROW, row], "VERIFIED", "DRAFT");
    }
    for rows in [
        "| Status \\| VERIFIED |",
        "| Status | | VERIFIED |",
        "| Status |",
        "\n| Status | VERIFIED |",
        " \t\n| Status | VERIFIED |",
        "~~~\n| Status | VERIFIED |\n~~~",
        "   ```\n| Status | VERIFIED |\n   ```",
        "## Next\n| Status | VERIFIED |",
        "## Next\n| Row | Content |\n| --- | --- |\n| Status | VERIFIED |",
        "## a | b\n| Status | VERIFIED |",
        "## a | b\n| Row | Content |\n| --- | --- |\n| Status | VERIFIED |",
        "> a | b\n| Status | VERIFIED |",
        "- a | b\n| Status | VERIFIED |",
        "<div> a | b\n| Status | VERIFIED |",
        "<!-- note --> | y\n| Status | VERIFIED |",
        "<pre>\n| Status | VERIFIED |",
        "<b>\n| Status | VERIFIED |",
        "    | Status | VERIFIED |",
    ] {
        let read = paged(&planted, [STATUS_ROW, rows], "DRAFT");
        assert_eq!(read, Ok(None), "{rows:?}");
    }
}

#[test]
fn a_mark_of_a_figure_above_the_header_leaves_its_status_row_compared() {
    let planted = planted();
    let page = HEADED.replace("| Status | x |", "| Status | VERIFIED |");
    let marked = format!("<!-- figures: bound -->\n{page}");
    page_refused(&planted, [HEADED, &marked], "VERIFIED", "DRAFT");
    for other in ["<!-- figure: bound -->", "<!-- figures: bound --> so"] {
        let page = format!("{other}\n{page}");
        assert_eq!(
            paged(&planted, [HEADED, &page], "DRAFT"),
            Ok(None),
            "{other}"
        );
    }
}

#[test]
fn each_status_row_of_the_header_is_compared_with_the_entry() {
    let planted = planted();
    let second = "| Status | DRAFT |\n| Status | VERIFIED |";
    page_refused(&planted, [STATUS_ROW, second], "VERIFIED", "DRAFT");
    let first = "| Status | VERIFIED |\n| Status | DRAFT |";
    page_refused(&planted, [STATUS_ROW, first], "DRAFT", "VERIFIED");
    page_refused(&planted, [STATUS_ROW, first], "VERIFIED", "DRAFT");
    let other = "| Status | x |\n| Status | VERIFIED |";
    page_refused(&planted, [STATUS_ROW, other], "VERIFIED", "DRAFT");
    let equal = "| Status | DRAFT |\n| Status | x |\n| Status | DRAFT |";
    assert_eq!(paged(&planted, [STATUS_ROW, equal], "DRAFT"), Ok(None));
}

#[test]
fn a_header_line_with_no_outer_pipe_or_with_blanks_around_it_opens_the_table() {
    let planted = planted();
    for header in [
        "| Row | Content\n| --- | --- |",
        "| Row | Content | \n| --- | --- |",
        "| Row | Content |\n| --- | --- |\t",
        "Row | Content\n--- | ---",
        " | Row | Content |\n | :-- | --: |",
        "   | Row | Content |\n   | --- | --- |",
    ] {
        let page = format!("{header}\n| Owner | x |\n| Revision | x |\n| Status | VERIFIED |");
        page_refused(&planted, [HEADED, &page], "VERIFIED", "DRAFT");
    }
    for header in [
        "| Row |\n| --- |",
        "| Row | Content |\n| --- |",
        "| Row | Content |\n| Owner | x |",
        "    | Row | Content |\n    | --- | --- |",
        "| Row | Content |\n    | --- | --- |",
    ] {
        let page = format!("{header}\n| Owner | x |\n| Revision | x |\n| Status | VERIFIED |");
        assert_eq!(
            paged(&planted, [HEADED, &page], "DRAFT"),
            Ok(None),
            "{header:?}"
        );
    }
}
