//! For each recorded row, the replay runs `chaos_judges::core::judge` with the family of the row's
//! script and compares the verdict line, the lines on standard error, the exit code and the
//! receipt.
//!
//! The receipt names the tool in `key.command[0]`, holds one member in `key.judge`, the tool's name
//! with the digest of the judges' directory, and names the tool with the package's version in
//! `run.interpreter`; `run.judged` is the time of the replay. The start line names the tool where
//! the script names `python3 -I -B` and its own path. The replay compares the standard-error lines
//! outside the argument reader's usage block.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.

use std::ffi::OsString;
use std::time::{SystemTime, UNIX_EPOCH};

use kestrike_tools::chaos_judges::core::receipt::stamp_at;
use kestrike_tools::chaos_judges::core::{Family, Start, judge};
use kestrike_tools::chaos_judges::{core, ordering, reach};
use kestrike_tools::json::Object;
use kestrike_tools::judges::digest;

use super::support::{
    Outcome, Part, Tree, document, found, items_of, marked, replayed, rules, string, text_of,
    with_exit, with_text,
};

/// Each judge script with the tool name the replay starts its family under.
const TOOLS: [(&str, &str); 6] = [
    ("chaos/judges/core/invariant.py", "chaos-judge-invariant"),
    ("chaos/judges/core/validity.py", "chaos-judge-validity"),
    (
        "chaos/judges/ordering/figure.py",
        "chaos-judge-ordering-figure",
    ),
    (
        "chaos/judges/ordering/validity.py",
        "chaos-judge-ordering-validity",
    ),
    ("chaos/judges/reach/reach.py", "chaos-judge-reach"),
    (
        "chaos/judges/reach/validity.py",
        "chaos-judge-reach-validity",
    ),
];

fn tool_of(row: &Object) -> &'static str {
    let script = text_of(row, "tool");
    let found = TOOLS.iter().find(|(path, _)| *path == script);
    found.map_or_else(|| panic!("{script} is no judge"), |(_, tool)| *tool)
}

fn family_of(row: &Object) -> Box<dyn Family> {
    match text_of(row, "tool") {
        "chaos/judges/core/invariant.py" => Box::new(core::Invariant),
        "chaos/judges/core/validity.py" => Box::new(core::Validity),
        "chaos/judges/ordering/figure.py" => Box::new(ordering::Figure::default()),
        "chaos/judges/ordering/validity.py" => Box::new(ordering::Validity),
        "chaos/judges/reach/reach.py" => Box::new(reach::Reach),
        "chaos/judges/reach/validity.py" => Box::new(reach::Validity),
        other => panic!("{other} is no judge"),
    }
}

fn now() -> String {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH);
    stamp_at(elapsed.expect("the clock stands past the epoch").as_secs())
}

fn judged(tree: &Tree, row: &Object) -> Outcome {
    let start = Start {
        top: &tree.root,
        tool: tool_of(row),
    };
    let words = items_of(row, "args").iter();
    let args: Vec<OsString> = words
        .map(|word| OsString::from(tree.fill(string(word).expect("an argument is text"))))
        .collect();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut family = family_of(row);
    let exit = judge(&start, &args, family.as_mut(), &mut stdout, &mut stderr);
    Outcome {
        stdout,
        stderr,
        exit,
    }
}

/// `start_lines` gives the lines the Rust judge owes for the script's lines on standard error. It
/// drops the lines from `usage: ` up to the script's error line. It expects the error line under
/// the tool's name and the start line with the tool's name where the script names the interpreter
/// and its own path.
fn start_lines(row: &Object, recorded: &str) -> String {
    let (script, tool) = (text_of(row, "tool"), tool_of(row));
    let program = script.rsplit('/').next().unwrap_or(script);
    let error = format!("{program}: error: ");
    let mut owed = String::new();
    let mut usage = false;
    for line in recorded.split_inclusive('\n') {
        usage = (usage || line.starts_with("usage: ")) && !line.starts_with(&error);
        if usage {
            continue;
        }
        match line.strip_prefix(&error) {
            Some(words) => owed.push_str(&format!("{tool}: error: {words}")),
            None => owed.push_str(&line.replace(&format!("python3 -I -B {script}"), tool)),
        }
    }
    owed
}

/// `receipt` gives the receipt the Rust judge owes for the script's receipt `recorded`, with the
/// time of `gave`.
///
/// # Errors
///
/// `receipt` returns `Err` if it cannot extract `run.judged` from `gave`, if the value is not 20
/// bytes long, or if it falls lexicographically outside `since..=now()`.
fn receipt(row: &Object, recorded: &str, gave: &[u8], since: &str) -> Result<String, String> {
    let (script, tool) = (text_of(row, "tool"), tool_of(row));
    let gave = String::from_utf8_lossy(gave);
    let lead = "    \"judged\": \"";
    let judged = gave
        .lines()
        .find_map(|line| line.strip_prefix(lead)?.strip_suffix("\","))
        .ok_or("the receipt holds no judged time")?;
    if judged.len() != 20 || judged < since || judged > now().as_str() {
        return Err(format!(
            "the receipt is judged at {judged}, outside the replay's time"
        ));
    }
    let version = env!("CARGO_PKG_VERSION");
    let digest = digest("chaos_judges").expect("the judges' directory has a digest");
    let mut owed = String::new();
    let mut inside = false;
    for line in recorded.split_inclusive('\n') {
        if line == "    \"judge\": {\n" {
            inside = true;
            owed.push_str(&format!("{line}      \"{tool}\": \"{digest}\"\n"));
        } else if inside {
            inside = line != "    },\n";
            if !inside {
                owed.push_str(line);
            }
        } else if line == format!("      \"{script}\",\n") {
            owed.push_str(&format!("      \"{tool}\",\n"));
        } else if line.starts_with("    \"interpreter\": ") {
            owed.push_str(&format!("    \"interpreter\": \"{tool} {version}\",\n"));
        } else {
            owed.push_str(&line.replace("<time>", judged));
        }
    }
    Ok(owed)
}

