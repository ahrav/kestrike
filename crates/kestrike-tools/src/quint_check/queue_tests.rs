use std::path::{Path, PathBuf};

use regex::Regex;

use super::*;
use crate::fixtures::tests::script;
use crate::paths::tests::Scratch;
use crate::quint_check::{CaseFields, DISPATCH};

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../quint")
        .canonicalize()
        .unwrap()
}

fn typecheck(name: &str) -> Case {
    let mut fields = CaseFields::new(name);
    fields.command = Command::Typecheck;
    Case::try_from(fields).unwrap()
}

/// The ends and the progress lines of `names` as typecheck cases under `cpus` CPUs, each run by the
/// stand-in `quint`, with the output directory the cases wrote in.
fn queued(names: &[&str], cpus: u64, quint: &str) -> (Vec<io::Result<End>>, String, Scratch) {
    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let standins = Scratch::new("queue-standins");
    let program = standins.0.join("quint");
    script(&program, quint);
    let output = Scratch::new("queue-output");
    let environ: Environ = std::env::vars_os().collect();
    let interrupt = Interrupt::new();
    let workers = Integer::from(1u64);
    let cases: Vec<Case> = names.iter().map(|name| typecheck(name)).collect();
    let selected: Vec<&Case> = cases.iter().collect();
    let shared = Shared {
        environ: &environ,
        interrupt: &interrupt,
        loaded: &loaded,
        source: &source,
        output: &output.0,
        quint: program.as_os_str(),
        workers: &workers,
    };
    let mut out = Vec::new();
    let ends = run(&shared, &selected, cpus, &mut out);
    (ends, String::from_utf8(out).unwrap(), output)
}

fn passed(end: &io::Result<End>) -> bool {
    matches!(end, Ok(End::Passed(_)))
}

/// Each case passes only where both have started before either ends, and `first` ends behind
/// `second`. A queue that runs one case at a time fails both at the stand-in's bound, and one that
/// writes a case's lines as the case ends writes `second` ahead of `first`.
#[test]
fn cases_within_the_budget_run_at_once_and_their_lines_and_ends_keep_the_roster_s_order() {
    let quint = concat!(
        "#!/bin/sh\n",
        "name=$(basename \"$PWD\")\n",
        ": > \"../started-$name\"\n",
        "turns=0\n",
        "until [ -e ../started-first ] && [ -e ../started-second ] &&\n",
        "  { [ \"$name\" = second ] || [ -e ../ended-second ]; }; do\n",
        "  turns=$((turns + 1))\n",
        "  [ \"$turns\" -le 400 ] || exit 1\n",
        "  sleep 0.05\n",
        "done\n",
        ": > \"../ended-$name\"\n",
    );
    let (ends, lines, _output) = queued(&["first", "second"], 2, quint);
    assert_eq!(ends.len(), 2);
    assert!(ends.iter().all(passed), "{ends:?}");
    let seconds = Regex::new(r"\(\d+\.\d+s\)").unwrap();
    assert_eq!(
        seconds.replace_all(&lines, "(s)"),
        "RUN  first\nPASS first (s)\nRUN  second\nPASS second (s)\n"
    );
}

/// Each case fails where another case runs beside it. A queue that starts every case whatever the
/// budget fails two of the three.
#[test]
fn a_budget_of_one_cpu_runs_the_cases_one_at_a_time() {
    let quint = "#!/bin/sh\nmkdir ../running 2>/dev/null || exit 1\nsleep 0.2\nrmdir ../running\n";
    let (ends, _, _output) = queued(&["one", "two", "three"], 1, quint);
    assert_eq!(ends.len(), 3);
    assert!(ends.iter().all(passed), "{ends:?}");
}

/// `third` may start beside `fails`, and `later` never has a CPU ahead of the end of `fails`. A queue
/// that starts the next case on every free CPU makes the directory of `later`, one that writes every
/// started case's lines writes those of `third`, and one that returns every end it holds may return
/// three.
#[test]
fn a_case_that_does_not_pass_starts_no_later_case_and_is_the_last_end_and_the_last_lines() {
    let quint = "#!/bin/sh\n[ \"$(basename \"$PWD\")\" != fails ] || exit 1\n";
    let (ends, lines, output) = queued(&["passes", "fails", "third", "later"], 2, quint);
    assert_eq!(ends.len(), 2);
    assert!(passed(&ends[0]), "{ends:?}");
    assert!(
        matches!(&ends[1], Ok(End::Failed(sentence)) if sentence.starts_with("fails: ")),
        "{ends:?}"
    );
    assert!(!output.0.join("later").exists());
    let seconds = Regex::new(r"\(\d+\.\d+s\)").unwrap();
    assert_eq!(
        seconds.replace_all(&lines, "(s)"),
        "RUN  passes\nPASS passes (s)\nRUN  fails\n"
    );
}

/// The counts are the module's rule worked by hand: a TLC case its workers, a replay the budget,
/// every other case one, and no case more than the budget.
#[test]
fn a_case_holds_its_declared_cpus_and_at_most_the_budget() {
    let loaded = DISPATCH.load_cases(&source()).unwrap();
    let of = |command: Command| {
        let found = loaded
            .cases()
            .iter()
            .find(|case| case.fields().command == command);
        found.unwrap().clone()
    };
    let workers = |count: u64| Integer::from(count);
    assert_eq!(held(&of(Command::Tlc), &workers(8), 96), 8);
    assert_eq!(held(&of(Command::Tlc), &workers(8), 4), 4);
    assert_eq!(held(&of(Command::Tlc), &workers(2), 4), 2);
    assert_eq!(held(&of(Command::Replay), &workers(8), 96), 96);
    assert_eq!(held(&of(Command::Typecheck), &workers(8), 96), 1);
    assert_eq!(held(&of(Command::Simulate), &workers(8), 96), 1);
    let huge = Integer::from_digits(false, &"9".repeat(30)).unwrap();
    assert_eq!(held(&of(Command::Tlc), &huge, 4), 4);
}
