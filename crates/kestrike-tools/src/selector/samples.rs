//! `samples` prints the sample lines of each row of each qualified test lane, the lines a passing run of
//! the row's tests prints, as one JSON object by row id in the inventory's order. The rows' lines stand in
//! `samples.json` beside this file, the one home a writer of a qualified row edits; the rows
//! `history-cohorts` and `fleet-scenarios` take theirs from the declared inventory, one line for each
//! member, and for the fleet's scenarios the run line of each member and of each hostile entry on roots
//! 1 to 16 with the three closing lines.
//!
//! Two rules of `check` read the samples: the rows of the test lanes and the rows with sample lines are
//! one set, and the judge credits each lane's run that prints its rows' sample lines.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::check::{Loaded, at, names, string};
use super::command::{Args, STREAM_FAILED, answered, load_declared, stopped, verdict, written};
use super::{Error, Pattern, Refusal, TOOL_FAILURE, libtest_lane, selection_of};
use crate::args::{Kind, Opt, Prefixes, Reader};
use crate::json::{self, Object, Value};
use crate::text::{Text, text};

const HELP: &str = concat!(
    "usage: select-tests samples [-h]\n\n",
    "Print the sample lines of each qualified test row, by row id.\n\n",
    "optional arguments:\n",
    "  -h, --help  show this help message and exit\n",
);

const OPTIONS: [Opt; 1] = [Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
}];

static SAMPLES: LazyLock<Value> =
    LazyLock::new(|| json::parse(include_str!("samples.json")).expect("the sample lines are JSON"));

const FLIP: &str = "FAIL [a recovery requested a flip with no volume lost] at 1 requests";
const ROOTS: u32 = 16;