/// The Rust judge and the script give different answers for these rules. When a run record's
/// numeric `scenario` equals a ledger row's `id`, the Rust judge finds no matching scenario row.
/// The script finds the matching ledger row but fails to report it. The script's argument reader
/// takes `-h` as an unrecognized argument; the Rust judge treats `-h` as a request for help.
/// `replay` requires each matching row to differ from its recorded answer.
const STATED: [&str; 2] = ["ledger scenario id a number equal", "form short help"];

/// `adapter` returns a closure that computes the expected text for each recorded part, for a
/// replay that started at `since`.
fn adapter(since: &str) -> impl Fn(&Object, Part<'_>, String, &[u8]) -> Result<String, String> {
    move |row, part, recorded, gave| {
        let rules = rules(row, &["receipt", "start"]);
        let owed = match part {
            Part::Stderr if rules.contains(&"start") => start_lines(row, &recorded),
            Part::File(_) if rules.contains(&"receipt") => receipt(row, &recorded, gave, since)?,
            _ => recorded,
        };
        Ok(marked(&rules, owed, gave))
    }
}

fn replay(name: &'static str) {
    let (document, rows) = document(name);
    let since = now();
    let stated = |row: &&Object| STATED.contains(&text_of(row, "rule"));
    let stated: Vec<&str> = document
        .rows()
        .filter(stated)
        .map(|row| text_of(row, "id"))
        .collect();
    assert_eq!(stated.len(), STATED.len(), "{name}: {stated:?}");
    let executed = replayed(&document, &stated, &judged, &adapter(&since));
    assert_eq!(executed, rows);
}

#[test]
fn the_core_validity_judge_gives_each_recorded_row() {
    replay("judge_core_validity_recorded.json");
}

#[test]
fn the_core_invariant_judge_gives_each_recorded_row() {
    replay("judge_core_invariant_recorded.json");
}

#[test]
fn the_ordering_validity_judge_gives_each_recorded_row() {
    replay("judge_ordering_validity_recorded.json");
}

#[test]
fn the_ordering_figure_judge_gives_each_recorded_row() {
    replay("judge_ordering_figure_recorded.json");
}

#[test]
fn the_reach_validity_judge_gives_each_recorded_row() {
    replay("judge_reach_validity_recorded.json");
}

#[test]
fn the_reach_judge_gives_each_recorded_row() {
    replay("judge_reach_reach_recorded.json");
}

#[test]
fn an_altered_verdict_and_a_removed_refusal_make_the_replay_fail() {
    let since = now();
    let adapt = adapter(&since);
    for name in [
        "judge_core_validity_recorded.json",
        "judge_ordering_figure_recorded.json",
        "judge_reach_reach_recorded.json",
    ] {
        let (document, _) = document(name);
        let first = |want: &dyn Fn(&Object) -> bool| {
            let row = document.rows().find(|row| want(row));
            row.unwrap_or_else(|| panic!("{name} holds a row of each kind"))
        };
        let held = first(&|row| text_of(row, "stdout").contains(": held: "));
        assert_eq!(found(&document, held, &judged, &adapt), [""; 0], "{name}");
        let line = text_of(held, "stdout").replace(": held: ", ": broken: ");
        let differences = found(
            &document,
            &with_text(held, "stdout", &line),
            &judged,
            &adapt,
        );
        assert!(
            differences.iter().any(|one| one.starts_with("stdout: ")),
            "{name}: {differences:?}"
        );
        let refused = first(&|row| text_of(row, "rule") == "form no arguments");
        assert_eq!(
            found(&document, refused, &judged, &adapt),
            [""; 0],
            "{name}"
        );
        let silent = with_exit(&with_text(refused, "stderr", ""), 0);
        let differences = found(&document, &silent, &judged, &adapt);
        assert!(
            differences.iter().any(|one| one.starts_with("stderr: ")),
            "{name}: {differences:?}"
        );
        assert!(
            differences.iter().any(|one| one.starts_with("exit: ")),
            "{name}: {differences:?}"
        );
        let worded = first(&|row| rules(row, &["receipt", "start"]).contains(&"through Error: "));
        assert_eq!(found(&document, worded, &judged, &adapt), [""; 0], "{name}");
        let line = text_of(worded, "stdout").replace(": invalid: ", ": held: ");
        let differences = found(
            &document,
            &with_text(worded, "stdout", &line),
            &judged,
            &adapt,
        );
        assert!(
            differences.iter().any(|one| one.starts_with("stdout: ")),
            "{name}: {differences:?}"
        );
    }
}
