//! `samples` prints the sample lines of each row of each qualified test lane, the lines a passing run of
//! the row's tests prints, as one JSON object by row id in the inventory's order. The rows' lines stand in
//! `samples.json` beside this file, the one home a writer of a qualified row edits; the rows
//! `history-cohorts` and `fleet-scenarios` take theirs from the declared inventory, one line for each
//! member, and for the fleet's scenarios the run line of each member and of each hostile entry on roots
//! 1 to 16 with the count line, the situations line, the digest rows and the digests line.
//!
//! Two rules of `check` read the samples: the rows of the test lanes and the rows with sample lines are
//! one set, and the judge credits each lane's run that prints its rows' sample lines. The first also
//! holds each row of more than one test to its `printed` member, an object from a test of the row to
//! the patterns of the lines that test prints: the row holds one, the `fleet-scenarios` row aside,
//! whose judge reads each test's own lines, it names tests of the row alone, and one test prints each
//! stored sample line. The sample run of a selection that names the test that prints each such line
//! stands the line in the output of that test; a line whose printer the selection leaves out stands
//! ahead of the first outcome.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::check::{Loaded, at, string};
use super::command::{
    Args, STREAM_FAILED, answered, load_declared, stopped, verdict_of_declared, written,
};
use super::fleet_scenarios::printer;
use super::input::normalized;
use super::rows::printing;
use super::{Error, Pattern, Refusal, TOOL_FAILURE, libtest_lane, selection_of};
use crate::args::{Kind, Opt, Prefixes, Reader};
use crate::json::{self, Object, Value};
use crate::text::{Text, text};

const HELP: &str = concat!(
    "usage: select-tests samples [-h] [--lane LANE] [--ran RAN]\n\n",
    "Print the sample lines of each qualified test row, by row id; with --lane, print\n",
    "that lane's sample run of its selection, or of each test --ran names.\n\n",
    "optional arguments:\n",
    "  -h, --help   show this help message and exit\n",
    "  --lane LANE\n",
    "  --ran RAN\n",
);

const OPTIONS: [Opt; 3] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--lane"],
        kind: Kind::Value {
            required: false,
            check: crate::args::any,
        },
    },
    Opt {
        names: &["--ran"],
        kind: Kind::Repeated {
            check: crate::args::any,
        },
    },
];

static SAMPLES: LazyLock<Value> =
    LazyLock::new(|| json::parse(include_str!("samples.json")).expect("the sample lines are JSON"));

const FLIP: &str = "FAIL [a recovery requested a flip with no volume lost] at 1 requests";

/// The hostile entry whose run fails a verdict, and that verdict: the foreign registrant's run fails
/// `volume kept` by the flip request, and every other verdict of a hostile entry passes. The row's
/// `hostile` table names an entry's verdicts and its credit, and not which verdict carries a `FAIL`
/// credit, so the sample run and the form of the row's member expression both take it from here.
const FAILED: (&str, &str) = ("foreign", "volume kept");
const ROOTS: u32 = 16;

pub(super) fn command(
    top: &Path,
    args: &[OsString],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(
        "select-tests samples",
        "usage: select-tests samples [-h] [--lane LANE] [--ran RAN]",
        HELP,
        Prefixes::Select,
        &OPTIONS,
    );
    let values = match answered(reader.parse(args), out, err) {
        Ok(values) => values,
        Err(exit) => return exit,
    };
    let document = load_declared(top).and_then(|(declared, _)| match values.get("--lane") {
        Some(lane) => lane_document(top, &declared, &Text::from_os(lane), values.all("--ran")),
        None => samples(&declared).map(|rows| {
            let mut object = Object::new();
            for (id, lines) in rows {
                object.insert(
                    id,
                    Value::Array(lines.into_iter().map(Value::String).collect()),
                );
            }
            Value::Object(object)
        }),
    });
    match document {
        Ok(document) => {
            let line = format!("{}\n", json::line(&document));
            written(out, &line).map_or(STREAM_FAILED, |()| 0)
        }
        Err(error) => stopped(err, &error),
    }
}