pub(super) fn command(
    top: &Path,
    args: &[OsString],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(
        "select-tests samples",
        "usage: select-tests samples [-h]",
        HELP,
        Prefixes::Select,
        &OPTIONS,
    );
    if let Err(exit) = answered(reader.parse(args), out, err) {
        return exit;
    }
    let document = load_declared(top).and_then(|(declared, _)| samples(&declared));
    match document {
        Ok(rows) => {
            let mut object = Object::new();
            for (id, lines) in rows {
                object.insert(
                    id,
                    Value::Array(lines.into_iter().map(Value::String).collect()),
                );
            }
            let line = format!("{}\n", json::line(&Value::Object(object)));
            written(out, &line).map_or(STREAM_FAILED, |()| 0)
        }
        Err(error) => stopped(err, &error),
    }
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
    match at(&SAMPLES, &["rows", id]) {
        Some(Value::Array(lines)) => Some(
            lines
                .iter()
                .filter_map(|line| match line {
                    Value::String(line) => Some(line.clone()),
                    _ => None,
                })
                .collect(),
        ),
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

fn text_list(value: Option<&Value>) -> Vec<Text> {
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

/// `scenario_lines` gives the fleet catalog's lines on a passing run: the run line of each member of the
/// row and of each hostile entry on roots 1 to 16, in that order with each key once, then the count line,
/// the situations line, whose first count makes the counts sum to the situations the run lines reach,
/// and the digests line. A hostile entry's line names its table's verdicts, each `pass` but the foreign
/// registrant's `volume kept`, which carries `FLIP`.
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
    let unread = || refused(Text::from("a fleet scenario's situations are no count"));
    let reach = |key: &Text| -> Result<u64, Error> {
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
            Some(Value::Integer(count)) => count.to_string().parse().map_err(|_| unread()),
            _ => Err(unread()),
        }
    };
    let identity = "f1".repeat(8);
    let mut lines = Vec::new();
    let (mut hostile_runs, mut reached) = (0u64, 0u64);
    for key in &keys {
        let name = scenario_name(key);
        let count = reach(key)?;
        reached += count;
        let shown = count.to_string();
        let outcome = match outcome_of(&name) {
            Some(entry) => {
                hostile_runs += 1;
                let verdicts: Vec<Text> = text_list(at(entry, &["verdicts"]))
                    .iter()
                    .map(|verdict| {
                        let word = if name == "foreign" && *verdict == "volume kept" {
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
                    "; situations ",
                    shown.as_str(),
                    " of ",
                    shown.as_str()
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
                    "; credit pass; situations ",
                    shown.as_str(),
                    " of ",
                    shown.as_str()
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
    let situations = text_list(at(&SAMPLES, &["fleet_situations"]));
    let spread = u64::from(ROOTS) * (situations.len() as u64).saturating_sub(1);
    let first = reached.checked_sub(spread).ok_or_else(|| {
        refused(Text::from(
            "the fleet scenarios reach fewer situations than the line spreads",
        ))
    })?;
    let legal = (keys.len() as u64 - hostile_runs).to_string();
    lines.push(text!("fleet: scenarios: ", legal, " legal runs passed and ", hostile_runs.to_string(), " hostile runs ended in their required outcome on roots 1 to 16, each replayed to an equal report"));
    let counts: Vec<Text> = situations
        .iter()
        .enumerate()
        .map(|(place, name)| {
            text!(
                name,
                " ",
                if place == 0 {
                    first.to_string()
                } else {
                    ROOTS.to_string()
                }
            )
        })
        .collect();
    lines.push(text!(
        "fleet: situations reached: ",
        Text::join(", ", &counts)
    ));
    lines.push(Text::from(
        "fleet: 123 scenario digests of root 1 reported alike by two fresh processes",
    ));
    Ok(lines)
}

/// `samples` returns each test lane row's id with its sample lines, in the inventory's order.
pub(super) fn samples(declared: &Value) -> Result<Vec<(Text, Vec<Text>)>, Error> {
    let mut rows = Vec::new();
    for (_, lane) in test_lanes(declared) {
        for row in lane_rows(lane) {
            let id = row_id(row);
            let lines = match id.as_str() {
                "history-cohorts" => cohort_lines(row),
                "fleet-scenarios" => scenario_lines(row)?,
                other => stored(other).ok_or_else(|| {
                    refused(text!("the qualified row ", other, " has no sample lines"))
                })?,
            };
            rows.push((Text::from(id), lines));
        }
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

/// `sampled_rows` reports each test-lane row without stored sample lines, the rows `history-cohorts` and
/// `fleet-scenarios` aside, and each stored id that matches no test-lane row.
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
    Ok(problems)
}

fn patterns(row: &Value) -> Vec<Text> {
    let mut found = Vec::new();
    if let Some(Value::String(bound)) = at(row, &["bound"]) {
        found.push(bound.clone());
    }
    found.extend(text_list(at(row, &["witnesses"])));
    if let Some(Value::String(member)) = at(row, &["member"]) {
        found.push(member.clone());
    }
    found
}

/// `owner` is the row that prints `line`: the first whose sample lines hold it, else the first whose bound,
/// witness or member pattern finds it.
fn owner<'a>(rows: &'a [(Value, Vec<Text>)], line: &Text) -> Result<Option<&'a Value>, Error> {
    if let Some((row, _)) = rows.iter().find(|(_, lines)| lines.contains(line)) {
        return Ok(Some(row));
    }
    let Some(line) = line.to_str() else {
        return Ok(None);
    };
    for (row, _) in rows {
        for pattern in patterns(row) {
            let Some(pattern) = pattern
                .to_str()
                .and_then(|text| Pattern::compile(text).ok())
            else {
                continue;
            };
            let found = pattern
                .search(line)
                .map_err(|error| Error::Fault(Text::from(error.to_string())))?;
            if found.is_some() {
                return Ok(Some(row));
            }
        }
    }
    Ok(None)
}

fn placed(
    rows: &[(Value, Vec<Text>)],
    ran: &[Text],
    lines: &[Text],
    libtest: bool,
) -> Result<String, Error> {
    let mut printed: Vec<(Text, Vec<Text>)> =
        ran.iter().map(|name| (name.clone(), Vec::new())).collect();
    let mut first = Vec::new();
    for line in lines {
        let tests = owner(rows, line)?
            .map(|row| text_list(at(row, &["tests"])))
            .unwrap_or_default();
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

/// `sampled_runs` judges, for each test lane, a run of its selection that prints every row's sample lines,
/// as `run --cfg qualified --module <lane>` with exit 0 judges it, and names each lane and row the judge
/// leaves uncredited.
pub(super) fn sampled_runs(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let all = samples(&loaded.declared)?;
    let mut problems = Vec::new();
    for (lane_name, lane) in test_lanes(&loaded.declared) {
        let krate = at(lane, &["crate"]).and_then(string).unwrap_or_default();
        let target = at(lane, &["target"]).and_then(string).unwrap_or_default();
        let header = if target == krate.replace('-', "_") {
            format!("     Running unittests src/lib.rs (target/debug/deps/{target}-0123abcd)")
        } else {
            format!("     Running src/{target}.rs (target/debug/deps/{target}-0123abcd)")
        };
        let ignores: Vec<Text> = names(&loaded.declared, &["ordinary", &krate, "ignored", &target])
            .into_iter()
            .map(Text::from)
            .collect();
        let selection = selection_of(lane)?;
        let among = matches!(at(lane, &["ignored"]), Some(Value::Bool(true)));
        let mut listed = if among { Vec::new() } else { selection.clone() };
        listed.extend(ignores.iter().cloned());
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
        let libtest = libtest_lane(loaded.top, lane)?;
        let filtered = listed.len() - selection.len();
        let run = format!(
            "{header}\n\nrunning {} tests\n{}\ntest result: ok. {} passed; 0 failed; 0 ignored; 0 measured; {filtered} filtered out; finished in 0.79s\n",
            selection.len(),
            placed(&rows, &selection, &lines, libtest)?,
            selection.len(),
        );
        let texts = [
            (PathBuf::from("list.txt"), listing(&listed, &header)),
            (PathBuf::from("ignored.txt"), listing(&ignores, &header)),
            (PathBuf::from("run.txt"), run),
        ];
        let inputs = |path: &Path| -> Result<Text, Error> {
            let found = texts
                .iter()
                .find(|(held, _)| held == path)
                .map(|(_, text)| text.as_str());
            Ok(Text::from(found.unwrap_or_default()))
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
            exit: Some(0u64.into()),
            today: Text::from("2026-01-01"),
        };
        let (report, state) = verdict(loaded.top, &args, &inputs);
        if !matches!(at(&report, &["code"]), Some(Value::Integer(code)) if code.to_string() == "0")
        {
            let reason = integer_text(at(&report, &["reason"]));
            problems.push(text!(
                "the sample run of the qualified lane ",
                lane_name,
                " is not credited: ",
                reason
            ));
        }
        for row in &state.rows {
            if !matches!(at(row, &["credited"]), Some(Value::Bool(true))) {
                problems.push(text!(
                    "the sample run of the qualified lane ",
                    lane_name,
                    " leaves its row ",
                    row_id(row).as_str(),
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
