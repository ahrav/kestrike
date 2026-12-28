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
//! The replay compares a `run_scenario` row's streams with one normalization: the number
//! immediately following `Is a directory: ` reads as `<descriptor>` on both sides, because
//! descriptor numbers vary by process. The `ledger-a-directory` row exercises this rule.
//!
//! Each row holds a rule of a frozen script. A change that departs from such a rule by intent
//! retires the affected rows and records the reason for each retirement.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write as _;
use std::process::Command;
use std::time::Duration;

use kestrike_tools::chaos_harness::reach::probe;
use kestrike_tools::chaos_harness::{Judge, Start, run_scenario};
use kestrike_tools::environ::Environ;
use kestrike_tools::json::Object;

use super::support::{
    Outcome, Part, Tree, document, found, items_of, object, replayed, snapshot, string, text_of,
    unnamed, unruled as adapted, with_exit, with_text,
};
use crate::restart::{Holder, Start as Token, bounded, install_beside, started_again};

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

#[test]
fn run_scenario_gives_each_recorded_dry_run_and_refusal() {
    let (document, rows) = document("neutral_run_recorded.json");
    for row in document.rows() {
        assert_eq!(text_of(row, "tool"), "chaos/harness/run_scenario.py");
    }
    assert_eq!(replayed(&document, &swept, &adapted), rows);
}

#[test]
fn the_fence_probe_gives_each_recorded_row() {
    let (document, rows) = document("neutral_probe_recorded.json");
    for row in document.rows() {
        assert_eq!(text_of(row, "tool"), "chaos/harness/reach.py");
    }
    assert_eq!(replayed(&document, &probed, &unnamed), rows);
}

/// Each edit in this probe row writes a stand-in.
const WINDOW_ROW: &str = "identity";
const WINDOW: &str = "chaos_recorded::harness::a_stand_in_starts_beside_a_fork_during_its_write_and_is_busy_where_this_process_wrote_it";
/// The environment variable named by `WINDOW_AT` identifies the window's start directory.
const WINDOW_AT: &str = "KESTRIKE_TOOLS_CHAOS_PROBE_WINDOW";
const WINDOW_LIMIT: Duration = Duration::from_secs(120);

/// A holder inherits every descriptor its process holds at the fork, so `window` runs in a test
/// executable that runs this case alone.
fn window() {
    let (document, _) = document("neutral_probe_recorded.json");
    let row = document.rows().find(|row| text_of(row, "id") == WINDOW_ROW);
    let row = row.expect("the document holds the row");
    let mut holders = Vec::new();
    let tree = Tree::build_with(&document, row, &mut |path, data, mode| {
        install_beside(path, data, mode, || holders.push(Holder::forked()))
    });
    let before = snapshot(&tree.root);
    assert_eq!(
        holders.len(),
        items_of(row, "edits").len(),
        "a holder is forked in the write of each stand-in"
    );
    let beside = probed(&tree, row).differs(&tree, &before, row, &unnamed);
    for holder in holders {
        holder.released();
    }
    assert_eq!(beside, [""; 0], "the stand-ins start beside the holders");

    let id = tree.below("bin/id");
    let text = fs::read(&id).expect("the stand-in reads");
    let mut file = File::create(&id).expect("the stand-in opens for writing");
    file.write_all(&text).expect("the stand-in is written");
    let holder = Holder::forked();
    drop(file);
    let busy = probed(&tree, row);
    holder.released();
    assert_ne!(
        busy.differs(&tree, &before, row, &unnamed),
        [""; 0],
        "this kernel starts a file that is held open for writing, so the case cannot show the \
         window"
    );
    let refused = with_text(row, "stderr", "reach: cannot run id: OSError\n");
    let refused = with_exit(&with_text(&refused, "stdout", ""), 2);
    assert_eq!(busy.differs(&tree, &before, &refused, &unnamed), [""; 0]);
    assert_eq!(
        probed(&tree, row).differs(&tree, &before, row, &unnamed),
        [""; 0],
        "the same stand-in starts once the holder has ended"
    );
}

/// A holder forked while the shared writer's child writes a stand-in leaves the row its recorded
/// answer. A holder forked while this process holds `bin/id` open for writing makes the probe's
/// start of `id` fail. The probe writes `reach: cannot run id: OSError` to stderr and exits with
/// status 2.
#[test]
fn a_stand_in_starts_beside_a_fork_during_its_write_and_is_busy_where_this_process_wrote_it() {
    if started_again(WINDOW_AT).is_some() {
        return window();
    }
    let mut command = Command::new(std::env::current_exe().expect("the test executable"));
    command.args(["--exact", WINDOW, "--nocapture", "--test-threads", "1"]);
    let start = Token::of(&mut command, WINDOW_AT);
    let output = bounded(command, WINDOW_LIMIT);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let shown = format!(
        "{}\n{stdout}{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{shown}");
    assert!(stdout.contains("test result: ok. 1 passed"), "{shown}");
    assert!(start.taken(), "the window left its token: {shown}");
}

#[test]
fn an_altered_answer_and_a_removed_refusal_make_the_replay_fail() {
    type Run = fn(&Tree, &Object) -> Outcome;
    type Owed = fn(&Object, Part<'_>, String, &[u8]) -> Result<String, String>;
    let cases: [(&str, Run, Owed, &str, &str, &str, &str); 2] = [
        (
            "neutral_run_recorded.json",
            swept,
            adapted,
            "dry-run-of-ks-upload-no-fault",
            "would sweep upload ",
            "would sweep cluster-broad ",
            "run-id-taken-by-evidence",
        ),
        (
            "neutral_probe_recorded.json",
            probed,
            unnamed,
            "token-scope-lacks-workflow",
            "the token lacks the scope",
            "the token holds the scope",
            "aws-no-probe",
        ),
    ];
    for (name, run, owed, answered, from, to, refusing) in cases {
        let (document, _) = document(name);
        let row = |id: &str| {
            let row = document.rows().find(|row| text_of(row, "id") == id);
            row.unwrap_or_else(|| panic!("{name} holds the row {id}"))
        };
        let answer = row(answered);
        assert_eq!(found(&document, answer, &run, &owed), [""; 0], "{name}");
        let line = text_of(answer, "stdout").replace(from, to);
        assert_ne!(line, text_of(answer, "stdout"));
        let differences = found(&document, &with_text(answer, "stdout", &line), &run, &owed);
        assert!(
            differences.iter().any(|one| one.starts_with("stdout: ")),
            "{name}: {differences:?}"
        );
        let refused = row(refusing);
        assert_eq!(found(&document, refused, &run, &owed), [""; 0], "{name}");
        let silent = with_exit(&with_text(refused, "stderr", ""), 0);
        let differences = found(&document, &silent, &run, &owed);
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
