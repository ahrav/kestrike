//! These tests check the row judges against the rows of `rows_recorded.json`. Its head names the commit,
//! the interpreter, the machine, the recorder's command with its program, and each file the recorder
//! loaded with its blob. `fixtures` holds the crates' manifests, the qualified test lanes, a passing run
//! of each lane and the passing lines of the drawn cycles' rows, all at that commit. Each row of a
//! table holds an input and, under `script`, the recorded result: a value, a refusal's code and reason,
//! or the class of the exception raised. A row's `stated` names the difference between the recorded
//! result and the result of the function under test.
//!
//! The recording predates the situation names, the names on a run line and the digest rows of the
//! `fleet-scenarios` row, so the cases read each fixture lane with that row, and each run of such a
//! lane, as `head_form` writes them. A row whose verdict then differs holds the library's result under
//! `library`.

use std::fs::{DirBuilder, OpenOptions};
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::sync::LazyLock;

use super::{
    FLEET_JUDGES, custom_harnesses, fleet_reasons, judge_fleet_cycle_set, judge_fleet_cycles,
    judge_rows, libtest_lane, test_outputs,
};
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::selector::fleet_scenarios::DIGEST_CASE;
use crate::selector::fleet_scenarios::tests::head_form;
use crate::selector::{Error, TOOL_FAILURE, parse_summaries};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("rows_recorded.json")).expect("the recorded document is JSON")
});

const WORDS: &str = "the words behind unreadable input <path>: are the library s own";
const FAULT: &str = "the library returns a fault in its own words where the script raises";
const SURROGATE: &str = "the library returns a fault in its own words for a line that holds a lone surrogate, where the script reads the line";
const UNASSIGNED: &str = "the library writes a code point that Unicode 13.0 leaves unassigned as it is, where the script escapes it";
const DEPTH: &str = "the library reads a gap list nested to 1000 levels, where the script reads to the interpreter s recursion limit, which its call met below that";
const NUL: &str = "custom_harnesses passes on the refusal of read for a path with a NUL byte, where the script raises";
const TYPED: &str = "custom_harnesses reads the test table as TOML declares it, where the script s line patterns miss it";
const UNTAKEN: &str = "custom_harnesses refuses a manifest that is no TOML or whose test table Cargo takes no target from, with the manifest s path, where the script reads its lines";
const GRAMMAR: &str = "the library returns a fault for a pattern outside the matcher s grammar, where the script searches with it";
const PATTERN_SURROGATE: &str = "the library returns a fault for a pattern that holds a lone surrogate, where the script searches with it";
const STEPS: &str = "the library returns a fault for a search past the matcher s bound of steps, where the script searches without a bound";
const MEMBERS: &str = "the library returns a fault for members that are no list of strings, where the script reads the string s characters";
const NAMES: &str = "the library compares the situations line with the runs name by name, where the script compares one sum";

/// Each tuple gives the table name, total row count, and count of rows with `stated`.
const TABLES: [(&str, usize, usize); 6] = [
    ("custom_harnesses", 52, 24),
    ("libtest_lane", 29, 14),
    ("test_outputs", 114, 6),
    ("judge_fleet_cycles", 97, 4),
    ("judge_fleet_cycle_set", 120, 15),
    ("judge_rows", 127, 41),
];

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    member(value, key).unwrap_or_else(|| panic!("{key} in {value:?}"))
}

fn member<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    object(value).get(key)
}

fn object(value: &Value) -> &Object {
    let Value::Object(object) = value else {
        panic!("an object, not {value:?}");
    };
    object
}

fn array(value: &Value) -> &[Value] {
    let Value::Array(items) = value else {
        panic!("an array, not {value:?}");
    };
    items
}

fn text_of(value: &Value) -> &Text {
    let Value::String(text) = value else {
        panic!("a text, not {value:?}");
    };
    text
}

fn str_of(value: &Value) -> &str {
    text_of(value).to_str().expect("a text of scalar values")
}

fn index(value: &Value) -> usize {
    let Value::Integer(count) = value else {
        panic!("a count, not {value:?}");
    };
    count.to_string().parse().expect("a count fits in usize")
}

fn string(text: impl Into<Text>) -> Value {
    Value::String(text.into())
}

fn rows(table: &str) -> &'static [Value] {
    array(at(&RECORDED, table))
}

fn name(entry: &Value) -> &str {
    str_of(at(entry, "name"))
}

fn stated(entry: &Value) -> Option<&str> {
    member(entry, "stated").map(str_of)
}

/// The recorded lanes, each with its `fleet-scenarios` row as the head's rules read it: the recording
/// predates the situation names and the names on a run line, and [`head_form`] writes the row for both.
static LANES: LazyLock<Value> = LazyLock::new(|| {
    let scenarios = Value::String(Text::from("fleet-scenarios"));
    let mut lanes = Object::new();
    for (name, lane) in object(at(at(&RECORDED, "fixtures"), "lanes")).iter() {
        let rows = array(at(lane, "rows")).iter().map(|row| {
            if member(row, "id") == Some(&scenarios) {
                head_form(row, &[]).0
            } else {
                row.clone()
            }
        });
        let rows = Value::Array(rows.collect());
        let mut lane = object(lane).clone();
        lane.insert("rows", rows);
        lanes.insert(name.clone(), Value::Object(lane));
    }
    Value::Object(lanes)
});

fn fixture(kind: &str, key: &str) -> &'static Value {
    match kind {
        "lanes" => at(&LANES, key),
        _ => at(at(at(&RECORDED, "fixtures"), kind), key),
    }
}

/// `Top` stores each fixture manifest at `crates/<crate>/Cargo.toml` in a scratch checkout.
struct Top(Scratch);

impl Top {
    fn new() -> Self {
        let top = Self(Scratch::new("selector-rows"));
        DirBuilder::new()
            .mode(0o700)
            .create(top.path().join("crates"))
            .expect("the scratch directory takes `crates`");
        for (krate, manifest) in object(at(at(&RECORDED, "fixtures"), "manifests")).iter() {
            let krate = krate.to_str().expect("a crate name of scalar values");
            top.write(krate, text_of(manifest).as_bytes());
        }
        top
    }

    fn path(&self) -> &Path {
        &self.0.0
    }

    /// `write` creates `crates/<krate>/Cargo.toml` with `bytes`; the directory and the file are new.
    fn write(&self, krate: &str, bytes: &[u8]) {
        let place = self.path().join("crates").join(krate);
        DirBuilder::new()
            .mode(0o700)
            .create(&place)
            .expect("the crate's directory is new");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(place.join("Cargo.toml"))
            .and_then(|mut manifest| manifest.write_all(bytes))
            .expect("the manifest is written");
    }

    fn named(&self, text: &Text) -> Text {
        text.replace(
            &Text::from_os(self.path().as_os_str()),
            &Text::from("<top>"),
        )
    }
}

/// `MAX_PIECE_BYTES` bounds the encoded length of one piece; it holds a gap list of 100,000 levels.
const MAX_PIECE_BYTES: usize = 512 * 1024;