/// `lane_document` is the sample run of the test lane `name` as one object of `header`, `listed`,
/// `ignored` and `outcomes`.
fn lane_document(
    top: &Path,
    declared: &Value,
    name: &Text,
    ran: &[OsString],
) -> Result<Value, Error> {
    let lane = test_lanes(declared)
        .into_iter()
        .find(|(held, _)| *held == name)
        .map(|(_, lane)| lane)
        .ok_or_else(|| {
            refused(text!(
                "--lane needs a test lane; ",
                name.repr(),
                " is not one"
            ))
        })?;
    let ran: Vec<Text> = ran.iter().map(|name| Text::from_os(name)).collect();
    let all = samples(declared)?;
    let sample = lane_run(
        top,
        declared,
        lane,
        &all,
        (!ran.is_empty()).then_some(ran.as_slice()),
    )?;
    let names = |names: Vec<Text>| Value::Array(names.into_iter().map(Value::String).collect());
    let mut object = Object::new();
    object.insert("header", Value::String(Text::from(sample.header)));
    object.insert("listed", names(sample.listed));
    object.insert("ignored", names(sample.ignored));
    object.insert("outcomes", Value::String(Text::from(sample.outcomes)));
    Ok(Value::Object(object))
}

fn refused(reason: Text) -> Error {
    Error::Refused(Refusal::new(TOOL_FAILURE, reason))
}

/// `test_lanes` returns each lane of the declared inventory's `qualified` map that names a `target`,
/// with its name, in the inventory's order.
pub(super) fn test_lanes(declared: &Value) -> Vec<(&Text, &Value)> {
    match at(declared, &["qualified"]) {
        Some(Value::Object(lanes)) => lanes
            .iter()
            .filter(|(_, lane)| at(lane, &["target"]).is_some())
            .map(|(name, lane)| (name, lane))
            .collect(),
        _ => Vec::new(),
    }
}

fn lane_rows(lane: &Value) -> &[Value] {
    match at(lane, &["rows"]) {
        Some(Value::Array(rows)) => rows,
        _ => &[],
    }
}

fn row_id(row: &Value) -> String {
    at(row, &["id"]).and_then(string).unwrap_or_default()
}

fn stored(id: &str) -> Option<Vec<Text>> {
    stored_in(&SAMPLES, id)
}

