//! For each recorded row of the harness, the replay runs `chaos_harness::run::run_scenario` or
//! `chaos_harness::reach::probe` on the row's tree and compares standard output, standard error,
//! the exit code and the tree.
//!
//! The rows of `run_scenario` are its dry runs and the refusals that return before a run's first
//! directory is made. Each row returns before command execution and signal-handler installation.
//! The replay gives the entry a judge table that names each judge by its script path, the form the
//! recorded ledger rows hold. The rows of `probe` put stand-ins for `id`, `gh` and `aws` in the
//! directory their `PATH` names.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.

use std::ffi::OsString;

use kestrike_tools::chaos_harness::reach::probe;
use kestrike_tools::chaos_harness::{Judge, Start, run_scenario};
use kestrike_tools::environ::Environ;
use kestrike_tools::json::Object;

use super::support::{
    Outcome, Part, Tree, document, found, items_of, marked, object, replayed, rules, string,
    text_of, with_exit, with_text,
};

/// The judge scripts a recorded ledger row can name.
const JUDGES: [&str; 6] = [
    "chaos/judges/core/invariant.py",
    "chaos/judges/core/validity.py",
    "chaos/judges/ordering/figure.py",
    "chaos/judges/ordering/validity.py",
    "chaos/judges/reach/reach.py",
    "chaos/judges/reach/validity.py",
];

/// The variables the recorder started each script with, ahead of the row's own.
const ENVIRONMENT: [(&str, &str); 2] = [("LC_ALL", "C.UTF-8"), ("PATH", "/usr/bin:/bin")];

fn arguments(tree: &Tree, row: &Object) -> Vec<OsString> {
    let words = items_of(row, "args").iter();
    words
        .map(|word| OsString::from(tree.fill(string(word).expect("an argument is text"))))
        .collect()
}

/// `environment` gives the recorder's variables with the row's, a row's value taking the place of
/// the recorder's under the same name.
fn environment(tree: &Tree, row: &Object) -> Environ {
    let own = row.get("env").and_then(object);
    let named = |name: &str| own.is_some_and(|own| own.get(name).is_some());
    let mut environ: Environ = ENVIRONMENT
        .iter()
        .filter(|(name, _)| !named(name))
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    for (name, value) in own.into_iter().flat_map(Object::iter) {
        let value = tree.fill(string(value).expect("a variable's value is text"));
        environ.push((
            name.to_os().expect("a variable's name"),
            OsString::from(value),
        ));
    }
    environ
}

fn swept(tree: &Tree, row: &Object) -> Outcome {
    let judges = JUDGES.map(|tool| Judge { tool, digest: "" });
    let program = [OsString::from("/bin/false")];
    let start = Start {
        top: &tree.root,
        tool: "run_scenario.py",
        digest: "",
        judges: &judges,
        program: &program,
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let (args, environ) = (arguments(tree, row), environment(tree, row));
    let exit = run_scenario(&start, &args, &environ, &mut stdout, &mut stderr);
    Outcome {
        stdout,
        stderr,
        exit,
    }
}

fn probed(tree: &Tree, row: &Object) -> Outcome {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let (args, environ) = (arguments(tree, row), environment(tree, row));
    let exit = probe("reach.py", &args, &environ, &mut stdout, &mut stderr);
    Outcome {
        stdout,
        stderr,
        exit,
    }
}

/// `adapted` gives the text the entry owes for `recorded` under the row's rules. Under `usage` the
/// entry's last line on standard error is the script's last line, the argument reader's error line,
/// and the lines ahead of it are the entry's own usage text. Under `help` the entry's standard
/// output is its own usage text.
fn adapted(row: &Object, part: Part<'_>, recorded: String, gave: &[u8]) -> Result<String, String> {
    let rules = rules(row, &["usage", "help"]);
    let theirs = String::from_utf8_lossy(gave);
    let last = |text: &str| text.lines().last().map(str::to_owned);
    if part == Part::Stderr && rules.contains(&"usage") {
        return if last(&recorded) == last(&theirs) && theirs.ends_with('\n') {
            Ok(theirs.into_owned())
        } else {
            Err(format!("the last line owed is {:?}", last(&recorded)))
        };
    }
    if part == Part::Stdout && rules.contains(&"help") {
        return Ok(theirs.into_owned());
    }
    Ok(marked(&rules, recorded, gave))
}

#[test]
fn run_scenario_gives_each_recorded_dry_run_and_refusal() {
    let (document, rows) = document("harness_run_recorded.json");
    for row in document.rows() {
        assert_eq!(text_of(row, "tool"), "chaos/harness/run_scenario.py");
    }
    assert_eq!(replayed(&document, &[], &swept, &adapted), rows);
}

#[test]
fn the_fence_probe_gives_each_recorded_row() {
    let (document, rows) = document("harness_reach_recorded.json");
    for row in document.rows() {
        assert_eq!(text_of(row, "tool"), "chaos/harness/reach.py");
    }
    assert_eq!(replayed(&document, &[], &probed, &adapted), rows);
}

#[test]
fn an_altered_answer_and_a_removed_refusal_make_the_replay_fail() {
    type Run = fn(&Tree, &Object) -> Outcome;
    let cases: [(&str, Run, &str, &str, &str, &str); 2] = [
        (
            "harness_run_recorded.json",
            swept,
            "dry-run-of-ks-upload-no-fault",
            "would sweep upload ",
            "would sweep cluster-broad ",
            "run-id-taken-by-evidence",
        ),
        (
            "harness_reach_recorded.json",
            probed,
            "token-scope-lacks-workflow",
            "the token lacks the scope",
            "the token holds the scope",
            "aws-no-probe",
        ),
    ];
    for (name, run, answered, from, to, refusing) in cases {
        let (document, _) = document(name);
        let row = |id: &str| {
            let row = document.rows().find(|row| text_of(row, "id") == id);
            row.unwrap_or_else(|| panic!("{name} holds the row {id}"))
        };
        let answer = row(answered);
        assert_eq!(found(&document, answer, &run, &adapted), [""; 0], "{name}");
        let line = text_of(answer, "stdout").replace(from, to);
        assert_ne!(line, text_of(answer, "stdout"));
        let differences = found(
            &document,
            &with_text(answer, "stdout", &line),
            &run,
            &adapted,
        );
        assert!(
            differences.iter().any(|one| one.starts_with("stdout: ")),
            "{name}: {differences:?}"
        );
        let refused = row(refusing);
        assert_eq!(found(&document, refused, &run, &adapted), [""; 0], "{name}");
        let silent = with_exit(&with_text(refused, "stderr", ""), 0);
        let differences = found(&document, &silent, &run, &adapted);
        assert!(
            differences.iter().any(|one| one.starts_with("stderr: ")),
            "{name}: {differences:?}"
        );
        assert!(
            differences.iter().any(|one| one.starts_with("exit: ")),
            "{name}: {differences:?}"
        );
    }
}
