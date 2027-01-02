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
//!
//! The recording also predates the rule that holds the crashes of the drawn cycles' closing line to
//! the rounds of the composed line, and its passing run breaks it: the rounds crash 74 hosts and the
//! closing line counts 72. The recording keeps that pair, and the case
//! `the_recorded_pair_of_the_drawn_cycles_is_refused_for_its_crashes` judges it as it stands. Every
//! other case reads that one closing line behind its composed line with 74 ([`read`]), in the lines a
//! row starts from and ahead of the row's edits, so a row's own counts stand as the row gives them.
//! The rows whose edit then leaves the crashes and the rounds apart stand in [`CRASHED`], each with
//! the recorded reasons and the library's.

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
use crate::selector::fleet_scenarios::tests::{closing_read, head_form};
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

/// `read` gives `lines` with the closing line of the recorded passing run of the drawn cycles as
/// [`closing_read`] writes it, where that line stands behind the run's composed line. Any other line
/// stays as it is, and so does a line that holds a lone surrogate.
fn read(mut lines: Vec<Text>) -> Vec<Text> {
    for at in 1..lines.len() {
        let pair = lines[at - 1].to_str().zip(lines[at].to_str());
        if let Some(closing) = pair.and_then(|(ahead, line)| closing_read(ahead, line)) {
            lines[at] = Text::from(closing);
        }
    }
    lines
}