fn stored_in(document: &Value, id: &str) -> Option<Vec<Text>> {
    match at(document, &["rows", id]) {
        Some(Value::Array(lines)) if !lines.is_empty() => lines
            .iter()
            .map(|line| match line {
                Value::String(line) => Some(line.clone()),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn integer_text(value: Option<&Value>) -> Text {
    match value {
        Some(Value::Integer(number)) => Text::from(number.to_string()),
        Some(Value::String(text)) => text.clone(),
        Some(other) => Text::from(crate::python::repr(other)),
        None => Text::from("None"),
    }
}

pub(super) fn text_list(value: Option<&Value>) -> Vec<Text> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::String(text) => Some(text.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn scenario_name(key: &Text) -> Text {
    match key.to_str().and_then(|key| key.rsplit_once(" root ")) {
        Some((name, _)) => Text::from(name),
        None => key.clone(),
    }
}

fn cohort_lines(row: &Value) -> Vec<Text> {
    let digest = "8d".repeat(32);
    text_list(at(row, &["members"]))
        .iter()
        .map(|name| {
            text!(
                "cohort: ",
                name,
                " digest ",
                digest.as_str(),
                " ended as declared and replayed in a fresh process"
            )
        })
        .collect()
}

/// `scenario_lines` gives the fleet catalog's lines on a passing run, in the order of the row's two
/// tests. The sweep's lines stand first: the run line of each member of the
/// row and of each hostile entry on roots 1 to 16, in that order with each key once, then the count line,
/// the situations line, which counts for each situation the run lines that name it, in the names' order,
/// the digest row of each scenario and of the drawn cycles on root 1 under the label of each of the two
/// fresh processes, and the digests line, which counts one process's rows. The digest case's lines
/// follow: the same digest rows with no label, as the lane's own process prints them. [`placed`] files
/// each line under the test that prints it. A run line names the situations its scenario's list holds, each
/// once and in the list's order, behind the count of the list's places: a run reaches a situation once,
/// so a list that holds a name twice gives a line that counts one name more than it names. A hostile
/// entry's line names its table's verdicts,
/// each `pass` but the one of [`FAILED`], which carries `FLIP`.
fn scenario_lines(row: &Value) -> Result<Vec<Text>, Error> {
    let mut judged: Vec<(Text, &Value)> = Vec::new();
    if let Some(Value::Array(groups)) = at(row, &["judged"]) {
        for group in groups {
            for name in text_list(at(group, &["scenarios"])) {
                judged.push((name, group));
            }
        }
    }
    let hostile: Vec<(&Text, &Value)> = match at(row, &["hostile"]) {
        Some(Value::Object(table)) => table
            .iter()
            .map(|(name, outcome)| (name, outcome))
            .collect(),
        _ => Vec::new(),
    };
    let mut keys: Vec<Text> = Vec::new();
    let mut push = |key: Text| {
        if !keys.contains(&key) {
            keys.push(key);
        }
    };
    for member in text_list(at(row, &["members"])) {
        push(member);
    }
    for (name, _) in &hostile {
        for root in 1..=ROOTS {
            push(text!(*name, " root ", root.to_string()));
        }
    }
    let outcome_of = |name: &Text| {
        hostile
            .iter()
            .find(|(held, _)| *held == name)
            .map(|(_, outcome)| *outcome)
    };
    let group_of = |name: &Text| {
        judged
            .iter()
            .find(|(held, _)| held == name)
            .map(|(_, group)| *group)
    };
    let unread = || {
        refused(Text::from(
            "a fleet scenario's situations are no list of names",
        ))
    };
    let named = |key: &Text| -> Result<Vec<Text>, Error> {
        let name = scenario_name(key);
        let entry = outcome_of(&name)
            .or_else(|| group_of(&name))
            .ok_or_else(|| {
                refused(text!(
                    "the fleet scenario ",
                    name,
                    " is in neither table of the row"
                ))
            })?;
        match at(entry, &["situations"]) {
            Some(Value::Array(names)) => names
                .iter()
                .map(|name| match name {
                    Value::String(name) => Ok(name.clone()),
                    _ => Err(unread()),
                })
                .collect(),
            _ => Err(unread()),
        }
    };
    let identity = "f1".repeat(8);
    let mut lines = Vec::new();
    let mut hostile_runs = 0u64;
    let mut reaching: BTreeMap<Text, u64> = BTreeMap::new();
    for key in &keys {
        let name = scenario_name(key);
        let situations = named(key)?;
        let shown = situations.len().to_string();
        let mut reached: Vec<Text> = Vec::new();
        for situation in situations {
            if !reached.contains(&situation) {
                *reaching.entry(situation.clone()).or_default() += 1;
                reached.push(situation);
            }
        }
        let situations = text!(
            "; situations ",
            shown.as_str(),
            " of ",
            shown.as_str(),
            " [",
            Text::join(", ", &reached),
            "]"
        );
        let outcome = match outcome_of(&name) {
            Some(entry) => {
                hostile_runs += 1;
                let verdicts: Vec<Text> = text_list(at(entry, &["verdicts"]))
                    .iter()
                    .map(|verdict| {
                        let word = if name == FAILED.0 && *verdict == FAILED.1 {
                            FLIP
                        } else {
                            "pass"
                        };
                        text!(verdict, " ", word)
                    })
                    .collect();
                let profile = integer_text(at(entry, &["profile"]));
                let credit = integer_text(at(entry, &["credit"]));
                text!(
                    "profile ",
                    profile,
                    ": ",
                    Text::join("; ", &verdicts),
                    "; credit ",
                    credit,
                    situations
                )
            }
            None => {
                let group = group_of(&name).ok_or_else(unread)?;
                let verdicts: Vec<Text> = text_list(at(group, &["verdicts"]))
                    .iter()
                    .map(|verdict| text!(verdict, " pass"))
                    .collect();
                text!(
                    "profile legal: ",
                    Text::join("; ", &verdicts),
                    "; credit pass",
                    situations
                )
            }
        };
        lines.push(text!(
            "fleet: scenario ",
            key,
            " ",
            outcome,
            "; identity ",
            identity.as_str()
        ));
    }
    let legal = (keys.len() as u64 - hostile_runs).to_string();
    lines.push(text!("fleet: scenarios: ", legal, " legal runs passed and ", hostile_runs.to_string(), " hostile runs ended in their required outcome on roots 1 to 16, each replayed to an equal report"));
    let counts: Vec<Text> = reaching
        .iter()
        .map(|(name, runs)| text!(name, " ", runs.to_string()))
        .collect();
    lines.push(text!(
        "fleet: situations reached: ",
        Text::join(", ", &counts)
    ));
    let mut rows: Vec<(Text, Text)> = Vec::new();
    for key in &keys {
        let name = scenario_name(key);
        if rows.iter().all(|(held, _)| *held != name) {
            let word = match outcome_of(&name) {
                Some(entry) => integer_text(at(entry, &["credit"])),
                None => Text::from("pass"),
            };
            rows.push((name, word));
        }
    }
    rows.push((Text::from("cycles"), Text::from("pass")));
    let digest = "5a".repeat(32);
    let digest_rows = |label: &'static str| {
        let digest = digest.as_str();
        rows.iter().map(move |(name, word)| {
            text!(
                "fleet: ",
                label,
                "scenario-digest ",
                name,
                " root 1: ",
                word,
                "; digest ",
                digest
            )
        })
    };
    for label in ["process 1 ", "process 2 "] {
        lines.extend(digest_rows(label));
    }
    lines.push(text!(
        "fleet: ",
        rows.len().to_string(),
        " scenario digests of root 1 reported alike by two fresh processes"
    ));
    lines.extend(digest_rows(""));
    Ok(lines)
}

/// A test lane row's id with its sample lines; `None` marks a row that `samples.json` holds no lines for.
type RowLines = (Text, Option<Vec<Text>>);

/// `row_lines` returns each test lane row's id, in the inventory's order, with its sample lines.
fn row_lines(declared: &Value) -> Result<Vec<RowLines>, Error> {
    let mut rows = Vec::new();
    for (_, lane) in test_lanes(declared) {
        for row in lane_rows(lane) {
            let id = row_id(row);
            let lines = match id.as_str() {
                "history-cohorts" => Some(cohort_lines(row)),
                "fleet-scenarios" => Some(scenario_lines(row)?),
                other => stored(other),
            };
            rows.push((Text::from(id), lines));
        }
    }
    Ok(rows)
}

/// `samples` returns each test lane row's id with its sample lines, in the inventory's order.
pub(super) fn samples(declared: &Value) -> Result<Vec<(Text, Vec<Text>)>, Error> {
    let mut rows = Vec::new();
    for (id, lines) in row_lines(declared)? {
        let Some(lines) = lines else {
            return Err(refused(text!(
                "the qualified row ",
                id,
                " has no sample lines"
            )));
        };
        rows.push((id, lines));
    }
    if let Some(Value::Object(stored_rows)) = at(&SAMPLES, &["rows"]) {
        for (id, _) in stored_rows.iter() {
            if !rows.iter().any(|(held, _)| held == id) {
                return Err(refused(text!(
                    "the sample lines of ",
                    id,
                    " name no qualified test row"
                )));
            }
        }
    }
    Ok(rows)
}

const DERIVED: [&str; 2] = ["history-cohorts", "fleet-scenarios"];

/// The tests that the `printed` member of a row names, each with its compiled patterns, in the
/// member's order.
type Printers = Vec<(Text, Vec<Pattern>)>;

/// `printers` reads the `printed` member of `row`, or returns `None` for a row without one.
///
/// # Errors
///
/// A refusal that names the row, for a member other than an object from a test to a list of
/// patterns that [`Pattern::compile`] takes.
fn printers(row: &Value) -> Result<Option<Printers>, Error> {
    let Some(declared) = at(row, &["printed"]) else {
        return Ok(None);
    };
    let unread = || {
        let needs = " needs a `printed` that gives each test a list of regular expressions";
        refused(text!("the qualified row ", row_id(row).as_str(), needs))
    };
    let Value::Object(declared) = declared else {
        return Err(unread());
    };
    let mut named = Printers::new();
    for (test, patterns) in declared.iter() {
        let Value::Array(patterns) = patterns else {
            return Err(unread());
        };
        let mut compiled = Vec::new();
        for pattern in patterns {
            let text = match pattern {
                Value::String(text) => text.to_str(),
                _ => None,
            };
            let pattern = text.and_then(|text| Pattern::compile(text).ok());
            compiled.push(pattern.ok_or_else(unread)?);
        }
        named.push((test.clone(), compiled));
    }
    Ok(Some(named))
}

/// The places in `printers` of the tests that print `line`, by [`printing`], the function by which
/// the judge decides it. A line that holds a lone surrogate has no printer.
///
/// # Errors
///
/// The test whose pattern's search of the line passes the matcher's bound of steps: such a search
/// gives no answer, and the line is reported, never taken for a line the pattern does not match.
fn printers_of<'a>(printers: &'a Printers, line: &Text) -> Result<Vec<usize>, &'a Text> {
    let Some(line) = line.to_str() else {
        return Ok(Vec::new());
    };
    let owners: Vec<&[Pattern]> = printers
        .iter()
        .map(|(_, patterns)| patterns.as_slice())
        .collect();
    printing(&owners, line).map_err(|(owner, _, _)| &printers[owner].0)
}

/// The problem of the stored sample line `line` of the row `id` whose search under a pattern of
/// `test` passes the matcher's bound of steps.
fn unsearched(id: &str, line: &Text, test: &Text) -> Text {
    text!(
        "the sample line ",
        line.repr(),
        " of the qualified row ",
        id,
        " passes the matcher's bound of steps under a pattern of ",
        test,
        " in its `printed`"
    )
}

/// `printer_problems` reports what leaves a line of `row` without the one test that prints it: a row
/// of more than one test without `printed`, the `fleet-scenarios` row aside, whose judge reads each
/// test's own lines; a test in `printed` that is none of the row's; a stored sample line that the
/// patterns of no test or of more than one match; and a stored sample line whose search under a
/// pattern of `printed` passes the matcher's bound of steps.
fn printer_problems(row: &Value) -> Result<Vec<Text>, Error> {
    let id = row_id(row);
    let tests = text_list(at(row, &["tests"]));
    let Some(printers) = printers(row)? else {
        let pooled = tests.len() > 1 && id != "fleet-scenarios";
        let problem = pooled.then(|| {
            text!(
                "the qualified row ",
                id.as_str(),
                " names ",
                tests.len().to_string(),
                " tests and no `printed`: each line it judges needs the one test that prints it"
            )
        });
        return Ok(problem.into_iter().collect());
    };
    let mut problems = Vec::new();
    for (test, _) in &printers {
        if !tests.contains(test) {
            problems.push(text!(
                "`printed` of the qualified row ",
                id.as_str(),
                " names ",
                test,
                ", which is no test of the row"
            ));
        }
    }
    for line in stored(&id).unwrap_or_default() {
        let found = match printers_of(&printers, &line) {
            Ok(found) => found.len(),
            Err(test) => {
                problems.push(unsearched(&id, &line, test));
                continue;
            }
        };
        if found != 1 {
            problems.push(text!(
                "the sample line ",
                line.repr(),
                " of the qualified row ",
                id.as_str(),
                " is printed by ",
                found.to_string(),
                " of the tests in its `printed`, and one test prints a line"
            ));
        }
    }
    Ok(problems)
}

/// `sampled_rows` reports each test-lane row without stored sample lines, the rows `history-cohorts` and
/// `fleet-scenarios` aside, each stored id that matches no test-lane row, and the
/// [`printer_problems`] of each test-lane row.
pub(super) fn sampled_rows(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let ids: Vec<String> = test_lanes(&loaded.declared)
        .into_iter()
        .flat_map(|(_, lane)| lane_rows(lane).iter().map(row_id))
        .collect();
    let mut problems = Vec::new();
    for id in ids
        .iter()
        .filter(|id| !DERIVED.contains(&id.as_str()) && stored(id).is_none())
    {
        problems.push(text!(
            "the qualified row ",
            id.as_str(),
            " has no sample lines"
        ));
    }
    if let Some(Value::Object(stored_rows)) = at(&SAMPLES, &["rows"]) {
        for (id, _) in stored_rows.iter() {
            if !ids.iter().any(|held| *id == held.as_str()) {
                problems.push(text!(
                    "the sample lines of ",
                    id,
                    " name no qualified test row"
                ));
            }
        }
    }
    for (_, lane) in test_lanes(&loaded.declared) {
        for row in lane_rows(lane) {
            problems.extend(printer_problems(row)?);
        }
    }
    Ok(problems)
}

/// The place in `rows` of the row that holds `line` among its sample lines.
fn owner(rows: &[(Value, Vec<Text>)], line: &Text) -> Option<usize> {
    rows.iter().position(|(_, lines)| lines.contains(line))
}

/// `placed` writes the outcome lines of the tests `ran` with `lines`, the sample lines of `rows`, among
/// them. The tests that print a line are the one test [`printer`] names for a line of the
/// `fleet-scenarios` row, whose two tests print lines of different kinds, the tests whose patterns in
/// the row's `printed` match the line, where the row holds that member and a pattern matches, and the
/// tests of its row for every other line. A line stands in the output of the first of those tests, in
/// the order its row lists them, that is among `ran`, whatever the order of `ran`. A line none of
/// whose tests is among `ran` stands ahead of every outcome.
///
/// # Errors
///
/// The refusal of [`printers`] for a row of `rows`, and a refusal that names a line of a row whose
/// search under a pattern of the row's `printed` passes the matcher's bound of steps.
fn placed(
    rows: &[(Value, Vec<Text>)],
    ran: &[Text],
    lines: &[Text],
    libtest: bool,
) -> Result<String, Error> {
    let mut printed: Vec<(Text, Vec<Text>)> =
        ran.iter().map(|name| (name.clone(), Vec::new())).collect();
    let declared: Vec<Option<Printers>> = rows
        .iter()
        .map(|(row, _)| printers(row))
        .collect::<Result<_, Error>>()?;
    let mut first = Vec::new();
    for line in lines {
        let row = owner(rows, line).map(|place| (&rows[place].0, declared[place].as_ref()));
        let tests = match row {
            Some((row, _)) if row_id(row) == "fleet-scenarios" => {
                vec![Text::from(printer(line.as_bytes()))]
            }
            Some((row, named)) => {
                let listed = text_list(at(row, &["tests"]));
                let printing: Vec<&Text> = match named {
                    None => Vec::new(),
                    Some(named) => printers_of(named, line)
                        .map_err(|test| refused(unsearched(&row_id(row), line, test)))?
                        .into_iter()
                        .map(|place| &named[place].0)
                        .collect(),
                };
                let printing: Vec<Text> = listed
                    .iter()
                    .filter(|test| printing.contains(test))
                    .cloned()
                    .collect();
                if printing.is_empty() {
                    listed
                } else {
                    printing
                }
            }
            None => Vec::new(),
        };
        match tests
            .iter()
            .find_map(|test| printed.iter().position(|(name, _)| name == test))
        {
            Some(place) => printed[place].1.push(line.clone()),
            None => first.push(line.clone()),
        }
    }
    let mut body: String = first.iter().map(|line| format!("{line}\n")).collect();
    for (name, own) in printed {
        if libtest && !own.is_empty() {
            body.push_str(&format!("test {name} ... {}\n", own[0]));
            body.extend(own[1..].iter().map(|line| format!("{line}\n")));
            body.push_str("ok\n");
        } else {
            body.extend(own.iter().map(|line| format!("{line}\n")));
            body.push_str(&format!("test {name} ... ok\n"));
        }
    }
    Ok(body)
}

fn listing(names: &[Text], header: &str) -> String {
    let mut text = format!("{header}\n");
    text.extend(names.iter().map(|name| format!("{name}: test\n")));
    let plural = if names.len() == 1 { "" } else { "s" };
    text.push_str(&format!("\n{} test{plural}, 0 benchmarks\n", names.len()));
    text
}

/// A qualified test lane's sample run: its target's header, the names its `--list` listing holds, the
/// names its `--ignored` listing holds, and the outcome lines of the tests a run executed with each row's
/// sample lines placed among them.
pub(super) struct LaneRun {
    pub header: String,
    pub listed: Vec<Text>,
    pub ignored: Vec<Text>,
    pub outcomes: String,
}

fn lane_name_of<'a>(declared: &'a Value, lane: &Value) -> Option<&'a str> {
    test_lanes(declared)
        .into_iter()
        .find(|(_, held)| std::ptr::eq(*held, lane))
        .and_then(|(name, _)| name.to_str())
}