/// `piece` reads a string, or a list of strings and `[unit, times]` pairs joined in order.
fn piece(value: &Value) -> Text {
    let parts = match value {
        Value::String(_) => std::slice::from_ref(value),
        parts => array(parts),
    };
    let mut joined = Text::new();
    for part in parts {
        let (unit, times) = match part {
            Value::String(text) => (text, 1),
            repeat => {
                let [unit, times] = array(repeat) else {
                    panic!("a unit and a count, not {repeat:?}");
                };
                (text_of(unit), index(times))
            }
        };
        let size = unit.as_bytes().len() * times + joined.as_bytes().len();
        assert!(size <= MAX_PIECE_BYTES, "a piece of {size} bytes");
        for _ in 0..times {
            joined.push_text(unit);
        }
    }
    joined
}

/// `replaced_once` writes `new` in place of the first `old` of `line`, or returns `line` without one.
fn replaced_once(line: &Text, old: &Text, new: &Text) -> Text {
    let (bytes, old) = (line.as_bytes(), old.as_bytes());
    let Some(start) = bytes.windows(old.len()).position(|window| window == old) else {
        return line.clone();
    };
    let cut = |range: std::ops::Range<usize>| {
        let codes = std::str::from_utf8(&bytes[range]).map(Text::from);
        codes.unwrap_or_else(|_| panic!("an edit beside a lone surrogate of {line:?}"))
    };
    let mut out = cut(0..start);
    out.push_text(new);
    out.push_text(&cut(start + old.len()..bytes.len()));
    out
}

/// `applied` returns `lines` with the edits of `ops` made in order: `replace` writes `with` in place of
/// the first such text of every line, or of the line `at`; `drop` removes the line at its place;
/// `append` and `prepend` put lines behind and ahead. Every edit changes the lines.
fn applied(ops: &[Value], lines: &[Text]) -> Vec<Text> {
    let mut lines = lines.to_vec();
    for op in ops {
        let before = lines.clone();
        if let Some(old) = member(op, "replace") {
            let (old, new) = (piece(old), piece(at(op, "with")));
            assert!(!old.is_empty(), "the edit {op:?} replaces a text");
            let only = member(op, "at").map(index);
            for (place, line) in lines.iter_mut().enumerate() {
                if only.is_none_or(|only| only == place) {
                    *line = replaced_once(line, &old, &new);
                }
            }
        } else if let Some(place) = member(op, "drop") {
            lines.remove(index(place));
        } else if let Some(added) = member(op, "append") {
            lines.extend(array(added).iter().map(piece));
        } else if let Some(added) = member(op, "prepend") {
            let mut front: Vec<Text> = array(added).iter().map(piece).collect();
            front.extend(lines);
            lines = front;
        } else {
            panic!("no such edit {op:?}");
        }
        assert_ne!(lines, before, "the edit {op:?} changes the lines");
    }
    lines
}

/// `written` writes a result in the form a row records: the value under `key`, a refusal's code and
/// reason with `top`'s path written as `<top>`, or a fault's sentence under `fault`.
fn written(result: Result<Value, Error>, key: &str, top: Option<&Top>) -> Value {
    let mut out = Object::new();
    match result {
        Ok(value) => out.insert(key, value),
        Err(Error::Refused(refusal)) => {
            let mut refused = Object::new();
            let code =
                u64::try_from(refusal.code()).expect("a refusal's code is no negative number");
            refused.insert("code", Value::Integer(Integer::from(code)));
            let reason = top.map_or_else(
                || refusal.reason().clone(),
                |top| top.named(refusal.reason()),
            );
            refused.insert("reason", Value::String(reason));
            out.insert("refused", Value::Object(refused));
        }
        Err(Error::Fault(sentence)) => out.insert("fault", Value::String(sentence)),
    }
    Value::Object(out)
}

fn texts(lines: impl IntoIterator<Item = Text>) -> Value {
    Value::Array(lines.into_iter().map(Value::String).collect())
}

fn harnesses(entry: &Value) -> Value {
    let top = Top::new();
    if let Some(manifest) = member(entry, "manifest") {
        let bytes = match member(manifest, "hex") {
            Some(hex) => {
                let hex = str_of(hex);
                (0..hex.len())
                    .step_by(2)
                    .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("two hex digits"))
                    .collect()
            }
            None => text_of(at(manifest, "text")).as_bytes().to_vec(),
        };
        top.write("composed", &bytes);
    }
    let krate = text_of(at(entry, "crate"));
    let krate = if member(entry, "absolute").is_some() {
        Text::from_os(top.path().join(str_of(at(entry, "crate"))).as_os_str())
    } else {
        krate.clone()
    };
    let found = custom_harnesses(top.path(), &krate);
    written(found.map(texts), "returns", Some(&top))
}

fn libtest(entry: &Value) -> Value {
    let top = Top::new();
    let declared = match member(entry, "lane") {
        Some(lane) => fixture("lanes", str_of(lane)),
        None => at(entry, "declared"),
    };
    written(
        libtest_lane(top.path(), declared).map(Value::Bool),
        "returns",
        Some(&top),
    )
}

fn outputs(entry: &Value) -> Value {
    let text = match member(entry, "of") {
        Some(lane) => text_of(fixture("outputs", str_of(lane))),
        None => text_of(at(entry, "text")),
    };
    let preceding = matches!(at(entry, "preceding"), Value::Bool(true));
    let counted = member(at(entry, "script"), "counts").is_some();
    let found = test_outputs(text, preceding).map(|cases| {
        let cases = cases.into_iter().map(|(case, lines)| {
            let lines = if counted {
                Value::Integer(Integer::from(lines.len()))
            } else {
                texts(lines)
            };
            Value::Array(vec![Value::String(case), lines])
        });
        Value::Array(cases.collect())
    });
    written(found, if counted { "counts" } else { "returns" }, None)
}

fn lines_of(entry: &Value, base: &[Value]) -> Vec<Text> {
    match member(entry, "given") {
        Some(given) => array(given).iter().map(piece).collect(),
        None => {
            let base: Vec<Text> = base.iter().map(|line| text_of(line).clone()).collect();
            applied(array(at(entry, "edits")), &base)
        }
    }
}

fn cycles(entry: &Value) -> Value {
    let lines = lines_of(entry, array(fixture("lines", "fleet-cycles")));
    written(judge_fleet_cycles(&lines).map(texts), "reasons", None)
}

fn cycle_set(entry: &Value) -> Value {
    let row = at(entry, "row");
    let base = match row {
        Value::Object(row) => match row.get("id") {
            Some(Value::String(id)) => id
                .to_str()
                .and_then(|id| member(at(at(&RECORDED, "fixtures"), "lines"), id)),
            _ => None,
        },
        _ => None,
    };
    let lines = lines_of(entry, base.map_or(&[][..], array));
    written(
        judge_fleet_cycle_set(row, &lines).map(texts),
        "reasons",
        None,
    )
}

