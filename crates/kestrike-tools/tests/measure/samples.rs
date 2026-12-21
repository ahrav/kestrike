//! `check` validates the golden `samples.jsonl` against the golden workload file and tape.
//! `Samples::read` validates samples from measured runs.

use std::collections::HashMap;

use kestrike_tools::measure::reader::{Value, parse};
use kestrike_tools::measure::workload::Workload;
use kestrike_tools::python::hexdigest;

use super::{golden, package, read};

const PHASES: [&str; 5] = ["load", "steady", "saturation", "restart", "refill"];
const SECOND_US: u64 = 1_000_000;

struct Row {
    line: usize,
    intended: u64,
    start: u64,
    end: u64,
    get: bool,
    key: u64,
    bytes: u64,
    outcome: String,
}

struct Phase {
    name: &'static str,
    line: usize,
    begin: u64,
    command: Option<u64>,
    end: u64,
    rows: Vec<Row>,
}

struct Tape {
    seed: u64,
    class_of: HashMap<u64, usize>,
    /// The offset and the key of each open row.
    open: Vec<(u64, u64)>,
    saturation: Vec<u64>,
}

fn integer(value: &Value, line: usize, what: &str) -> Result<u64, String> {
    match value {
        Value::Integer(value) => Ok(*value),
        other => Err(format!("line {line}: {what} is {other:?}, no integer")),
    }
}

fn text<'v>(value: &'v Value, line: usize, what: &str) -> Result<&'v str, String> {
    match value {
        Value::Text(text) => Ok(text),
        other => Err(format!("line {line}: {what} is {other:?}, no string")),
    }
}

/// `members` requires the object's key sequence to match `keys` exactly.
fn members<'v>(value: &'v Value, line: usize, keys: &[&str]) -> Result<Vec<&'v Value>, String> {
    let Value::Object(members) = value else {
        return Err(format!("line {line}: {value:?} is no object"));
    };
    let found: Vec<&str> = members.iter().map(|(key, _)| key.as_str()).collect();
    if found != keys {
        return Err(format!("line {line}: the keys are {found:?}, not {keys:?}"));
    }
    Ok(members.iter().map(|(_, value)| value).collect())
}

fn lines(text: &str) -> Result<Vec<Value>, String> {
    if !text.ends_with('\n') {
        return Err("the last line has no line feed".to_owned());
    }
    let read = |(at, line): (usize, &str)| {
        let number = at + 1;
        if line.trim() != line {
            return Err(format!(
                "line {number}: white space stands at the line's start or end"
            ));
        }
        parse(line.as_bytes()).map_err(|fault| format!("line {number}: {fault}"))
    };
    text[..text.len() - 1]
        .split('\n')
        .enumerate()
        .map(read)
        .collect()
}

fn tape(text: &str) -> Result<Tape, String> {
    let lines = lines(text)?;
    let header = lines.first().ok_or("the tape is empty")?;
    let seed = match members(header, 1, &["form", "kind", "seed", "workload_sha256"])?[..] {
        [_, _, seed, _] => integer(seed, 1, "the tape's seed")?,
        _ => unreachable!("four keys give four values"),
    };
    let mut tape = Tape {
        seed,
        class_of: HashMap::new(),
        open: Vec::new(),
        saturation: Vec::new(),
    };
    let mut section = "";
    for (at, line) in lines.iter().enumerate().skip(1) {
        let number = at + 1;
        let row = match line {
            Value::Object(members) => {
                section = match members.first() {
                    Some((key, Value::Text(name))) if key == "section" => name,
                    _ => return Err(format!("tape line {number}: no section line")),
                };
                continue;
            }
            Value::Array(row) if row.len() == 5 => row,
            other => return Err(format!("tape line {number}: {other:?} is no row")),
        };
        let key = integer(&row[2], number, "a tape key")?;
        let class = integer(&row[3], number, "a tape class")? as usize;
        if *tape.class_of.entry(key).or_insert(class) != class {
            return Err(format!("tape line {number}: key {key} holds two classes"));
        }
        match section {
            "open" => tape
                .open
                .push((integer(&row[0], number, "an open offset")?, key)),
            "saturation" => tape.saturation.push(key),
            _ => {}
        }
    }
    Ok(tape)
}

fn row(values: &[Value], line: usize) -> Result<Row, String> {
    if values.len() != 7 {
        return Err(format!(
            "line {line}: a row holds {} columns, not 7",
            values.len()
        ));
    }
    let get = match text(&values[3], line, "the op")? {
        "get" => true,
        "fill" => false,
        other => return Err(format!("line {line}: {other:?} is no op")),
    };
    let outcome = text(&values[6], line, "the outcome")?;
    let outcomes: &[&str] = match get {
        true => &["hit", "miss", "refused", "error", "mismatched"],
        false => &["acked", "refused", "error"],
    };
    if !outcomes.contains(&outcome) {
        let op = if get { "get" } else { "fill" };
        return Err(format!("line {line}: {outcome:?} is no outcome of a {op}"));
    }
    let row = Row {
        line,
        intended: integer(&values[0], line, "intended_us")?,
        start: integer(&values[1], line, "start_us")?,
        end: integer(&values[2], line, "end_us")?,
        get,
        key: integer(&values[4], line, "the key")?,
        bytes: integer(&values[5], line, "the bytes")?,
        outcome: outcome.to_owned(),
    };
    if row.intended > row.start {
        return Err(format!("line {line}: intended_us is above start_us"));
    }
    if row.start > row.end {
        return Err(format!("line {line}: start_us is above end_us"));
    }
    Ok(row)
}

