//! For each recorded row, the replay runs `chaos_judges::core::judge` with the family of the row's
//! script and compares the verdict line, the lines on standard error, the exit code and the
//! receipt.
//!
//! The receipt names the tool in `key.command[0]`, holds one member in `key.judge`, the tool's name
//! with the digest of the judges' directory, and names the tool with the package's version in
//! `run.interpreter`; `run.judged` is the time of the replay. The replay starts each family under
//! its script's file name, the program name of the script's argument reader. The start line names
//! that name where the script names `python3 -I -B` and its own path; every other line on standard
//! error is the script's.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.

use std::ffi::OsString;
use std::time::{SystemTime, UNIX_EPOCH};

use kestrike_tools::chaos_judges::core::receipt::stamp_at;
use kestrike_tools::chaos_judges::core::{Family, Start, judge_within};
use kestrike_tools::chaos_judges::{core, ordering, reach};
use kestrike_tools::json::Object;
use kestrike_tools::judges::digest;

use super::support::{
    Outcome, Part, Tree, document, found, items_of, replayed, rules, string, text_of, with_exit,
    with_text,
};

/// The width the recorder's argument reader wrapped a usage block at: two columns short of 80,
/// with no `COLUMNS` and no terminal on standard output.
const WIDTH: usize = 78;

/// `tool_of` gives the file name of the row's script, the tool name the replay starts the row's
/// family under.
fn tool_of(row: &Object) -> &str {
    let script = text_of(row, "tool");
    script.rsplit('/').next().unwrap_or(script)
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

pub(super) fn now() -> String {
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
    let compiled = || {
        Ok(digest("chaos_judges")
            .expect("the judges' directory has a digest")
            .to_owned())
    };
    let exit = judge_within(
        &start,
        &args,
        family.as_mut(),
        &mut stdout,
        &mut stderr,
        &compiled,
        WIDTH,
    );
    Outcome {
        stdout,
        stderr,
        exit,
    }
}

/// `start_lines` gives the lines the Rust judge owes for the script's lines on standard error: the
/// script's lines, with the tool's name where the start line names the interpreter and the
/// script's path.
fn start_lines(row: &Object, recorded: &str) -> String {
    let (script, tool) = (text_of(row, "tool"), tool_of(row));
    recorded.replace(&format!("python3 -I -B {script}"), tool)
}

/// `receipt` gives the receipt the Rust judge started as `tool` owes for the script's receipt
/// `recorded`, with the time of `gave`.
///
/// # Errors
///
/// `receipt` returns `Err` if it cannot extract `run.judged` from `gave`, if the value is not 20
/// bytes long, or if it falls lexicographically outside `since..=now()`.
pub(super) fn receipt(
    row: &Object,
    tool: &str,
    recorded: &str,
    gave: &[u8],
    since: &str,
) -> Result<String, String> {
    let script = text_of(row, "tool");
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

/// `adapter` returns a closure that computes the expected text for each recorded part, for a
/// replay that started at `since`.
fn adapter(since: &str) -> impl Fn(&Object, Part<'_>, String, &[u8]) -> Result<String, String> {
    move |row, part, recorded, gave| {
        let rules = rules(row, &["receipt", "start"]);
        match part {
            Part::Stderr if rules.contains(&"start") => Ok(start_lines(row, &recorded)),
            Part::File(_) if rules.contains(&"receipt") => {
                receipt(row, tool_of(row), &recorded, gave, since)
            }
            _ => Ok(recorded),
        }
    }
}

fn replay(name: &'static str) {
    let (document, rows) = document(name);
    let since = now();
    let executed = replayed(&document, &judged, &adapter(&since));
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
        let refused = first(&|row| text_of(row, "rule") == "form receipt outside");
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
        let stopped = first(&|row| text_of(row, "stdout").contains(": incomplete: "));
        assert_eq!(
            found(&document, stopped, &judged, &adapt),
            [""; 0],
            "{name}"
        );
        let line = text_of(stopped, "stdout").replace(": incomplete: ", ": held: ");
        let differences = found(
            &document,
            &with_text(stopped, "stdout", &line),
            &judged,
            &adapt,
        );
        assert!(
            differences.iter().any(|one| one.starts_with("stdout: ")),
            "{name}: {differences:?}"
        );
    }
}