fn changed(members: &Object, edit: &Value) -> Object {
    let dropped = member(edit, "without").map_or(&[][..], array);
    let mut kept = Object::new();
    for (key, value) in members.iter() {
        if !dropped.iter().any(|name| text_of(name) == key) {
            kept.insert(key.clone(), value.clone());
        }
    }
    if let Some(set) = member(edit, "set") {
        for (key, value) in object(set).iter() {
            kept.insert(key.clone(), value.clone());
        }
    }
    assert_ne!(kept, *members, "the edit {edit:?} changes its members");
    kept
}

/// `declared_of` returns a row's lane: its `whole` value, or the fixture lane `lane`, whose members
/// `edit` can change. When `edit.row` is present, `edit` changes only the row whose `id` matches
/// `edit.row`.
fn declared_of(declared: &Value) -> Value {
    if let Some(whole) = member(declared, "whole") {
        return whole.clone();
    }
    let lane = fixture("lanes", str_of(at(declared, "lane")));
    let Some(edit) = member(declared, "edit") else {
        return lane.clone();
    };
    let Some(id) = member(edit, "row") else {
        return Value::Object(changed(object(lane), edit));
    };
    let mut found = 0;
    let rows = array(at(lane, "rows")).iter().map(|row| {
        if at(row, "id") == id {
            found += 1;
            Value::Object(changed(object(row), edit))
        } else {
            row.clone()
        }
    });
    let rows = Value::Array(rows.collect());
    assert_eq!(found, 1, "the lane holds the row {id:?} once");
    let mut lane = object(lane).clone();
    lane.insert("rows", rows);
    Value::Object(lane)
}

/// `run_of` returns a row's run: its text, or the passing run `of` a fixture lane rebuilt from
/// `segments`, each a `[low, high]` range of that run's lines or a line of its own.
fn run_of(text: &Value) -> Text {
    if let Value::String(text) = text {
        return text.clone();
    }
    let base = str_of(fixture("outputs", str_of(at(text, "of"))));
    let base: Vec<&str> = base.split('\n').collect();
    let mut lines: Vec<&str> = Vec::new();
    for segment in array(at(text, "segments")) {
        match segment {
            Value::String(_) => lines.push(str_of(segment)),
            range => {
                let [low, high] = array(range) else {
                    panic!("a range of lines, not {range:?}");
                };
                lines.extend(&base[index(low)..index(high)]);
            }
        }
    }
    Text::from(lines.join("\n"))
}

/// `digested` is the run `text` of `lane` as the head's rules read the lane's `fleet-scenarios` row:
/// with the lines that [`head_form`] writes for the sweep, the digest rows under each fresh process's
/// label ahead of the digests line among them, and with the digest case's rows ahead of each outcome
/// line of that case, where the lane's custom harness prints a case's lines. The text of a lane without
/// that row, and a text that holds a lone surrogate, stay as they are.
fn digested(lane: &Value, text: Text) -> Text {
    let scenarios = Value::String(Text::from("fleet-scenarios"));
    let row = match lane {
        Value::Object(lane) => match lane.get("rows") {
            Some(Value::Array(rows)) => rows
                .iter()
                .find(|row| matches!(row, Value::Object(row) if row.get("id") == Some(&scenarios))),
            _ => None,
        },
        _ => None,
    };
    let (Some(row), Some(run)) = (row, text.to_str()) else {
        return text;
    };
    let lines: Vec<Text> = run.split('\n').map(Text::from).collect();
    let (_, swept, own) = head_form(row, &lines);
    let outcome = Text::from(format!("test {DIGEST_CASE} ... "));
    let mut written = Vec::with_capacity(swept.len() + own.len());
    for line in swept {
        if line.starts_with(&outcome) {
            written.extend(own.iter().cloned());
        }
        written.push(line);
    }
    Text::join("\n", &written)
}

fn judged(entry: &Value) -> Value {
    let top = Top::new();
    let declared = declared_of(at(entry, "declared"));
    let text = digested(&declared, run_of(at(entry, "text")));
    let summaries = match member(entry, "summaries") {
        Some(run) => parse_summaries(text_of(run)),
        None => parse_summaries(&text),
    };
    let summaries = summaries.unwrap_or_else(|error| panic!("{}: {error}", name(entry)));
    let found = judge_rows(top.path(), &declared, &text, &summaries);
    written(found.map(Value::Array), "verdicts", Some(&top))
}

fn found(table: &str, entry: &Value) -> Value {
    match table {
        "custom_harnesses" => harnesses(entry),
        "libtest_lane" => libtest(entry),
        "test_outputs" => outputs(entry),
        "judge_fleet_cycles" => cycles(entry),
        "judge_fleet_cycle_set" => cycle_set(entry),
        "judge_rows" => judged(entry),
        other => panic!("no table {other}"),
    }
}

/// `compared` asserts, for each row of `table` without `stated`, that the function under test gives
/// the recorded result, and returns the count of rows compared.
fn compared(table: &str) -> usize {
    let mut compared = 0;
    for entry in rows(table).iter().filter(|entry| stated(entry).is_none()) {
        assert_eq!(
            found(table, entry),
            *at(entry, "script"),
            "the row {} of {table}",
            name(entry)
        );
        compared += 1;
    }
    compared
}

fn row(table: &str, wanted: &str) -> &'static Value {
    rows(table)
        .iter()
        .find(|entry| name(entry) == wanted)
        .unwrap_or_else(|| panic!("the recorded document holds the row {wanted} of {table}"))
}

fn fault_of(table: &str, entry: &Value) -> Text {
    let found = found(table, entry);
    match member(&found, "fault") {
        Some(sentence) => text_of(sentence).clone(),
        None => panic!("the row {} of {table} gives {found:?}", name(entry)),
    }
}

#[test]
fn each_table_holds_its_rows_under_names_of_their_own_with_one_recorded_result() {
    for (table, count, differing) in TABLES {
        let mut names: Vec<&str> = rows(table).iter().map(name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "{table}");
        assert_eq!(rows(table).len(), count, "{table}");
        let with_stated = rows(table).iter().filter(|entry| stated(entry).is_some());
        assert_eq!(with_stated.count(), differing, "{table}");
        for entry in rows(table) {
            let script = object(at(entry, "script"));
            assert_eq!(script.len(), 1, "the row {} of {table}", name(entry));
            let raised = script.get("raised").is_some();
            assert!(
                !raised || stated(entry).is_some(),
                "the row {}",
                name(entry)
            );
        }
    }
}

#[test]
fn custom_harnesses_names_the_test_tables_that_declare_harness_false() {
    assert_eq!(compared("custom_harnesses"), 52 - 24);
    let committed = at(
        row("custom_harnesses", "the committed manifest of kestrike"),
        "script",
    );
    assert_eq!(*at(committed, "returns"), texts([Text::from("sim_worker")]));
}