fn phase_name(value: &Value, line: usize) -> Result<&str, String> {
    match value {
        Value::Object(members) => match members.first() {
            Some((key, Value::Text(name))) if key == "phase" => Ok(name),
            _ => Err(format!("line {line}: the line names no phase")),
        },
        other => Err(format!(
            "line {line}: {other:?} is no phase line and no row"
        )),
    }
}

fn phases(lines: &[Value]) -> Result<Vec<Phase>, String> {
    let mut phases: Vec<Phase> = Vec::new();
    let mut open = false;
    for (at, line) in lines.iter().enumerate().skip(1) {
        let number = at + 1;
        if let Value::Array(values) = line {
            let Some(phase) = phases.last_mut().filter(|_| open) else {
                return Err(format!("line {number}: a row stands outside a phase"));
            };
            phase.rows.push(row(values, number)?);
            continue;
        }
        let found = phase_name(line, number)?;
        if open {
            let phase = phases.last_mut().expect("an open phase");
            if found != phase.name {
                let name = phase.name;
                return Err(format!("line {number}: names {found} while {name} is open"));
            }
            let values = members(line, number, &["phase", "end_us"])?;
            phase.end = integer(values[1], number, "end_us")?;
            open = false;
            continue;
        }
        let Some(&name) = PHASES.get(phases.len()) else {
            return Err(format!(
                "line {number}: opens {found} behind the five phases"
            ));
        };
        if found != name {
            return Err(format!("line {number}: opens {found} where {name} is next"));
        }
        let commanded = matches!(name, "restart" | "refill");
        let keys: &[&str] = match commanded {
            true => &["phase", "begin_us", "command_us"],
            false => &["phase", "begin_us"],
        };
        let values = members(line, number, keys)?;
        let begin = integer(values[1], number, "begin_us")?;
        let command = match commanded {
            true => Some(integer(values[2], number, "command_us")?),
            false => None,
        };
        if let Some(last) = phases.last().filter(|last| begin < last.end) {
            let last = last.name;
            return Err(format!("line {number}: {name} begins before {last} ends"));
        }
        phases.push(Phase {
            name,
            line: number,
            begin,
            command,
            end: 0,
            rows: Vec::new(),
        });
        open = true;
    }
    match phases.last() {
        Some(phase) if open => Err(format!("the file ends inside {}", phase.name)),
        _ if phases.len() < PHASES.len() => Err(format!(
            "the file holds {} of the five phases",
            phases.len()
        )),
        _ => Ok(phases),
    }
}

fn fault(row: &Row, what: impl std::fmt::Display) -> String {
    format!("line {}: {what}", row.line)
}