fn lines_of(entry: &Value, base: &[Value]) -> Vec<Text> {
    match member(entry, "given") {
        Some(given) => read(array(given).iter().map(piece).collect()),
        None => {
            let base = read(base.iter().map(|line| text_of(line).clone()).collect());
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
/// `segments`, each a `[low, high]` range of that run's lines or a line of its own. The lines of the
/// text, and of the fixture's run ahead of its segments, stand as [`read`] gives them; a text that
/// holds a lone surrogate stays as it is.
fn run_of(text: &Value) -> Text {
    let lines = |run: &str| read(run.split('\n').map(Text::from).collect());
    if let Value::String(text) = text {
        let read = text.to_str().map(|run| Text::join("\n", &lines(run)));
        return read.unwrap_or_else(|| text.clone());
    }
    let base = lines(str_of(fixture("outputs", str_of(at(text, "of")))));
    let mut run: Vec<Text> = Vec::new();
    for segment in array(at(text, "segments")) {
        match segment {
            Value::String(line) => run.push(line.clone()),
            range => {
                let [low, high] = array(range) else {
                    panic!("a range of lines, not {range:?}");
                };
                run.extend_from_slice(&base[index(low)..index(high)]);
            }
        }
    }
    Text::join("\n", &run)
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

/// A row of [`CRASHED`]: the recorded row's name, the reasons the recording holds for it and the
/// reasons the library gives.
type Crashed = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

/// The recorded rows of `judge_fleet_cycles` whose reasons the head's rules on the composed line
/// change: the row's name, the reasons the recording holds, and the reasons the library gives, which
/// are the recorded ones with the new ones behind them. Each row starts from the recorded passing
/// run as [`read`] gives it, whose kinds crash 10 + 12 + 4 + 8 x 6 = 74 hosts beside a totals line of
/// 74 and whose six kinds that use a boot owner up count 12 + 5 + 8 + 12 + 4 + 1 = 42 rounds of the 48
/// that eight runs draw at most, or gives its own lines. Its edit keeps the sum of the rounds and
/// moves the crashes, worked by hand here, in the table's order:
///
/// - `volume-loss-released` 9 and `host-restart` 2: the six kinds count 41 + 9 = 50 rounds, and the
///   rounds crash 2 + 12 + 4 + 48 = 66 hosts;
/// - `control-plane-outage` 17 and `host-restart` 1: 1 + 12 + 4 + 48 = 65 hosts;
/// - `zone-loss` 5 twice and `host-restart` 8: 8 + 12 + 4 + 10 x 6 = 84 hosts;
/// - `volume-loss-released` 8, `control-plane-outage` 16, `host-restart` 2 and `host-loss` 5:
///   2 + 5 + 4 + 48 = 59 hosts, and the six kinds count 5 + 5 + 8 + 12 + 4 + 8 = 42 rounds;
/// - five kinds that the judge's tables do not hold, 999,999,999 rounds each, beside a totals line
///   in the form that names no crashes: no host, and no count to hold it to;
/// - `zone-loss` five times, 999,999,999 rounds each, beside the same totals line:
///   5 x 999,999,999 x 6 = 29,999,999,970 hosts.
const CRASHED: [Crashed; 6] = [
    (
        "a kind drawn more often than once a run, the rounds summed as before",
        &[
            "the composed kinds ['volume-loss-released'] count more rounds than the 8 runs draw at most",
        ],
        &[
            "the composed kinds ['volume-loss-released'] count more rounds than the 8 runs draw at most",
            "the composed kinds ['host-loss', 'host-pause', 'host-isolation', 'device-stall', 'host-restart-unknown-reply', 'volume-loss-released'] count 50 rounds together, more than the 48 that 8 runs draw at most",
            "the composed kinds crash 66 hosts, the totals line counts 74 crashes",
        ],
    ),
    (
        "control-plane outages past two a run, the rounds summed as before",
        &[
            "the composed kinds ['control-plane-outage'] count more rounds than the 8 runs draw at most",
        ],
        &[
            "the composed kinds ['control-plane-outage'] count more rounds than the 8 runs draw at most",
            "the composed kinds crash 65 hosts, the totals line counts 74 crashes",
        ],
    ),
    (
        "a capped kind named twice, each count within the cap and the rounds summed as before",
        &["the composed kinds ['zone-loss'] count more rounds than the 8 runs draw at most"],
        &[
            "the composed kinds ['zone-loss'] count more rounds than the 8 runs draw at most",
            "the composed kinds crash 84 hosts, the totals line counts 74 crashes",
        ],
    ),
    (
        "a capped kind at its most",
        &[],
        &["the composed kinds crash 59 hosts, the totals line counts 74 crashes"],
    ),
    (
        "runs and rounds whose product passes 32 bits",
        &["the totals line names 999999999 runs and 0 untouched passes, the lines 0 and 0"],
        &[
            "the totals line names 999999999 runs and 0 untouched passes, the lines 0 and 0",
            "the composed kinds crash 0 hosts, the totals line counts None crashes",
        ],
    ),
    (
        "a capped kind in two items that sum past 32 bits",
        &[
            "the totals line names 999999999 runs and 0 untouched passes, the lines 0 and 0",
            "the composed kinds ['zone-loss'] count more rounds than the 999999999 runs draw at most",
        ],
        &[
            "the totals line names 999999999 runs and 0 untouched passes, the lines 0 and 0",
            "the composed kinds ['zone-loss'] count more rounds than the 999999999 runs draw at most",
            "the composed kinds crash 29999999970 hosts, the totals line counts None crashes",
        ],
    ),
];

/// `compared` asserts, for each row of `table` without `stated` and outside [`CRASHED`], that the
/// function under test gives the recorded result, and returns the count of rows compared.
fn compared(table: &str) -> usize {
    let crashed = |entry: &&Value| {
        table == "judge_fleet_cycles" && CRASHED.iter().any(|(row, ..)| *row == name(entry))
    };
    let mut compared = 0;
    for entry in rows(table)
        .iter()
        .filter(|entry| stated(entry).is_none() && !crashed(entry))
    {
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
    assert_eq!(compared("judge_fleet_cycles"), 97 - 4 - CRASHED.len());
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

/// Each row of [`CRASHED`] holds in the recording the reasons the table names as recorded, and the
/// library gives the table's other reasons for it: the recorded ones in their order, and behind them
/// the reasons of the rules that hold the composed line's kinds to the boot owners and to the totals
/// line's crashes.
#[test]
fn each_row_the_crash_rule_changes_keeps_its_recorded_reasons_ahead_of_the_new_ones() {
    let written = |reasons: &[&str]| {
        let mut result = Object::new();
        result.insert(
            "reasons",
            texts(reasons.iter().map(|reason| Text::from(*reason))),
        );
        Value::Object(result)
    };
    for (wanted, recorded, library) in CRASHED {
        let entry = row("judge_fleet_cycles", wanted);
        assert!(stated(entry).is_none(), "{wanted}");
        assert_eq!(*at(entry, "script"), written(recorded), "{wanted}");
        assert_eq!(
            found("judge_fleet_cycles", entry),
            written(library),
            "{wanted}"
        );
        assert_eq!(library[..recorded.len()], *recorded, "{wanted}");
        assert!(library.len() > recorded.len(), "{wanted}");
    }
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

/// The composed line of eight runs of sixteen rounds with every kind above zero, worked by hand to the
/// closing line that the recording holds beside it, which counts 72 crashes: `host-restart` 14,
/// `host-loss` 6 and `host-restart-unknown-reply` 4 crash one host a round and `zone-loss` 8 the six
/// hosts of its zone, 14 + 6 + 4 + 8 x 6 = 72. The five kinds that hand a host's shards to their
/// standbys count 6 + 12 + 12 + 13 + 4 = 47 and the released volume's loss 1, 48 together, the most
/// that eight runs draw. `zone-loss`, `volume-loss-released` and `control-plane-outage` stand inside
/// the bounds of one, one and two a run, and the seven kinds that the draw leaves unbounded and that
/// crash no host hold the other 50 of the 128 rounds.
const COMPOSED: [(&str, u32); 16] = [
    ("host-restart", 14),
    ("host-loss", 6),
    ("host-pause", 12),
    ("host-isolation", 12),
    ("device-stall", 13),
    ("reconciler-store-outage", 8),
    ("reconciler-store-latency", 7),
    ("duty-store-outage", 7),
    ("duty-store-latency", 7),
    ("control-plane-outage", 8),
    ("zone-loss", 8),
    ("host-restart-unknown-reply", 4),
    ("reconciler-crash", 7),
    ("link-drop", 7),
    ("volume-impaired", 7),
    ("volume-loss-released", 1),
];

/// The verdict of the `fleet-cycles` row on the recorded passing run of the long-run lane, as the
/// recording holds it, with its composed line replaced by [`COMPOSED`], in which `moved` takes one
/// round from its first kind and gives it to its second, so the sum stands, and with the lines that
/// `totals` gives in the place of its totals line: whether the row is credited, and its reasons.
fn composed_run(
    moved: Option<(&str, &str)>,
    totals: impl Fn(&str) -> Vec<String>,
) -> (bool, Vec<String>) {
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
    let items = COMPOSED.map(|(name, count)| match moved {
        Some((from, _)) if name == from => format!("{name} {}", count - 1),
        Some((_, to)) if name == to => format!("{name} {}", count + 1),
        _ => format!("{name} {count}"),
    });
    let composed = format!("fleet: cycles composed: {}", items.join(", "));
    let run = str_of(fixture("outputs", "long-run"));
    let lines = run.split('\n').flat_map(|line| match line {
        line if line.starts_with("fleet: cycles composed: ") => vec![composed.clone()],
        line if line.starts_with("fleet: cycles: ") => totals(line),
        line => vec![line.to_owned()],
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

/// [`composed_run`] with the totals line as the recording holds it, which counts 72 crashes.
fn composed_verdict(moved: Option<(&str, &str)>) -> (bool, Vec<String>) {
    composed_run(moved, |line| vec![line.to_owned()])
}

/// The reason of a composed line whose six kinds that use a boot owner up count 49 rounds in eight
/// runs.
const OVER: &str = "the composed kinds ['host-loss', 'host-pause', 'host-isolation', 'device-stall', 'host-restart-unknown-reply', 'volume-loss-released'] count 49 rounds together, more than the 48 that 8 runs draw at most";

/// A round of a host's loss, pause or isolation, of a device stall and of a restart whose bump reply
/// is unknown hands every shard of one host, the round's target, to its standbys, and the draw makes
/// the target of such a round the target of no later one; a standby that received shards may receive
/// again. Three hosts of a zone own shards at boot, so a run draws at
/// most six such rounds in its two zones, and the lane's eight runs 48. A composed line that counts
/// 47 rounds of those five kinds together beside one released volume's loss is credited. One that
/// counts 48 of the five beside that loss, with one round moved to any of the five from a kind that
/// the draw leaves unbounded and that crashes as many hosts, is refused, though its sum and its
/// crashes stand and every kind is above zero.
#[test]
fn the_composed_kinds_that_take_a_host_s_shards_count_at_most_six_rounds_a_run_together() {
    assert_eq!(composed_verdict(None), (true, Vec::new()));
    let moves = [
        ("host-restart", "host-loss"),
        ("link-drop", "host-pause"),
        ("link-drop", "host-isolation"),
        ("link-drop", "device-stall"),
        ("host-restart", "host-restart-unknown-reply"),
    ];
    let above = moves.map(|moved| composed_verdict(Some(moved)));
    assert_eq!(above, moves.map(|_| (false, vec![OVER.to_owned()])));
}

/// A released volume's loss takes one of the six rounds a run that use a host that owns a shard at
/// boot up: the draw gives the loss a shard whose boot tenure no round ended, so no earlier round
/// handed its boot owner's shards over, and behind the loss no host round targets the loss's zone,
/// where that owner stands. [`COMPOSED`] counts 47 rounds of the five kinds and one loss, the 48 that
/// eight runs draw at most, and is credited. With one round moved from a kind that the draw leaves
/// unbounded to the loss, the five kinds still count 47, the losses are two of the eight a run each
/// allows, the sum and the crashes stand, and the line is refused for the 49 of the six kinds.
#[test]
fn a_released_volume_s_loss_takes_one_of_the_six_rounds_a_run_that_use_a_boot_owner_up() {
    assert_eq!(composed_verdict(None), (true, Vec::new()));
    assert_eq!(
        composed_verdict(Some(("link-drop", "volume-loss-released"))),
        (false, vec![OVER.to_owned()])
    );
}

/// The worker credits a run whose crashes are those its drawn kinds define and sums the runs'
/// crashes in its totals line, so the rounds of the composed line's kinds, each counted once for
/// each host it crashes, are the crashes of the totals line. [`COMPOSED`] crashes 72 hosts beside a
/// totals line that counts 72 and is credited. One round moved from a host's loss, which crashes its
/// host, to a host's pause, which crashes none, keeps the sum of the rounds, the six rounds a run of
/// the kinds that use a boot owner up and every other bound, and is refused for its 71 crashes; so is
/// one round moved from a host's restart to a link drop, two kinds that the draw leaves unbounded. A
/// round moved from a pause to an isolation, which crash no host, gives no reason. A totals line in
/// the form that names no crashes, names them twice, or names them in more than nine digits or in no
/// digits counts none and is refused. A run with no totals line, or with two, gives the judge nothing
/// to compare, and the row's witness of that line refuses it.
#[test]
fn the_composed_kinds_crash_the_hosts_that_the_totals_line_counts() {
    assert_eq!(composed_verdict(None), (true, Vec::new()));
    assert_eq!(
        composed_verdict(Some(("host-loss", "host-pause"))),
        (
            false,
            vec!["the composed kinds crash 71 hosts, the totals line counts 72 crashes".to_owned()]
        )
    );
    assert_eq!(
        composed_verdict(Some(("host-pause", "host-isolation"))),
        (true, Vec::new())
    );
    assert_eq!(
        composed_verdict(Some(("host-restart", "link-drop"))),
        (
            false,
            vec!["the composed kinds crash 71 hosts, the totals line counts 72 crashes".to_owned()]
        )
    );
    let uncounted = "the composed kinds crash 72 hosts, the totals line counts None crashes";
    let witness = "witness '^fleet: cycles: 8 runs ";
    for counted in [
        "",
        "crashes 72; crashes 72; ",
        "crashes 0000000072; ",
        "crashes x; ",
    ] {
        let (credited, reasons) =
            composed_run(None, |line| vec![line.replace("crashes 72; ", counted)]);
        // The row's witness of the totals line asks the one field of crashes as well.
        let [missing, crashes] = reasons.as_slice() else {
            panic!("two reasons, not {reasons:?}");
        };
        assert!(!credited);
        assert!(
            missing.starts_with(&format!("missing {witness}")),
            "{missing}"
        );
        assert_eq!(crashes, uncounted, "{counted}");
    }
    // The judge compares no crashes where the run holds no totals line, or two: the row's witness of
    // the totals line asks exactly one, so neither run is credited.
    let (credited, reasons) = composed_run(None, |_| Vec::new());
    let [missing] = reasons.as_slice() else {
        panic!("one reason, not {reasons:?}");
    };
    assert!(!credited);
    assert!(
        missing.starts_with(&format!("missing {witness}")),
        "{missing}"
    );
    let (credited, reasons) = composed_run(None, |line| vec![line.to_owned(); 2]);
    let [repeated, doubled] = reasons.as_slice() else {
        panic!("two reasons, not {reasons:?}");
    };
    assert!(!credited);
    assert!(
        repeated.starts_with(&format!("repeated {witness}")),
        "{repeated}"
    );
    assert_eq!(doubled, "2 lines start with 'fleet: cycles: '");
}

/// The recording's passing run of the drawn cycles, as the recording holds it: its composed line's
/// rounds crash 10 + 12 + 4 hosts by their restarts and losses and 8 x 6 by their zone losses, 74
/// together, and its totals line counts 72. The judge refuses the run for that one reason. The other
/// cases read that totals line with 74, as the module's opening states.
#[test]
fn the_recorded_pair_of_the_drawn_cycles_is_refused_for_its_crashes() {
    let lines: Vec<Text> = array(fixture("lines", "fleet-cycles"))
        .iter()
        .map(|line| text_of(line).clone())
        .collect();
    let composed = "fleet: cycles composed: host-restart 10, host-loss 12, host-pause 5, host-isolation 8, device-stall 12, reconciler-store-outage 6, reconciler-store-latency 10, duty-store-outage 8, duty-store-latency 10, control-plane-outage 8, zone-loss 8, host-restart-unknown-reply 4, reconciler-crash 4, link-drop 10, volume-impaired 12, volume-loss-released 1";
    let totals = "fleet: cycles: 8 runs of 16 rounds passed and replayed; boundary samples 2153 conserved; crashes 72; owner changes 80; untouched shards passed in 1 runs; boundary controls failed by name";
    assert_eq!(lines[9], Text::from(composed));
    assert_eq!(lines[10], Text::from(totals));
    let refused = vec![Text::from(
        "the composed kinds crash 74 hosts, the totals line counts 72 crashes",
    )];
    assert_eq!(judge_fleet_cycles(&lines), Ok(refused));
    assert_eq!(judge_fleet_cycles(&read(lines)), Ok(Vec::new()));
}

/// The text of the function of `source` that starts with the line `opening`, up to its closing brace.
fn function_of<'a>(source: &'a str, opening: &str) -> &'a str {
    let (_, behind) = source.split_once(opening).expect("the function's opening");
    let (body, _) = behind.split_once("\n    }\n").expect("the function's end");
    body
}

/// The arms of the one `match self` of the function of `source` that starts with the line `opening`:
/// each kind an arm names, with the arm's value.
fn arms_of<'a>(source: &'a str, opening: &str) -> Vec<(&'a str, &'a str)> {
    let matched = function_of(source, opening);
    let (_, arms) = matched.split_once("match self {\n").expect("a match");
    let (arms, _) = arms.rsplit_once("\n        }").expect("the match's end");
    let mut read = Vec::new();
    for arm in arms.split(",\n") {
        let (kinds, value) = arm.rsplit_once(" => ").expect("an arm's value");
        for kind in kinds.split('|') {
            let kind = kind.trim().strip_prefix("Self::").expect("a kind");
            read.push((kind, value.trim_end_matches(',')));
        }
    }
    read
}

/// The judge's table of the hosts that a round of a kind crashes is the fleet's: each kind that
/// `Kind::name` names crashes, by `Kind::crashed`, one host, every host of its zone or none, and the
/// table holds each kind of the first two under its name, with one host or with the hosts of a zone
/// of `Config::large`, the layout the drawn cycles run on, and no kind of the third.
#[test]
fn the_judge_s_crashed_hosts_are_those_the_fleet_s_kinds_crash() {
    let fleet = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../kestrike/src/net/takeover_history_tests/fleet.rs");
    let cycles = fleet.with_extension("").join("cycles.rs");
    let read = |path: &Path| std::fs::read_to_string(path).expect("the fleet's source reads");
    let (fleet, cycles) = (read(&fleet), read(&cycles));
    let large = function_of(&fleet, "    pub(crate) fn large(root: u64) -> Self {\n");
    let hosts: Vec<&str> = large
        .lines()
        .filter_map(|line| line.trim().strip_prefix("hosts: "))
        .collect();
    let [hosts] = hosts.as_slice() else {
        panic!("the large layout names its hosts a zone once, not {hosts:?}");
    };
    let zone: u64 = hosts
        .strip_suffix(',')
        .and_then(|hosts| hosts.parse().ok())
        .expect("a count of hosts");
    assert_eq!(zone, super::FLEET_CYCLE_ZONE_HOSTS);
    let names = arms_of(&cycles, "    pub(crate) fn name(self) -> &'static str {\n");
    let crashed = arms_of(
        &cycles,
        "    pub(crate) fn crashed(self, zone: usize) -> usize {\n",
    );
    assert_eq!(names.len(), crashed.len());
    let mut weighted = 0;
    for (kind, hosts) in crashed {
        let named: Vec<&str> = names
            .iter()
            .filter(|(of, _)| *of == kind)
            .map(|(_, name)| name.trim_matches('"'))
            .collect();
        let [name] = named.as_slice() else {
            panic!("the kind {kind} has one name, not {named:?}");
        };
        let hosts = match hosts {
            "0" => 0,
            "1" => 1,
            "zone" => zone,
            other => panic!("the kind {kind} crashes {other}"),
        };
        let held: Vec<u64> = super::FLEET_CYCLE_CRASHED
            .iter()
            .filter(|(of, _)| of == name)
            .map(|(_, hosts)| *hosts)
            .collect();
        if hosts == 0 {
            assert!(held.is_empty(), "{name}");
        } else {
            assert_eq!(held, [hosts], "{name}");
            weighted += 1;
        }
    }
    assert_eq!(weighted, super::FLEET_CYCLE_CRASHED.len());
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
/// joined lines. A line that no rule of the row takes and that a pattern of its own test matches, or
/// that no pattern matches, gives no reason.
///
/// A line that the row's witness takes counts only where exactly one test of `printed` prints it and
/// that test's output holds it. Where the patterns of two tests match it, the row is refused in
/// either test's output: the patterns do not say which of the two printed the line. Where no
/// pattern matches it, the row is refused as well: a line that counts for the row has a printer.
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
    let taken = "lines that the row's bound, witnesses or member take and";
    let both =
        |test: &str| format!("{test} prints 1 {taken} more than one test of `printed` prints");
    assert_eq!(
        printed_verdict(shared, &["w 1"], &[]),
        Ok(vec![both("one")])
    );
    assert_eq!(
        printed_verdict(shared, &[], &["w 1"]),
        Ok(vec![both("two")])
    );
    assert_eq!(printed_verdict(shared, &["w 2"], &[]), Ok(vec![moved(1)]));
    assert_eq!(printed_verdict(shared, &[], &["w 2"]), credited);
    let absent = r#"{"three": ["^w [0-9]$"]}"#;
    assert_eq!(
        printed_verdict(absent, &[], &["w 1"]),
        Ok(vec!["two prints 1 lines that three prints".to_owned()])
    );
    let narrow = r#"{"one": ["^note "], "two": ["^w 1$"]}"#;
    let neither = |test: &str| format!("{test} prints 1 {taken} no test of `printed` prints");
    assert_eq!(printed_verdict(narrow, &[], &["w 1"]), credited);
    assert_eq!(
        printed_verdict(narrow, &[], &["w 2"]),
        Ok(vec![neither("two")])
    );
    assert_eq!(
        printed_verdict(narrow, &["w 2"], &[]),
        Ok(vec![neither("one")])
    );
    assert_eq!(
        printed_verdict(narrow, &["aside"], &["w 1", "aside"]),
        credited
    );
    // A line that the row's bound or its member expression takes is held as a witness's line is.
    let bound = r#""bound": "^b [0-9]$", "printed": {"one": ["^note "], "two": ["^b 1$"]}"#;
    assert_eq!(members_verdict(bound, &[], &["b 1"]), credited);
    assert_eq!(
        members_verdict(bound, &[], &["b 2"]),
        Ok(vec![neither("two")])
    );
    let member = r#""member": "^m ([0-9])$", "members": ["1"],
        "printed": {"one": ["^m [0-9]$"], "two": ["^m 1$"]}"#;
    assert_eq!(
        members_verdict(member, &["m 1"], &[]),
        Ok(vec![both("one")])
    );
    assert_eq!(
        members_verdict(member, &[], &["m 1"]),
        Ok(vec![both("two")])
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
    // A search of a line under a pattern of `printed` that passes the matcher's bound of steps is a
    // fault as well, and is taken for no pattern that does not match.
    let long = "a".repeat(40);
    let unsearched = printed_verdict(r#"{"two": ["^(?:a|a)*b"]}"#, &[long.as_str()], &["w 1"]);
    let unsearched = unsearched.expect_err("a fault");
    let bound = crate::selector::MAX_STEPS;
    assert_eq!(
        unsearched,
        format!(
            "the judge cannot search with the pattern '^(?:a|a)*b': the search took more than {bound} steps"
        )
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