/// The lanes of the worker's target take a case's lines from ahead of its outcome line, so the
/// manifest of the checkout keeps that target among the custom harnesses.
#[test]
fn the_checkout_s_manifest_declares_the_worker_s_target_a_custom_harness() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = custom_harnesses(&top, &Text::from("kestrike")).expect("the manifest reads");
    assert!(found.contains(&Text::from("sim_worker")), "{found:?}");
    assert!(!found.contains(&Text::from("kestrike")), "{found:?}");
    let custom = [
        ("campaign-supervisor", &["custody", "sim_launch"][..]),
        ("kestrike", &["sim_worker"][..]),
        ("sim-host", &["host"][..]),
    ];
    let mut crates = 0;
    for entry in std::fs::read_dir(top.join("crates")).expect("the crates list") {
        let entry = entry.expect("the crates list");
        if !entry.path().join("Cargo.toml").is_file() {
            continue;
        }
        let krate = entry.file_name();
        let krate = krate.to_str().expect("a crate name of scalar values");
        let found = custom_harnesses(&top, &Text::from(krate)).expect("the manifest reads");
        let declared = custom.iter().find(|(name, _)| *name == krate);
        let declared = declared.map_or(&[][..], |(_, targets)| *targets);
        let named: Vec<Text> = declared.iter().map(|target| Text::from(*target)).collect();
        assert_eq!(found.into_iter().collect::<Vec<Text>>(), named, "{krate}");
        crates += 1;
    }
    assert!(crates > custom.len(), "{crates} crates");
}

fn composed(manifest: &[u8]) -> (Top, Result<Vec<Text>, Error>) {
    let top = Top::new();
    top.write("composed", manifest);
    let found = custom_harnesses(top.path(), &Text::from("composed"));
    (top, found.map(|names| names.into_iter().collect()))
}

#[test]
fn a_custom_harness_is_a_test_table_of_the_parsed_manifest_and_no_line_of_a_string() {
    let named = |manifest: &str| composed(manifest.as_bytes()).1.expect("the manifest reads");
    let table = "[[test]]\nname = \"a\"\nharness = false\n";
    for quote in ["\"\"\"", "'''"] {
        let quoted = format!("[package]\nname = \"p\"\ndescription = {quote}\n{table}{quote}\n");
        assert_eq!(named(&quoted), Vec::<Text>::new(), "{quoted}");
        let beside = format!("{quoted}\n[[test]]\nname = \"b\"\nharness = false # its own\n");
        assert_eq!(named(&beside), [Text::from("b")], "{beside}");
    }
    assert_eq!(named(table), [Text::from("a")]);
    let inline = "test = [{ name = \"a\", harness = false }, { name = \"b\" }]\n";
    assert_eq!(named(inline), [Text::from("a")]);
    let returned = table.replace('\n', "\r\n");
    assert_eq!(named(&returned), [Text::from("a")]);
    let refused = [
        ("test = 5\n", "test is no array of tables"),
        ("test = [5]\n", "test is no array of tables"),
        ("[test]\nname = \"a\"\n", "test is no array of tables"),
        (
            "[[test]]\nname = 5\nharness = false\n",
            "a [[test]] table holds no name that is a string",
        ),
        (
            "[[test]]\nharness = false\n",
            "a [[test]] table holds no name that is a string",
        ),
        (
            "[[test]]\nname = \"a\"\nharness = \"false\"\n",
            "the [[test]] table a holds a harness that is no boolean",
        ),
        (
            "[[test]]\nname = \"a\"\rharness = false\n",
            "line 2: a carriage return with no line feed behind it",
        ),
        ("[[test]\nname = \"a\"\n", ""),
    ];
    for (manifest, words) in refused {
        let (top, found) = composed(manifest.as_bytes());
        let Err(Error::Refused(refusal)) = found else {
            panic!("{manifest:?} gives {found:?}");
        };
        assert_eq!(refusal.code(), TOOL_FAILURE, "{manifest:?}");
        let reason = top.named(refusal.reason());
        let reason = reason.to_str().expect("a reason of scalar values");
        let start = "unreadable input <top>/crates/composed/Cargo.toml: ";
        let rest = reason.strip_prefix(start);
        let rest = rest.unwrap_or_else(|| panic!("{manifest:?}: {reason}"));
        assert!(!rest.is_empty(), "{manifest:?}");
        assert!(words.is_empty() || rest == words, "{manifest:?}: {rest}");
    }
}

#[test]
fn libtest_lane_is_false_for_a_target_among_its_crate_s_custom_harnesses() {
    assert_eq!(compared("libtest_lane"), 29 - 14);
    let returns = |wanted: &str| at(at(row("libtest_lane", wanted), "script"), "returns");
    assert_eq!(*returns("the worker s target"), Value::Bool(false));
    assert_eq!(*returns("the library s target"), Value::Bool(true));
    assert_eq!(*returns("the committed lane long-run"), Value::Bool(false));
    assert_eq!(
        *returns("the committed lane search-nightly"),
        Value::Bool(true)
    );
}