/// `acked` maps each key to the earliest `end_us` of its acked fills in the rows read so far.
fn rows_hold(
    phase: &Phase,
    workload: &Workload,
    tape: &Tape,
    acked: &mut HashMap<u64, u64>,
) -> Result<(), String> {
    let name = phase.name;
    let closed = matches!(name, "load" | "saturation" | "refill");
    if phase.end < phase.begin {
        return Err(format!("line {}: {name} ends before it begins", phase.line));
    }
    if phase
        .command
        .is_some_and(|command| command < phase.begin || command > phase.end)
    {
        return Err(format!(
            "line {}: command_us stands outside {name}",
            phase.line
        ));
    }
    let concurrency = workload.concurrency() as usize;
    let (mut most, mut ends) = (0, Vec::new());
    let mut misses: Vec<&Row> = Vec::new();
    for (index, row) in phase.rows.iter().enumerate() {
        if row.intended < phase.begin {
            return Err(fault(row, "the row is timed ahead of its phase's begin_us"));
        }
        if row.end > phase.end {
            return Err(fault(row, "the row ends behind its phase's end_us"));
        }
        if name == "refill" && phase.command.is_some_and(|command| row.start < command) {
            return Err(fault(
                row,
                "the fill starts ahead of its phase's command_us",
            ));
        }
        let flying = |other: &&Row| other.start <= row.start && row.start < other.end;
        let flying = phase.rows.iter().filter(flying).count();
        if flying > concurrency {
            let what =
                format!("{flying} rows are in flight, above the concurrency of {concurrency}");
            return Err(fault(row, what));
        }
        most = flying.max(most);
        let class = tape.class_of.get(&row.key);
        let Some(bytes) = class.and_then(|class| workload.object_bytes().get(*class)) else {
            return Err(fault(row, format!("the tape holds no key {}", row.key)));
        };
        if row.bytes != *bytes {
            return Err(fault(
                row,
                format!("key {} holds {bytes} object bytes", row.key),
            ));
        }
        if closed && row.intended != row.start {
            return Err(fault(
                row,
                "a closed loop issues a row at its intended time",
            ));
        }
        if closed {
            let earliest = ends.iter().enumerate().min_by_key(|(_, end)| **end);
            match earliest.map(|(taken, end)| (taken, *end)) {
                Some((taken, end)) if index >= concurrency && end == row.start => {
                    ends.swap_remove(taken);
                }
                _ if index >= concurrency => {
                    let what = "the row starts at the earliest end that no row has taken";
                    return Err(fault(row, what));
                }
                _ => {}
            }
            ends.push(row.end);
        }
        let op = if row.get { "get" } else { "fill" };
        if matches!(
            (name, row.get),
            ("load" | "refill", true) | ("saturation", false)
        ) {
            return Err(fault(row, format!("{name} holds a {op}")));
        }
        match (row.get, row.outcome.as_str()) {
            (true, "hit") if !acked.get(&row.key).is_some_and(|end| *end <= row.start) => {
                let what = format!("a hit on key {} follows no acked fill of it", row.key);
                return Err(fault(row, what));
            }
            (true, "miss") if !closed => misses.push(row),
            (false, _) if !closed => {
                let same = |miss: &&Row| (miss.key, miss.intended) == (row.key, row.intended);
                let Some(answered) = misses.iter().position(same) else {
                    let what = "the fill answers no miss of its key and intended time";
                    return Err(fault(row, what));
                };
                if misses.remove(answered).end > row.start {
                    return Err(fault(row, "the fill starts before its miss ends"));
                }
            }
            _ => {}
        }
        if !row.get && row.outcome == "acked" {
            let end = acked.entry(row.key).or_insert(row.end);
            *end = row.end.min(*end);
        }
    }
    let later = |miss: &Row| phase.rows.iter().any(|row| row.start >= miss.end);
    if let Some(miss) = misses.iter().find(|miss| name != "restart" || later(miss)) {
        return Err(fault(miss, "the miss has no fill behind it in its phase"));
    }
    if closed && most != concurrency {
        let line = phase.line;
        return Err(format!(
            "line {line}: {name} holds {most} rows in flight at most, not the concurrency of {concurrency}"
        ));
    }
    if name == "saturation" {
        let first = phase.rows.iter().take(concurrency);
        if let Some(row) = first.rev().find(|row| row.start != phase.begin) {
            return Err(fault(
                row,
                "a saturation worker starts at its phase's begin_us",
            ));
        }
        let line = phase.line;
        let span = workload.saturation_s() * SECOND_US;
        let Some(cutoff) = phase.begin.checked_add(span) else {
            return Err(format!("line {line}: begin_us + saturation_s passes u64"));
        };
        if ends.iter().any(|end| *end < cutoff) {
            return Err(format!(
                "line {line}: a saturation worker issues gets up to begin_us + saturation_s"
            ));
        }
        if ends.iter().max() != Some(&phase.end) {
            return Err(format!(
                "line {line}: saturation ends at the end of its last get"
            ));
        }
    }
    let fills = phase.rows.iter().filter(|row| !row.get);
    let mut fills: Vec<u64> = fills.map(|row| row.key).collect();
    let population: Vec<u64> = (0..workload.population_objects()).collect();
    match name {
        "load" if fills != population => {
            Err("load fills each key of the population once in order".to_owned())
        }
        "refill" => {
            fills.dedup();
            match fills == population {
                true => Ok(()),
                false => Err("refill attempts each key of the population in order".to_owned()),
            }
        }
        _ => Ok(()),
    }
}

fn replay_holds(phase: &Phase, tape: &Tape, rows: u64, origin: u64) -> Result<(), String> {
    let name = phase.name;
    let gets: Vec<&Row> = phase.rows.iter().filter(|row| row.get).collect();
    let open = tape
        .open
        .get(..rows as usize)
        .ok_or("the open section is too short")?;
    let keys: Vec<u64> = open.iter().map(|row| row.1).collect();
    if gets.iter().map(|row| row.key).collect::<Vec<u64>>() != keys {
        return Err(format!(
            "{name} replays the open section's first {rows} rows: {keys:?}"
        ));
    }
    for (get, (offset, _)) in gets.iter().zip(open) {
        if origin.checked_add(*offset) != Some(get.intended) {
            let what = format!("the get is intended at {origin} plus its tape offset {offset}");
            return Err(fault(get, what));
        }
    }
    Ok(())
}

fn saturation_holds(phase: &Phase, tape: &Tape, seconds: u64) -> Result<(), String> {
    let keys: Vec<u64> = phase.rows.iter().map(|row| row.key).collect();
    let cycle = tape.saturation.iter().cycle().take(keys.len());
    if keys != cycle.copied().collect::<Vec<u64>>() {
        return Err("saturation reads its section in a cycle".to_owned());
    }
    if keys.len() <= tape.saturation.len() {
        return Err("saturation passes the end of its section".to_owned());
    }
    let Some(cutoff) = phase.begin.checked_add(seconds * SECOND_US) else {
        let line = phase.line;
        return Err(format!("line {line}: begin_us + saturation_s passes u64"));
    };
    match phase.rows.iter().find(|row| row.start >= cutoff) {
        Some(row) => Err(fault(
            row,
            "the get starts at or past begin_us + saturation_s",
        )),
        None => Ok(()),
    }
}