/// `lane_run` builds `lane`'s sample run of the tests `ran`, or of its whole selection where `ran` is
/// `None`, with each row's lines taken from `all`: the listing holds the selection, unless the lane runs
/// among its target's ignores, beside the target's declared ignores.
pub(super) fn lane_run(
    top: &Path,
    declared: &Value,
    lane: &Value,
    all: &[(Text, Vec<Text>)],
    ran: Option<&[Text]>,
) -> Result<LaneRun, Error> {
    let krate = at(lane, &["crate"]).and_then(string).unwrap_or_default();
    let target = at(lane, &["target"]).and_then(string).unwrap_or_default();
    let header = match at(&SAMPLES, &["targets", &target]).and_then(string) {
        Some(header) => header,
        None if target == krate.replace('-', "_") => {
            format!("     Running unittests src/lib.rs (target/debug/deps/{target}-0123abcd)")
        }
        None => format!("     Running src/{target}.rs (target/debug/deps/{target}-0123abcd)"),
    };
    let ignored = text_list(at(declared, &["ordinary", &krate, "ignored", &target]));
    let selection = selection_of(lane)?;
    let among = matches!(at(lane, &["ignored"]), Some(Value::Bool(true)));
    let unselected =
        lane_name_of(declared, lane).and_then(|name| at(&SAMPLES, &["unselected", name]));
    let mut listed: Vec<Text> = Vec::new();
    if let Some(unselected) = unselected {
        if matches!(at(unselected, &["required"]), Some(Value::Bool(true))) {
            let required = ["ordinary", &krate, "required", &target, "tests"];
            listed.extend(text_list(at(declared, &required)));
        }
        listed.extend(text_list(at(unselected, &["names"])));
    }
    if !among {
        listed.extend(selection.iter().cloned());
    }
    listed.extend(ignored.iter().cloned());
    let mut seen = HashSet::new();
    listed.retain(|name| seen.insert(name.clone()));
    let rows: Vec<(Value, Vec<Text>)> = lane_rows(lane)
        .iter()
        .map(|row| {
            let id = row_id(row);
            let lines = all
                .iter()
                .find(|(held, _)| *held == id.as_str())
                .map(|(_, lines)| lines.clone())
                .unwrap_or_default();
            (row.clone(), lines)
        })
        .collect();
    let lines: Vec<Text> = rows
        .iter()
        .flat_map(|(_, lines)| lines.iter().cloned())
        .collect();
    let ran = ran.map_or_else(|| selection.clone(), <[Text]>::to_vec);
    let outcomes = placed(&rows, &ran, &lines, libtest_lane(top, lane)?)?;
    Ok(LaneRun {
        header,
        listed,
        ignored,
        outcomes,
    })
}