#[test]
fn a_lane_s_target_and_a_hyphenated_custom_harness_match_by_the_executable_key() {
    let top = Top::new();
    let tables = "[[test]]\nname = \"pro-be\"\nharness = false\n\n[[test]]\nname = \"plain\"\n";
    top.write(
        "composed",
        format!("[package]\nname = \"composed\"\n\n{tables}").as_bytes(),
    );
    let libtest = |target: &str| {
        let lane = format!(r#"{{"crate": "composed", "target": "{target}"}}"#);
        let lane = json::parse(&lane).expect("the lane is JSON");
        libtest_lane(top.path(), &lane).expect("the manifest reads")
    };
    for (target, expected) in [
        ("pro-be", false),
        ("pro_be", false),
        ("plain", true),
        ("probe", true),
        ("pro", true),
    ] {
        assert_eq!(libtest(target), expected, "{target}");
    }
    let custom = custom_harnesses(top.path(), &Text::from("composed")).expect("the manifest reads");
    assert_eq!(
        custom.into_iter().collect::<Vec<Text>>(),
        [Text::from("pro-be")]
    );
}

#[test]
fn test_outputs_gives_each_case_the_lines_its_start_and_outcome_frame() {
    assert_eq!(compared("test_outputs"), 114 - 6);
    let framed = row(
        "test_outputs",
        "a case that ends at its last lone outcome, without them",
    );
    let lines = texts([Text::from("a")]);
    let cases = Value::Array(vec![Value::Array(vec![string("t"), lines])]);
    assert_eq!(*at(at(framed, "script"), "returns"), cases);
}

#[test]
fn an_outcome_line_takes_the_lines_ahead_of_it_only_when_preceding() {
    let case = |lines: &[&str]| {
        let lines = texts(lines.iter().map(|line| Text::from(*line)));
        Value::Array(vec![Value::Array(vec![string("t"), lines])])
    };
    let with = row(
        "test_outputs",
        "an outcome behind two lines, with the lines ahead of an outcome",
    );
    let without = row("test_outputs", "an outcome behind two lines, without them");
    assert_eq!(at(with, "text"), at(without, "text"));
    assert_eq!(*at(with, "preceding"), Value::Bool(true));
    assert_eq!(*at(without, "preceding"), Value::Bool(false));
    for (entry, lines) in [(with, case(&["a", "b"])), (without, case(&[]))] {
        assert_eq!(*at(at(entry, "script"), "returns"), lines);
        assert_eq!(found("test_outputs", entry), *at(entry, "script"));
    }
}

#[test]
fn judge_fleet_cycles_gives_the_recorded_reasons_in_their_order() {
    assert_eq!(compared("judge_fleet_cycles"), 97 - 4);
    let reasons = |wanted: &str| {
        array(at(
            at(row("judge_fleet_cycles", wanted), "script"),
            "reasons",
        ))
    };
    assert!(reasons("the passing lines").is_empty());
    assert_eq!(
        reasons("a run count that disagrees with its lines").len(),
        3
    );
}

#[test]
fn judge_fleet_cycle_set_gives_the_recorded_reasons_of_each_set() {
    assert_eq!(compared("judge_fleet_cycle_set"), 120 - 15);
    for set in &FLEET_JUDGES[2..] {
        let passing = row(
            "judge_fleet_cycle_set",
            &format!("{set}: the passing lines"),
        );
        assert!(
            array(at(at(passing, "script"), "reasons")).is_empty(),
            "{set}"
        );
    }
}

#[test]
fn judge_rows_gives_each_row_its_recorded_verdict() {
    assert_eq!(compared("judge_rows"), 127 - 41);
    for lane in object(at(at(&RECORDED, "fixtures"), "lanes"))
        .iter()
        .map(|(lane, _)| lane)
    {
        let passing = row("judge_rows", &format!("the passing run of {lane}"));
        let verdicts = array(at(at(passing, "script"), "verdicts"));
        let rows = array(at(
            fixture("lanes", lane.to_str().expect("a lane's name")),
            "rows",
        ));
        assert_eq!(verdicts.len(), rows.len(), "{lane}");
        for verdict in verdicts {
            assert_eq!(*at(verdict, "credited"), Value::Bool(true), "{verdict:?}");
        }
    }
}

/// `unescaped` replaces each literal `\u0378` in string values with U+0378 and preserves object keys.
fn unescaped(value: &Value) -> Value {
    match value {
        Value::String(text) => {
            Value::String(text.replace(&Text::from(r"\u0378"), &Text::from("\u{378}")))
        }
        Value::Array(items) => Value::Array(items.iter().map(unescaped).collect()),
        Value::Object(members) => {
            let mut out = Object::new();
            for (key, member) in members.iter() {
                out.insert(key.clone(), unescaped(member));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

/// The case identifies each difference by its `stated` value. `WORDS` checks the refusal code and
/// reason prefix; `NUL` checks for a `TOOL_FAILURE` refusal when the recorder raised `ValueError`.
/// `UNASSIGNED` compares against `unescaped(script)`. `DEPTH` checks that the last reason ends with
/// `lists gaps ` followed by 1,000 opening and 1,000 closing brackets where the recorder printed
/// `None`. `FAULT` checks that the recorder raised an exception and accepts any fault text.
/// `TYPED` checks that the recorder returned an empty list and `custom_harnesses` returns only
/// `a`. `UNTAKEN` checks for a `TOOL_FAILURE` refusal that names the composed manifest when the
/// recorder returned a list.
#[test]
fn each_stated_row_differs_from_its_recorded_result_as_it_states() {
    let mut seen = 0;
    for (table, _, differing) in TABLES {
        for entry in rows(table).iter().filter(|entry| stated(entry).is_some()) {
            let (script, found) = (at(entry, "script"), found(table, entry));
            let place = format!("the row {} of {table}", name(entry));
            let fault = |words: &str| {
                let sentence = fault_of(table, entry);
                assert!(sentence.contains(&Text::from(words)), "{place}: {sentence}");
            };
            match stated(entry).expect("a row with `stated`") {
                WORDS => {
                    let reason = text_of(at(at(script, "refused"), "reason"));
                    let cut = reason.partition(b':').0;
                    let mut start = cut.clone();
                    start.push_str(": ");
                    assert!(
                        cut.starts_with(&Text::from("unreadable input <top>/")),
                        "{place}"
                    );
                    let ours = at(&found, "refused");
                    assert_eq!(
                        at(ours, "code"),
                        at(at(script, "refused"), "code"),
                        "{place}"
                    );
                    assert_eq!(index(at(ours, "code")), TOOL_FAILURE as usize, "{place}");
                    assert!(
                        text_of(at(ours, "reason")).starts_with(&start),
                        "{place}: {ours:?}"
                    );
                }
                FAULT => {
                    assert!(member(script, "raised").is_some(), "{place}");
                    fault("");
                }
                NUL => {
                    assert_eq!(str_of(at(script, "raised")), "ValueError", "{place}");
                    let code = index(at(at(&found, "refused"), "code"));
                    assert_eq!(code, TOOL_FAILURE as usize, "{place}");
                }
                TYPED => {
                    assert_eq!(*at(script, "returns"), texts([]), "{place}");
                    let named = texts([Text::from("a")]);
                    assert_eq!(*at(&found, "returns"), named, "{place}");
                }
                UNTAKEN => {
                    assert!(member(script, "returns").is_some(), "{place}");
                    let ours = at(&found, "refused");
                    assert_eq!(index(at(ours, "code")), TOOL_FAILURE as usize, "{place}");
                    let start = "unreadable input <top>/crates/composed/Cargo.toml: ";
                    assert!(
                        text_of(at(ours, "reason")).starts_with(&Text::from(start)),
                        "{place}: {ours:?}"
                    );
                }
                SURROGATE | PATTERN_SURROGATE => {
                    assert!(member(script, "raised").is_none(), "{place}");
                    fault("it holds a lone surrogate");
                }
                UNASSIGNED => assert_eq!(found, unescaped(script), "{place}"),
                DEPTH => {
                    let last = |value: &'_ Value| -> Text {
                        text_of(array(at(value, "reasons")).last().expect("a reason")).clone()
                    };
                    assert!(
                        last(script).ends_with(&Text::from("lists gaps None")),
                        "{place}"
                    );
                    let list = format!("lists gaps {}{}", "[".repeat(1000), "]".repeat(1000));
                    assert!(last(&found).ends_with(&Text::from(list)), "{place}");
                }
                GRAMMAR => fault("the pattern holds "),
                STEPS => fault("the search took more than "),
                MEMBERS => fault("members are no list"),
                NAMES => {
                    let library = at(entry, "library");
                    assert_ne!(library, script, "{place}");
                    assert_eq!(found, *library, "{place}");
                }
                other => panic!("{place} states {other}"),
            }
            seen += 1;
        }
        assert!(differing > 0, "{table}");
    }
    assert_eq!(
        seen,
        TABLES
            .iter()
            .map(|(_, _, differing)| differing)
            .sum::<usize>()
    );
}

/// A row with no line reads no pattern, so a text outside the matcher's grammar is reported
/// unmatched there and is a fault once the row has a line.
#[test]
fn a_pattern_is_compiled_only_for_a_row_that_has_a_line() {
    let without = row(
        "judge_rows",
        "a row with no line and a pattern outside the matcher s grammar",
    );
    let with = row(
        "judge_rows",
        "a row with a line and a pattern outside the matcher s grammar",
    );
    assert_eq!(at(without, "declared"), at(with, "declared"));
    assert_ne!(at(without, "text"), at(with, "text"));
    let verdicts = array(at(at(without, "script"), "verdicts"));
    let reasons = texts([Text::from("missing witness 'a{1,2}'")]);
    assert_eq!(*at(&verdicts[0], "reasons"), reasons);
    assert_eq!(found("judge_rows", without), *at(without, "script"));
    let sentence = fault_of("judge_rows", with);
    assert!(sentence.contains(&Text::from("'a{1,2}'")), "{sentence}");
}

#[test]
fn each_id_of_fleet_judges_has_a_judge_and_another_id_has_none() {
    let row = Value::Object(Object::new());
    for id in FLEET_JUDGES {
        assert!(fleet_reasons(id, &row, &[], &[], &[]).is_some(), "{id}");
    }
    for id in ["warm-cycles", "fleet-roots", "fleet-cycles-", ""] {
        assert!(fleet_reasons(id, &row, &[], &[], &[]).is_none(), "{id}");
    }
    let delay = fixture("lines", "fleet-cycles-delay");
    let lines: Vec<&Text> = array(delay).iter().map(text_of).collect();
    let mut row = Object::new();
    row.insert("id", string("fleet-cycles-delay"));
    let judged = fleet_reasons(
        "fleet-cycles-delay",
        &Value::Object(row),
        &lines[1..],
        &[],
        &[],
    );
    let reason = "the closing line names 4 runs and totals [4, 160, 480], the root lines 3 and [3, 120, 360]";
    assert_eq!(judged, Some(Ok(vec![Text::from(reason)])));
}

/// The fleet's case `the_cycle_set_judge_reads_the_fleets_delay_and_round_counts` asserts its own four
/// constants against the fleet's values; this case holds each of those constants to its namesake of the
/// cycle-set judge, so the two crates' counts agree.
#[test]
fn the_fleet_case_s_four_constants_are_the_cycle_set_judge_s() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike/src/net/takeover_history_tests/fleet/tests.rs");
    let text = std::fs::read_to_string(&path).expect("the fleet's cases read");
    for (name, judge) in [
        ("FLEET_LINK_ROUNDS", super::FLEET_LINK_ROUNDS),
        ("FLEET_CYCLE_ROUNDS", super::FLEET_CYCLE_ROUNDS),
        ("FLEET_CYCLE_ZONES", super::FLEET_CYCLE_ZONES),
        ("FLEET_CYCLE_RECONCILERS", super::FLEET_CYCLE_RECONCILERS),
    ] {
        let prefix = format!("const {name}: u64 = ");
        let lines: Vec<&str> = text
            .lines()
            .filter_map(|line| line.strip_prefix(&prefix))
            .collect();
        assert_eq!(lines.len(), 1, "{name} stands once");
        let value: u64 = lines[0]
            .strip_suffix(';')
            .and_then(|value| value.parse().ok())
            .unwrap_or_else(|| panic!("{name} holds a count"));
        assert_eq!(value, judge, "{name}");
    }
}

/// The judge's count of the hosts of a zone that own a shard at boot is the large layout's: the
/// distinct owners of the table that the fleet's topology places once in each zone, each row of which
/// names a shard's owner and its standby among the zone's hosts.
#[test]
fn the_judge_s_owners_of_a_zone_are_the_owners_the_large_layout_places() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike/src/net/takeover_history_tests/fleet/topology.rs");
    let text = std::fs::read_to_string(&path).expect("the fleet's topology reads");
    let opening = "    pub(crate) const LARGE: [(usize, usize); 8] = [\n";
    let (_, table) = text.split_once(opening).expect("the large layout's table");
    let (table, _) = table.split_once("    ];\n").expect("the table's end");
    let owner = |row: &str| -> u64 {
        let placed = row
            .trim()
            .strip_prefix('(')
            .and_then(|row| row.split_once(", "));
        let (owner, _) = placed.unwrap_or_else(|| panic!("{row} names an owner and a standby"));
        owner.parse().expect("an owner's number")
    };
    let owners: std::collections::BTreeSet<u64> = table.lines().map(owner).collect();
    assert_eq!(table.lines().count(), 8);
    assert_eq!(owners.len() as u64, super::FLEET_CYCLE_OWNERS);
}

/// The composed line of eight runs of sixteen rounds with every kind above zero, worked by hand: the
/// five kinds that hand a host's shards to their standbys at 48 together, `zone-loss`,
/// `volume-loss-released` and `control-plane-outage` inside the bounds of one, one and two a run,
/// seven kinds the draw leaves unbounded at 2 each, and `host-restart` with the other 49 of the 128
/// rounds.
const COMPOSED: [(&str, u32); 16] = [
    ("host-restart", 49),
    ("host-loss", 10),
    ("host-pause", 10),
    ("host-isolation", 10),
    ("device-stall", 9),
    ("reconciler-store-outage", 2),
    ("reconciler-store-latency", 2),
    ("duty-store-outage", 2),
    ("duty-store-latency", 2),
    ("control-plane-outage", 8),
    ("zone-loss", 8),
    ("host-restart-unknown-reply", 9),
    ("reconciler-crash", 2),
    ("link-drop", 2),
    ("volume-impaired", 2),
    ("volume-loss-released", 1),
];

/// The verdict of the `fleet-cycles` row on the recorded passing run of the long-run lane with its
/// composed line replaced by [`COMPOSED`], in which `raised` counts one round more and `host-restart`
/// one fewer, so the sum stands: whether the row is credited, and its reasons.
fn composed_verdict(raised: Option<&str>) -> (bool, Vec<String>) {
    let top = Top::new();
    let cycles = string("fleet-cycles");
    let rows = array(at(fixture("lanes", "long-run"), "rows")).iter();
    let rows: Vec<Value> = rows
        .filter(|row| *at(row, "id") == cycles)
        .cloned()
        .collect();
    assert_eq!(rows.len(), 1);
    let mut lane = object(fixture("lanes", "long-run")).clone();
    lane.insert("rows", Value::Array(rows));
    let items = COMPOSED.map(|(name, count)| match raised {
        Some(_) if name == "host-restart" => format!("{name} {}", count - 1),
        Some(raised) if name == raised => format!("{name} {}", count + 1),
        _ => format!("{name} {count}"),
    });
    let composed = format!("fleet: cycles composed: {}", items.join(", "));
    let run = str_of(fixture("outputs", "long-run"));
    let lines = run.split('\n').map(|line| match line {
        line if line.starts_with("fleet: cycles composed: ") => composed.as_str(),
        line => line,
    });
    let text = Text::from(lines.collect::<Vec<_>>().join("\n"));
    assert_ne!(text, *text_of(fixture("outputs", "long-run")));
    let summaries = parse_summaries(&text).expect("the run's summaries read");
    let verdicts = judge_rows(top.path(), &Value::Object(lane), &text, &summaries);
    let verdicts = verdicts.expect("the row is judged");
    let [verdict] = verdicts.as_slice() else {
        panic!("one verdict, not {verdicts:?}");
    };
    let reasons = array(at(verdict, "reasons")).iter();
    (
        *at(verdict, "credited") == Value::Bool(true),
        reasons.map(|reason| str_of(reason).to_owned()).collect(),
    )
}

/// A round of a host's loss, pause or isolation, of a device stall and of a restart whose bump reply
/// is unknown hands every shard of one host, the round's target, to its standbys, and the draw makes
/// the target of such a round the target of no later one; a standby that received shards may receive
/// again. Three hosts of a zone own shards at boot, so a run draws at
/// most six such rounds in its two zones, and the lane's eight runs 48. A composed line that counts
/// 48 rounds of those five kinds together is credited. One that counts 49, with one round moved to
/// any of the five from a kind the draw leaves unbounded, is refused, though its sum stands and
/// every kind is above zero.
#[test]
fn the_composed_kinds_that_take_a_host_s_shards_count_at_most_six_rounds_a_run_together() {
    assert_eq!(composed_verdict(None), (true, Vec::new()));
    let kinds = [
        "host-loss",
        "host-pause",
        "host-isolation",
        "device-stall",
        "host-restart-unknown-reply",
    ];
    let above = kinds.map(|kind| composed_verdict(Some(kind)));
    let reason = "the composed kinds ['host-loss', 'host-pause', 'host-isolation', 'device-stall', 'host-restart-unknown-reply'] count 49 rounds together, more than the 48 that 8 runs draw at most";
    assert_eq!(above, kinds.map(|_| (false, vec![reason.to_owned()])));
}

/// The verdict of a row of the two tests `one` and `two` with the witness `^w [0-9]$` and `printed`,
/// on a run of the worker's harness in which `one` prints `first` and `two` prints `second`: the
/// row's reasons, or the fault's sentence.
fn printed_verdict(printed: &str, first: &[&str], second: &[&str]) -> Result<Vec<String>, String> {
    let members = format!(r#""witnesses": ["^w [0-9]$"], "printed": {printed}"#);
    members_verdict(&members, first, second)
}

/// The verdict of a row of the two tests `one` and `two` that holds `members` beside its id, its kind
/// and its tests, on a run of the worker's harness in which `one` prints `first` and `two` prints
/// `second`, each line as it is given: the row's reasons, or the fault's sentence.
fn members_verdict(members: &str, first: &[&str], second: &[&str]) -> Result<Vec<String>, String> {
    let top = Top::new();
    let lane = format!(
        r#"{{"crate": "kestrike", "target": "sim_worker", "rows": [{{"id": "row", "kind": "campaign",
            "tests": ["one", "two"], {members}}}]}}"#
    );
    let lane = json::parse(&lane).expect("the lane is JSON");
    let mut run =
        "     Running src/worker.rs (target/debug/deps/sim_worker-0123abcd)\n\nrunning 2 tests\n"
            .to_owned();
    for (test, lines) in [("one", first), ("two", second)] {
        run.extend(lines.iter().map(|line| format!("{line}\n")));
        run.push_str(&format!("test {test} ... ok\n"));
    }
    run.push_str("\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n");
    let text = Text::from(run);
    let summaries = parse_summaries(&text).expect("the run's summaries read");
    match judge_rows(top.path(), &lane, &text, &summaries) {
        Ok(verdicts) => {
            let reasons = array(at(&verdicts[0], "reasons")).iter();
            Ok(reasons.map(|reason| str_of(reason).to_owned()).collect())
        }
        Err(Error::Fault(sentence)) => Err(sentence.to_string()),
        Err(other) => panic!("a fault or a verdict, not {other:?}"),
    }
}