fn restart_holds(phase: &Phase, tape: &Tape, rows: u64, seconds: u64) -> Result<(), String> {
    let command = phase.command.expect("the restart phase holds command_us");
    replay_holds(phase, tape, rows, command)?;
    let Some(cutoff) = command.checked_add(seconds * SECOND_US) else {
        let line = phase.line;
        return Err(format!(
            "line {line}: command_us + restart_span_s passes u64"
        ));
    };
    match phase.rows.iter().find(|row| row.start >= cutoff) {
        Some(row) => Err(fault(
            row,
            "the row starts at or past command_us + restart_span_s",
        )),
        None => Ok(()),
    }
}

/// `tape_text` must contain the replay tape for the workload in `made` and the seed in the `samples`
/// header.
fn check(samples: &str, made: &[u8], tape_text: &str) -> Result<(), String> {
    let workload = Workload::read(made).map_err(|refusal| refusal.to_string())?;
    let tape = tape(tape_text)?;
    let lines = lines(samples)?;
    let header = lines.first().ok_or("the samples file is empty")?;
    let values = members(
        header,
        1,
        &["form", "kind", "seed", "workload_sha256", "run"],
    )?;
    if integer(values[0], 1, "form")? != 1 {
        return Err("line 1: the form is 1".to_owned());
    }
    if text(values[1], 1, "kind")? != workload.kind() {
        return Err(format!(
            "line 1: the kind is the workload's, {:?}",
            workload.kind()
        ));
    }
    if integer(values[2], 1, "seed")? != tape.seed {
        return Err(format!("line 1: the seed is the tape's, {}", tape.seed));
    }
    if text(values[3], 1, "workload_sha256")? != hexdigest(made) {
        return Err("line 1: workload_sha256 is the digest of the workload file".to_owned());
    }
    text(values[4], 1, "run")?;
    let phases = phases(&lines)?;
    let mut acked = HashMap::new();
    for phase in &phases {
        rows_hold(phase, &workload, &tape, &mut acked)?;
    }
    let [_, steady, saturation, restart, _] = &phases[..] else {
        unreachable!("phases returns the five phases");
    };
    let rate = workload.requests_per_second();
    replay_holds(steady, &tape, rate * workload.steady_s(), steady.begin)?;
    saturation_holds(saturation, &tape, workload.saturation_s())?;
    let span = workload.restart_span_s();
    restart_holds(restart, &tape, rate * span, span)
}

fn golden_text(name: &str) -> String {
    String::from_utf8(read(&golden(name))).expect("UTF-8")
}

fn checked(samples: &str) -> Result<(), String> {
    let made = read(&golden("workload.json"));
    check(samples, &made, &golden_text("tape.jsonl"))
}

#[test]
fn the_golden_samples_file_holds_the_samples_form_and_replays_the_golden_tape() {
    assert_eq!(checked(&golden_text("samples.jsonl")), Ok(()));
}

const MISS: &str = "[6333333,6333337,6333617,\"get\",8,1048576,\"miss\"]\n";
const FILL: &str = "[6333333,6333627,6334517,\"fill\",8,1048576,\"acked\"]\n";
const LAST_FILL: &str = "[12402560,12402560,12403360,\"fill\",7,1048576,\"acked\"]\n";
const LAST_REPLAY: &str = "[11866716,11866720,11867000,\"get\",1,1048576,\"hit\"]\n";
const LOAD_END: &str = "{\"phase\":\"load\",\"end_us\":5003600}\n";
const REFILL_BEGIN: &str = "{\"phase\":\"refill\",\"begin_us\":12400000,\"command_us\":12400040}\n";
const REFILL_END: &str = "{\"phase\":\"refill\",\"end_us\":12410000}\n";