/// `sampled_runs` judges, for each test lane, a run of its selection that prints every row's sample lines,
/// as `run --cfg qualified --module <lane>` with exit 0 judges it, and names each lane and row the judge
/// leaves uncredited.
pub(super) fn sampled_runs(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let all: Vec<(Text, Vec<Text>)> = row_lines(&loaded.declared)?
        .into_iter()
        .map(|(id, lines)| (id, lines.unwrap_or_default()))
        .collect();
    let mut problems = Vec::new();
    for (lane_name, lane) in test_lanes(&loaded.declared) {
        let sample = lane_run(loaded.top, &loaded.declared, lane, &all, None)?;
        let selected = selection_of(lane)?.len();
        let filtered = sample.listed.len().saturating_sub(selected);
        let header = &sample.header;
        let run = format!(
            "{header}\n\nrunning {selected} tests\n{}\ntest result: ok. {selected} passed; 0 failed; 0 ignored; 0 measured; {filtered} filtered out; finished in 0.79s\n",
            sample.outcomes
        );
        let texts = [
            (PathBuf::from("list.txt"), listing(&sample.listed, header)),
            (
                PathBuf::from("ignored.txt"),
                listing(&sample.ignored, header),
            ),
            (PathBuf::from("run.txt"), run),
        ]
        .map(|(path, text)| (path, normalized(text)));
        let inputs = |path: &Path| -> Result<Cow<'_, Text>, Error> {
            let found = texts.iter().find(|(held, _)| held == path);
            Ok(found.map_or_else(Cow::default, |(_, text)| Cow::Borrowed(text)))
        };
        let args = Args {
            command: Text::from("run"),
            cfg: Text::from("qualified"),
            module: Some(lane_name.clone()),
            crates: Vec::new(),
            targets: Vec::new(),
            arch: None,
            list: texts[0].0.clone(),
            ignored: texts[1].0.clone(),
            output: Some(texts[2].0.clone()),
            outcomes: None,
            exit: Some(0u64.into()),
            today: Text::from("2026-01-01"),
        };
        let declared = Some((&loaded.declared, &loaded.registry));
        let (report, _) = verdict_of_declared(loaded.top, declared, &args, &inputs);
        let credited =
            matches!(at(&report, &["code"]), Some(Value::Integer(code)) if code.to_string() == "0");
        if !credited {
            let reason = integer_text(at(&report, &["reason"]));
            problems.push(text!(
                "the sample run of the qualified lane ",
                lane_name,
                " is not credited: ",
                reason
            ));
        }
        let reported: &[Value] = match at(&report, &["rows"]) {
            Some(Value::Array(rows)) => rows,
            _ => &[],
        };
        let ids: Vec<String> = reported.iter().map(row_id).collect();
        let declared_ids: Vec<String> = lane_rows(lane).iter().map(row_id).collect();
        if credited && ids != declared_ids {
            problems.push(text!(
                "the sample run of the qualified lane ",
                lane_name,
                " reports the rows ",
                crate::python::repr(&Value::Array(
                    ids.iter()
                        .map(|id| Value::String(Text::from(id.as_str())))
                        .collect()
                )),
                ", not its declared rows"
            ));
        }
        for row in reported {
            if !matches!(at(row, &["credited"]), Some(Value::Bool(true))) {
                let id = row_id(row);
                problems.push(text!(
                    "the sample run of the qualified lane ",
                    lane_name,
                    " leaves its row ",
                    id.as_str(),
                    " uncredited"
                ));
            }
        }
    }
    Ok(problems)
}

#[cfg(test)]
#[path = "samples_tests.rs"]
mod tests;