/// `printed` gives a line to the test whose patterns match it. A line in the output of a test of the
/// row that a pattern of another test matches, and none of its own, is refused with the count of such
/// lines, beside what the rules of every row give: the witness still finds its one line in the
/// joined lines. A line that a pattern of its own test matches counts for that test, whatever other
/// test's pattern matches it as well, and a line no pattern matches gives no reason.
#[test]
fn a_line_counts_for_the_test_whose_printed_patterns_match_it() {
    let owned = r#"{"two": ["^w [0-9]$", "^note "]}"#;
    let credited = Ok(Vec::new());
    assert_eq!(printed_verdict(owned, &[], &["w 1"]), credited);
    assert_eq!(
        printed_verdict(owned, &["aside"], &["w 1", "note"]),
        credited
    );
    let moved = |count: usize| format!("one prints {count} lines that two prints");
    assert_eq!(printed_verdict(owned, &["w 1"], &[]), Ok(vec![moved(1)]));
    assert_eq!(
        printed_verdict(owned, &["w 1", "note a"], &["note b"]),
        Ok(vec![moved(2)])
    );
    assert_eq!(
        printed_verdict(owned, &["w 1"], &["w 2"]),
        Ok(vec!["repeated witness '^w [0-9]$'".to_owned(), moved(1)])
    );
    let shared = r#"{"one": ["^w 1$"], "two": ["^w [0-9]$"]}"#;
    assert_eq!(printed_verdict(shared, &["w 1"], &[]), credited);
    assert_eq!(printed_verdict(shared, &[], &["w 1"]), credited);
    assert_eq!(printed_verdict(shared, &["w 2"], &[]), Ok(vec![moved(1)]));
    let absent = r#"{"three": ["^w [0-9]$"]}"#;
    assert_eq!(
        printed_verdict(absent, &[], &["w 1"]),
        Ok(vec!["two prints 1 lines that three prints".to_owned()])
    );
}