/// Each entry introduces one fault in `samples.jsonl`. Each `from` string must occur exactly once in
/// that file.
#[rustfmt::skip]
const FAULTS: &[(&[(&str, &str)], &str)] = &[
    (&[(r#"{"form":1,"#, r#"{"form":2,"#)], "line 1: the form is 1"),
    (&[(r#","run":"made-run-1""#, "")], "line 1: the keys are"),
    (&[(r#""seed":6"#, r#""seed":5"#)], "line 1: the seed is the tape's, 6"),
    (&[(r#""seed":6,"#, r#""seed":6,"seed":6,"#)], r#"line 1: byte 33: the key "seed" repeats"#),
    (&[(r#""kind":"made""#, r#""kind":"other""#)], "line 1: the kind is the workload's"),
    (&[(r#""run":"made-run-1""#, r#""run":7"#)], "line 1: run is Integer(7), no string"),
    (&[(r#"{"phase":"steady","begin"#, r#"{"phase":"saturation","begin"#)], "line 12: opens saturation where steady is next"),
    (&[(r#"{"phase":"load","begin_us":5000000}"#, "{\"phase\":\"load\",\"begin_us\":5000000}\n{\"phase\":\"load\",\"begin_us\":5000001}")], "line 3: the keys are"),
    (&[(REFILL_END, "")], "the file ends inside refill"),
    (&[(REFILL_BEGIN, ""), (REFILL_END, "")], "line 46: a row stands outside a phase"),
    (&[(LOAD_END, "{\"phase\":\"load\",\"end_us\":5003600}\n[5003610,5003610,5003620,\"fill\",0,1048576,\"acked\"]\n")], "line 12: a row stands outside a phase"),
    (&[(LOAD_END, "{\"phase\":\"steady\",\"end_us\":5003600}\n")], "line 11: names steady while load is open"),
    (&[(LOAD_END, "{\"phase\":\"load\",\"end_us\":5003600,\"begin_us\":5000000}\n")], "line 11: the keys are"),
    (&[(LOAD_END, "{\"phase\":\"load\",\"end_us\":5003600} \n")], "line 11: white space stands at the line's start or end"),
    (&[(LOAD_END, "{\"phase\":\"load\",\"end_us\":5003600}\n\t")], "line 12: white space stands at the line's start or end"),
    (&[(REFILL_END, r#"{"phase":"refill","end_us":12410000}"#)], "the last line has no line feed"),
    (&[(r#""begin_us":5000000}"#, r#""begin_us":5000000,"note":1}"#)], "line 2: the keys are"),
    (&[(r#""begin_us":6000000}"#, r#""begin_us":6000000,"command_us":6000000}"#)], "line 12: the keys are"),
    (&[(r#""begin_us":6000000}"#, r#""begin_us":5003000}"#)], "line 12: steady begins before load ends"),
    (&[(r#","begin_us":8100000}"#, "}")], "line 22: the keys are"),
    (&[(r#","command_us":9200050}"#, "}")], "line 34: the keys are"),
    (&[(r#""command_us":9200050}"#, r#""command_us":"x"}"#)], r#"line 34: command_us is Text("x"), no integer"#),
    (&[(r#""command_us":9200050}"#, r#""command_us":9100000}"#)], "line 34: command_us stands outside restart"),
    (&[(r#""begin_us":9200000,"#, r#""begin_us":9000000,"#)], "line 34: restart begins before saturation ends"),
    (&[(REFILL_END, "{\"phase\":\"refill\",\"end_us\":12300000}\n")], "line 46: refill ends before it begins"),
    (&[(r#"5000890,"fill",0,1048576,"acked"]"#, r#"5000890,"fill",0,1048576]"#)], "line 3: a row holds 6 columns, not 7"),
    (&[(r#"[5000000,5000000,5000890,"fill",0,1048576,"acked"]"#, r#"[5000000,5000000,5000890,"fill",0,1048576,"hit"]"#)], r#"line 3: "hit" is no outcome of a fill"#),
    (&[(r#"[5000000,5000000,5000890,"fill",0,1048576,"acked"]"#, r#"[5000000,5000000,5000890,"fill",0,1048576,"mismatched"]"#)], r#"line 3: "mismatched" is no outcome of a fill"#),
    (&[(r#"[5000000,5000000,5000890,"fill",0,1048576,"acked"]"#, r#"[5000000,5000000,5000890,"get",0,1048576,"miss"]"#)], "line 3: load holds a get"),
    (&[("[5000000,5000000,5000890,", "[5000000.5,5000001,5000890,")], r#"line 3: intended_us is Decimal("5000000.5"), no integer"#),
    (&[("[5000010,5000010,5000900,", "[5000009,5000010,5000900,")], "line 4: a closed loop issues a row at its intended time"),
    (&[("[5000010,5000010,5000900,", "\n[5000010,5000010,5000900,")], "line 4: byte 0: the input ends before a whole value"),
    (&[(r#"5000890,"fill",0,"#, r#"5000890,"fill",1,"#), (r#"5000900,"fill",1,"#, r#"5000900,"fill",0,"#)], "load fills each key of the population once in order"),
    (&[("[5000890,5000890,5001780,", "[5000880,5000880,5001780,")], "line 5: 3 rows are in flight, above the concurrency of 2"),
    (&[("[5000890,5000890,5001780,", "[5000895,5000895,5001780,")], "line 5: the row starts at the earliest end that no row has taken"),
    (&[(r#""command_us":12400040}"#, r#""command_us":12405000}"#)], "line 47: the fill starts ahead of its phase's command_us"),
    (&[("[5002680,5002680,5003570,", "[5003560,5003560,5004450,"), (LOAD_END, "{\"phase\":\"load\",\"end_us\":5004450}\n")], "line 10: the row starts at the earliest end that no row has taken"),
    (&[("[12402560,12402560,12403360,", "[12403300,12403300,12404100,")], "line 55: the row starts at the earliest end that no row has taken"),
    (&[(r#"6000284,"get",4,"#, r#"6000284,"read",4,"#)], r#"line 13: "read" is no op"#),
    (&[(r#"6000284,"get",4,1048576,"hit"]"#, r#"6000284,"get",4,1048576,"acked"]"#)], r#"line 13: "acked" is no outcome of a get"#),
    (&[(r#"6000284,"get",4,1048576,"#, r#"6000284,"get",4,4096,"#)], "line 13: key 4 holds 1048576 object bytes"),
    (&[(r#"6000284,"get",4,"#, r#"6000284,"get","4","#)], r#"line 13: the key is Text("4"), no integer"#),
    (&[(r#"6000284,"get",4,"#, r#"6000284,"get",11,"#)], "line 13: the tape holds no key 11"),
    (&[("[6000000,6000004,", "[6000005,6000004,")], "line 13: intended_us is above start_us"),
    (&[("[6000000,6000004,", "[5999999,6000004,")], "line 13: the row is timed ahead of its phase's begin_us"),
    (&[("[8100000,8100000,8300000,", "[8099000,8099000,8300000,")], "line 23: the row is timed ahead of its phase's begin_us"),
    (&[("[6666666,6666670,6666950,", "[6666666,6666960,6666950,")], "line 16: start_us is above end_us"),
    (&[("[6666666,6666670,6666950,", "[6666667,6666670,6666950,")], "line 16: the get is intended at 6000000 plus its tape offset 666666"),
    (&[(r#"6666950,"get",0,"#, r#"6666950,"get",1,"#)], "steady replays the open section's first 6 rows"),
    (&[("[7666666,7666960,7667010,", "[7666666,7666960,8000001,")], "line 20: the row ends behind its phase's end_us"),
    (&[("[6333333,6333627,", "[6333334,6333627,")], "line 15: the fill answers no miss of its key and intended time"),
    (&[(r#"6334517,"fill",8,"#, r#"6334517,"fill",9,"#)], "line 15: the fill answers no miss of its key and intended time"),
    (&[(FILL, "[6333333,6333627,6334517,\"fill\",8,1048576,\"acked\"]\n[6333333,6334527,6335417,\"fill\",8,1048576,\"acked\"]\n")], "line 16: the fill answers no miss of its key and intended time"),
    (&[("[6333333,6333627,", "[6333333,6333600,")], "line 15: the fill starts before its miss ends"),
    (&[(FILL, "")], "line 14: the miss has no fill behind it in its phase"),
    (&[("[10866716,10867010,10867900,\"fill\",9,1048576,\"acked\"]\n", "")], "line 40: the miss has no fill behind it in its phase"),
    (&[(MISS, "[6333333,6333337,6333617,\"get\",8,1048576,\"hit\"]\n"), (FILL, "")], "line 14: a hit on key 8 follows no acked fill of it"),
    (&[("[10866716,10866720,10867000,\"get\",9,1048576,\"miss\"]\n[10866716,10867010,10867900,\"fill\",9,1048576,\"acked\"]\n", "[10866716,10866720,10867000,\"get\",9,1048576,\"hit\"]\n")], "line 40: a hit on key 9 follows no acked fill of it"),
    (&[(r#"9100000,"get",7,"#, r#"9100000,"get",2,"#)], "saturation reads its section in a cycle"),
    (&[("{\"phase\":\"saturation\",\"end_us\":9100000}\n", "[9100000,9100000,9150000,\"get\",7,1048576,\"hit\"]\n[9100000,9100000,9150000,\"get\",2,1048576,\"hit\"]\n{\"phase\":\"saturation\",\"end_us\":9150000}\n")], "line 33: the get starts at or past begin_us + saturation_s"),
    (&[("[9866716,9950280,9950560,", "[9866716,9950020,9950560,")], "line 37: 3 rows are in flight, above the concurrency of 2"),
    (&[(LAST_REPLAY, "")], "restart replays the open section's first 9 rows"),
    (&[(LAST_REPLAY, "[11866716,12200050,12200330,\"get\",1,1048576,\"hit\"]\n")], "line 44: the row starts at or past command_us + restart_span_s"),
    (&[(r#"[12400100,12400100,12400900,"fill",0,1048576,"acked"]"#, r#"[12400100,12400100,12400900,"get",0,1048576,"miss"]"#)], "line 47: refill holds a get"),
    (&[(LAST_FILL, "")], "refill attempts each key of the population in order"),
];

#[test]
fn each_fault_planted_in_the_golden_samples_file_fails_its_own_check() {
    let golden = golden_text("samples.jsonl");
    let digest = hexdigest(&read(&super::golden("workload.json")));
    assert_eq!(golden.matches(&digest).count(), 1);
    let flipped = |digit: &str| if digit == "0" { "1" } else { "0" };
    let first = format!("{}{}", flipped(&digest[..1]), &digest[1..]);
    let last = format!("{}{}", &digest[..63], flipped(&digest[63..]));
    for other in [first, last] {
        assert_eq!(other.len(), 64);
        let fault = "line 1: workload_sha256 is the digest of the workload file".to_owned();
        assert_eq!(checked(&golden.replacen(&digest, &other, 1)), Err(fault));
    }
    for (edits, expected) in FAULTS {
        let mut text = golden.clone();
        for (from, to) in *edits {
            assert_eq!(text.matches(from).count(), 1, "{from:?} stands once");
            text = text.replacen(from, to, 1);
        }
        let fault = checked(&text).expect_err(expected);
        assert!(
            fault.contains(expected),
            "{fault}, where the plant is {expected}"
        );
    }
    let error = r#"11200334,"get",4,1048576,"error"]"#;
    assert_eq!(golden.matches(error).count(), 1);
    let mismatched = golden.replacen(error, r#"11200334,"get",4,1048576,"mismatched"]"#, 1);
    assert_eq!(checked(&mismatched), Ok(()), "a get may end mismatched");
    let still = retimed(&golden, "load", |_, _| [5_000_000; 3], None);
    let fault = "line 2: load holds 0 rows in flight at most, not the concurrency of 2".to_owned();
    assert_eq!(checked(&still), Err(fault));
    let four = golden.split_once(REFILL_BEGIN).expect("a refill phase").0;
    let fault = "the file holds 4 of the five phases".to_owned();
    assert_eq!(checked(four), Err(fault));
    let fault = "line 1: white space stands at the line's start or end".to_owned();
    assert_eq!(checked(&golden.replace('\n', "\r\n")), Err(fault));
}

fn retimed(
    golden: &str,
    phase: &str,
    row_times: impl Fn(usize, [u64; 3]) -> [u64; 3],
    phase_end: Option<u64>,
) -> String {
    let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\"");
    let (mut inside, mut index) = (false, 0);
    let mut out = String::new();
    for line in golden.lines() {
        match line.strip_prefix('[') {
            Some(row) if inside => {
                let parts: Vec<&str> = row.splitn(4, ',').collect();
                let old = [0, 1, 2].map(|at| parts[at].parse().expect("a time"));
                let [intended, start, end] = row_times(index, old);
                out.push_str(&format!("[{intended},{start},{end},{}\n", parts[3]));
                index += 1;
            }
            None if inside => {
                inside = false;
                match phase_end {
                    Some(end) => {
                        out.push_str(&format!("{{\"phase\":\"{phase}\",\"end_us\":{end}}}\n"))
                    }
                    None => out.push_str(&format!("{line}\n")),
                }
            }
            _ => {
                inside = line.starts_with(&opening);
                out.push_str(&format!("{line}\n"));
            }
        }
    }
    assert!(index > 0, "{phase} holds rows");
    out
}

#[test]
fn a_replay_moved_as_a_whole_fails_against_its_phase_origin() {
    let golden = golden_text("samples.jsonl");
    for (phase, delta, fault) in [
        (
            "steady",
            100,
            "line 13: the get is intended at 6000000 plus its tape offset 0",
        ),
        (
            "restart",
            300_000,
            "line 35: the get is intended at 9200050 plus its tape offset 0",
        ),
    ] {
        let moved = retimed(
            &golden,
            phase,
            |_, times| times.map(|time| time + delta),
            None,
        );
        assert_eq!(checked(&moved), Err(fault.to_owned()), "{phase}");
    }
}

#[test]
fn a_restart_get_issued_one_microsecond_ahead_of_the_cutoff_passes() {
    let golden = golden_text("samples.jsonl");
    let late = "[11866716,12200049,12200329,\"get\",1,1048576,\"hit\"]\n";
    assert_eq!(golden.matches(LAST_REPLAY).count(), 1);
    assert_eq!(checked(&golden.replacen(LAST_REPLAY, late, 1)), Ok(()));
    let miss = "[11866716,12200049,12200329,\"get\",1,1048576,\"miss\"]\n";
    assert_eq!(checked(&golden.replacen(LAST_REPLAY, miss, 1)), Ok(()));
    let fill = "[11866716,12200329,12200500,\"fill\",1,1048576,\"acked\"]\n";
    let filled = golden.replacen(LAST_REPLAY, &format!("{miss}{fill}"), 1);
    let fault = "line 45: the row starts at or past command_us + restart_span_s".to_owned();
    assert_eq!(checked(&filled), Err(fault));
}

#[test]
fn a_saturation_phase_that_leaves_its_closed_loop_idle_fails() {
    let golden = golden_text("samples.jsonl");
    let begin = 8_100_000;
    for (workers, get_us, end, fault) in [
        (2, 200_000, 9_100_000, None),
        (
            2,
            300,
            9_100_000,
            Some("line 22: a saturation worker issues gets up to begin_us + saturation_s"),
        ),
        (
            2,
            160_000,
            8_900_000,
            Some("line 22: a saturation worker issues gets up to begin_us + saturation_s"),
        ),
        (
            1,
            100_000,
            9_100_000,
            Some("line 25: the row starts at the earliest end that no row has taken"),
        ),
    ] {
        let times = |row: usize, _| {
            let start = begin + (row / workers) as u64 * get_us;
            [start, start, start + get_us]
        };
        let text = retimed(&golden, "saturation", times, Some(end));
        let expected = fault.map_or(Ok(()), |fault| Err(fault.to_owned()));
        assert_eq!(
            checked(&text),
            expected,
            "{workers} workers, gets of {get_us} us"
        );
    }
    let last = "[8900000,8900000,9100000,\"get\",7,1048576,\"hit\"]\n[8900000,8900000,9100000,\"get\",1,1048576,\"hit\"]\n";
    assert_eq!(golden.matches(last).count(), 1);
    let quarters = |row: usize, _| {
        let start = begin + (row / 2) as u64 * 250_000;
        [start, start, start + 250_000]
    };
    let eight = retimed(&golden.replacen(last, "", 1), "saturation", quarters, None);
    let fault = "saturation passes the end of its section".to_owned();
    assert_eq!(checked(&eight), Err(fault));
    let late = |row: usize, times| match row {
        1 => [8_200_000, 8_200_000, 8_350_000],
        _ => times,
    };
    let fault = "line 24: a saturation worker starts at its phase's begin_us".to_owned();
    assert_eq!(
        checked(&retimed(&golden, "saturation", late, None)),
        Err(fault)
    );
    let early = |row: usize, times| match row {
        9 => [8_900_000, 8_900_000, 9_000_000],
        _ => times,
    };
    let fault = "line 22: a saturation worker issues gets up to begin_us + saturation_s".to_owned();
    assert_eq!(
        checked(&retimed(&golden, "saturation", early, None)),
        Err(fault)
    );
    let same = |_: usize, times| times;
    let open = retimed(&golden, "saturation", same, Some(9_100_500));
    let fault = "line 22: saturation ends at the end of its last get".to_owned();
    assert_eq!(checked(&open), Err(fault));
    let apart = |row: usize, times| match row {
        9 => [8_900_000, 8_900_000, 9_100_001],
        _ => times,
    };
    let apart = retimed(&golden, "saturation", apart, Some(9_100_001));
    assert_eq!(checked(&apart), Ok(()));
}

#[test]
fn a_row_of_no_length_beside_two_workers_is_in_flight_at_no_instant() {
    let mut text = golden_text("samples.jsonl");
    for (from, to) in [
        (
            "[12400910,12400910,12400960,",
            "[12400910,12400910,12400910,",
        ),
        (
            "[12400960,12400960,12401760,",
            "[12400910,12400910,12401710,",
        ),
        (
            "[12401760,12401760,12402560,",
            "[12401710,12401710,12402510,",
        ),
        (
            "[12402560,12402560,12403360,",
            "[12402510,12402510,12403310,",
        ),
    ] {
        assert_eq!(text.matches(from).count(), 1, "{from:?} stands once");
        text = text.replacen(from, to, 1);
    }
    assert_eq!(checked(&text), Ok(()));
}

#[test]
fn a_sum_of_times_past_u64_is_a_fault_with_its_line() {
    let top = u64::MAX;
    let tape = Tape {
        seed: 6,
        class_of: HashMap::new(),
        open: vec![(0, 4), (1, 4)],
        saturation: Vec::new(),
    };
    let get = |line: usize| Row {
        line,
        intended: top,
        start: top,
        end: top,
        get: true,
        key: 4,
        bytes: 1,
        outcome: "hit".to_owned(),
    };
    let restart = Phase {
        name: "restart",
        line: 2,
        begin: top,
        command: Some(top),
        end: top,
        rows: vec![get(3), get(4)],
    };
    let fault = format!("line 4: the get is intended at {top} plus its tape offset 1");
    assert_eq!(replay_holds(&restart, &tape, 2, top), Err(fault));
    let saturation = Phase {
        name: "saturation",
        line: 2,
        begin: top - 10,
        command: None,
        end: top,
        rows: vec![get(3), get(4)],
    };
    let cycle = Tape {
        saturation: vec![4],
        ..tape
    };
    let fault = "line 2: begin_us + saturation_s passes u64".to_owned();
    assert_eq!(saturation_holds(&saturation, &cycle, 1), Err(fault));
    let tape = cycle;
    let fault = "line 2: command_us + restart_span_s passes u64".to_owned();
    let one = Phase {
        rows: vec![get(3)],
        ..restart
    };
    assert_eq!(restart_holds(&one, &tape, 1, 1), Err(fault));
}

#[test]
fn the_present_reader_reads_the_rig_s_merge_of_two_copies_of_the_golden_file_as_one_run() {
    use kestrike_tools::measure::samples::{PHASES, Samples};
    let cell = "../kestrike/src/storage/device/spdk/hardware_tests/cell/fixtures/merged.jsonl";
    let merged = Samples::read(&read(&package().join(cell))).expect("the merged file reads");
    let one = Samples::read(&read(&golden("samples.jsonl"))).expect("the golden file reads");
    assert_eq!(merged.header(), one.header());
    assert_eq!(merged.phases().len(), PHASES.len());
    for (both, alone) in merged.phases().iter().zip(one.phases()) {
        assert_eq!(both.name(), alone.name());
        let bounds = |phase: &kestrike_tools::measure::samples::Phase| {
            (phase.begin_us(), phase.command_us(), phase.end_us())
        };
        assert_eq!(bounds(both), bounds(alone));
        let twice = [alone.rows(), alone.rows()].concat();
        assert_eq!(both.rows(), twice.as_slice(), "{:?}", both.name());
    }
}