/// The judge reads `printed` once a test of the row holds a line, as it reads a witness, and faults
/// on a member that is no object, on a test's patterns that are no list and on a pattern that it
/// cannot search with. A run whose tests print no line reads none of it.
#[test]
fn a_printed_member_the_judge_cannot_read_is_a_fault_once_the_row_holds_a_line() {
    let cannot = "the judge cannot";
    for (printed, sentence) in [
        (
            "[]",
            format!("{cannot} read `printed` of the row: it is of type list"),
        ),
        (
            r#"{"one": "^w"}"#,
            format!(
                "{cannot} read the patterns of a test in `printed` of the row: it is of type str"
            ),
        ),
        (
            r#"{"one": [7]}"#,
            format!("{cannot} search with the pattern 7: it is of type int"),
        ),
    ] {
        assert_eq!(
            printed_verdict(printed, &[], &["w 1"]),
            Err(sentence),
            "{printed}"
        );
        assert_eq!(
            printed_verdict(printed, &[], &[]),
            Ok(vec!["missing witness '^w [0-9]$'".to_owned()]),
            "{printed}"
        );
    }
    let refused = printed_verdict(r#"{"one": ["^(w"]}"#, &[], &["w 1"]).expect_err("a fault");
    assert!(
        refused.starts_with("the judge cannot search with the pattern '^(w': "),
        "{refused}"
    );
}

/// The bound, the witnesses, the member expression and the patterns of `printed` search each line,
/// whatever the line starts with. The lines below start as a digest row of the fleet's
/// scenarios does, with the process prefix or with none, and belong to a row no fleet judge reads. A
/// line of its own that the run holds with a blank behind it or ahead of it meets an anchored pattern
/// as the plain line does: alone it is the one line the rule asks, and beside the plain line it is a
/// second.
#[test]
fn a_blank_at_either_end_of_a_line_reaches_no_pattern_of_a_row() {
    const PLAIN: &str = "fleet: process ready";
    const BEHIND: &str = "fleet: process ready ";
    const AHEAD: &str = "  fleet: process ready";
    let text = Text::from(format!("{BEHIND}\n{AHEAD}\ntest one ... ok\n"));
    let outputs = test_outputs(&text, true).expect("the run reads");
    let stripped = vec![Text::from(PLAIN), Text::from(PLAIN)];
    assert_eq!(outputs, [(Text::from("one"), stripped)]);
    let credited = Ok(Vec::new());
    let reason = |words: &str| Ok(vec![words.to_owned()]);
    let witness = r#""witnesses": ["^fleet: process ready$"]"#;
    assert_eq!(members_verdict(witness, &[BEHIND], &[]), credited);
    assert_eq!(members_verdict(witness, &[AHEAD], &[]), credited);
    assert_eq!(
        members_verdict(witness, &[PLAIN, BEHIND], &[]),
        reason("repeated witness '^fleet: process ready$'")
    );
    let unlabelled = r#""witnesses": ["^fleet: scenario-digest ready$"]"#;
    let row = "fleet: scenario-digest ready";
    assert_eq!(
        members_verdict(unlabelled, &[&format!("{row} ")], &[]),
        credited
    );
    assert_eq!(
        members_verdict(unlabelled, &[row, &format!(" {row}")], &[]),
        reason("repeated witness '^fleet: scenario-digest ready$'")
    );
    let bound = r#""bound": "^fleet: process [a-z]+$""#;
    assert_eq!(members_verdict(bound, &[BEHIND], &[]), credited);
    assert_eq!(
        members_verdict(bound, &[PLAIN, BEHIND], &[]),
        reason("bound incomplete: 2 lines match '^fleet: process [a-z]+$'")
    );
    let member = r#""member": "^fleet: process ([a-z]+)$", "members": ["ready"]"#;
    assert_eq!(members_verdict(member, &[BEHIND], &[]), credited);
    assert_eq!(
        members_verdict(member, &[PLAIN, BEHIND], &[]),
        reason("repeated members ['ready']")
    );
    let printed = r#""printed": {"two": ["^fleet: process ready$"]}"#;
    assert_eq!(members_verdict(printed, &[], &[BEHIND]), credited);
    assert_eq!(
        members_verdict(printed, &[BEHIND], &[]),
        reason("one prints 1 lines that two prints")
    );
}

const HEAD: &str = "{\"commit\": \"9b4b27093594c736dec9849eda09630fd5558b7d\", \
    \"interpreter\": \"CPython 3.9.25\", \"architecture\": \"aarch64\", \
    \"command\": [\"python3\", \"-I\", \"-B\", \"-c\", \"<program>\", \
    \"9b4b27093594c736dec9849eda09630fd5558b7d\"], \
    \"loaded\": [{\"path\": \"crates/campaign-monitor/Cargo.toml\", \
    \"blob\": \"a87b0810f10fd856863b73574fa9af2511d618f0\"}, \
    {\"path\": \"crates/campaign-supervisor/Cargo.toml\", \
    \"blob\": \"68c90230ecd46d48828b082526dbb46ce1913633\"}, \
    {\"path\": \"crates/kept-threads/Cargo.toml\", \
    \"blob\": \"af7cb8d77fae28c34fdce2ba9ff5a425fe6bfdfa\"}, \
    {\"path\": \"crates/kestrike/Cargo.toml\", \
    \"blob\": \"431880380b6ede6539ba10f70f1d0ce7f6684a92\"}, \
    {\"path\": \"crates/kestrike-aws/Cargo.toml\", \
    \"blob\": \"9e4a174667283978670d7c03331aa45ffef6ad8e\"}, \
    {\"path\": \"crates/kestrike-reconciler/Cargo.toml\", \
    \"blob\": \"66bdc31e412a1c04b48a7519a685a03af581b074\"}, \
    {\"path\": \"crates/kestrike-tools/Cargo.toml\", \
    \"blob\": \"fc9cb0d5cb09c1a8afb27675f8edf73d4ddd018d\"}, \
    {\"path\": \"crates/sim-host/Cargo.toml\", \
    \"blob\": \"737ab896341e43b632afe38e8a968c4f750b1bfa\"}, \
    {\"path\": \"crates/source-anchors/Cargo.toml\", \
    \"blob\": \"ad66871264a8cbc01da37a249ababebf29c6e2ce\"}, \
    {\"path\": \"crates/spdk-sys/Cargo.toml\", \
    \"blob\": \"8791e03073026c25b5820d42a670a44de1aec58e\"}, \
    {\"path\": \"scripts/rust-lane.sh\", \
    \"blob\": \"cd67ce16805aebbcb2146a3e300519ad49527f0e\"}, \
    {\"path\": \"scripts/select-tests.py\", \
    \"blob\": \"84629a5c5fe63e1706d18a49f043febe83d628e3\"}, \
    {\"path\": \"scripts/test-inventory.json\", \
    \"blob\": \"b584529387e636d55aaaa4bd55920a80e2777327\"}, \
    {\"path\": \"scripts/test-registry.json\", \
    \"blob\": \"ebb4c627ebae623cd59336bcc70fc7532ed17f5a\"}, \
    {\"path\": \"scripts/test-select-tests.py\", \
    \"blob\": \"cb822300ab9d02bd5229819e81ed814bbfcf04e1\"}, \
    {\"path\": \"scripts/verify-receipts.py\", \
    \"blob\": \"8fff930e2d2b78ac0d9b951514e846dfb4b4e927\"}, \
    {\"path\": \"verification/obligations.json\", \
    \"blob\": \"681bb4b3a4fdf4e0118c9a423050664ba70c7b17\"}], \
    \"program\": \"ca6ce95929985938e825295f4b1e035cf3d983612394bb78ad18568b8c1d7fd6\", \
    \"top\": \"a refusal s reason names the recorder s tree as <top>, \
    and a row marked absolute joins its crate to that tree\", \
    \"cases\": \"a row s case names the self-test case whose arrangement it records, \
    at the commit above, or composed\"}";

#[test]
fn the_head_pins_the_commit_the_interpreter_the_machine_each_blob_and_the_program() {
    use sha2::{Digest, Sha256};
    let Value::Object(head) = at(&RECORDED, "recorded") else {
        panic!("the head is a map");
    };
    let program = Sha256::digest(str_of(at(at(&RECORDED, "recorded"), "program")).as_bytes());
    let mut pinned = head.clone();
    pinned.insert(
        "program",
        Value::String(Text::from(crate::python::hex(&program))),
    );
    assert_eq!(json::line(&Value::Object(pinned)), HEAD);
}
