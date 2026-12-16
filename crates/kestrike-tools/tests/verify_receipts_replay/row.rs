//! The cases of the command `row` at the command line: one table over one fixture family. Each
//! case builds a checkout from the recorded credit checkout with one verification ledger and
//! its project files, commits it, writes the recorded evidence of the workspace lane's credited
//! run into an evidence directory, changes that evidence as the case states, and runs the
//! lane's receipt step, the built tool's `credit`, which saves the lane's receipt there. It then
//! runs the built tool's `row` on a row of the ledger. A case states the need it shows or the
//! falsifier it refutes, the run's exit, a part of the detail line or of the refusal, and the
//! receipt the run leaves.
//!
//! The checkout's lane script is a stand-in of the lane's recipe: started as the lane in a
//! clean copy, it holds the copy to its commit, the home directory and the evidence directory
//! to the copy's own, and writes the recorded evidence. A stand-in Cargo on the search path
//! answers the reproducer, and the test executable it names passes or fails each test by the
//! text the mutant's target holds in the copy, so a mutant run is a function of the one line
//! the command changed.
//!
//! Every case holds the run to its one write: the checkout's files, its index and the evidence
//! stand as they stood, the temporary directory holds no scratch copy, the repository lists
//! its one worktree, and the receipts' directory holds the one receipt or nothing.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::python::hexdigest;

use super::json::{self, Value};
use super::runner::{Seam, document, git, plant, snapshot};
use super::{CREDIT, CommandLine};
use crate::pre_push_checks::push::BINARY;
use crate::stand_in::executable;

const LEDGER: &str = "verification/e/ledger.json";
const STATEMENT: &str = "verification/e/statements.md";
const TARGET: &str = "crates/replay/src/lib.rs";
/// The recorded row of `credit` whose evidence the fixture's lane run holds.
const RUN: &str = "credit-workspace";
/// The words every judge of the fixture's ledger opens with.
const OPENING: &str = "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json";
/// The mutant of the fixture's rows: the one line of the target that the stand-in test
/// executable reads, and the line that fails the first row's test with the row's text.
const OLD: &str = "fetch_add(1, Ordering::Relaxed)";
const NEW: &str = "fetch_add(2, Ordering::Relaxed)";

/// `row` is one row of the fixture's ledger: its id, the words of its judge behind the ledger's
/// path, its strength, its assumptions as a JSON array, and its mutant's old and new text.
fn row(id: &str, judge: &str, strength: &str, assumptions: &str, mutant: [&str; 2]) -> String {
    let [old, new] = mutant;
    format!(
        r#"{{"id": "{id}", "status": "open", "judge": "{OPENING} {judge}", "strength": "{strength}",
  "assumptions": {assumptions}, "statement": {{"path": "{STATEMENT}", "text": "unit one holds"}},
  "witness": {{"check": "the test's line", "expect": "unit::one ... ok"}},
  "mutant": {{"path": "{TARGET}", "old": "{old}", "new": "{new}",
    "expect": "the counter moved by 2"}}}}"#
    )
}

const ONE: &str = "e-unit-one-holds";
const TWO: &str = "e-unit-two-holds";
const UNITS: &str = "e-units-pass";
const GUEST: &str = "e-guest-binds";
const OTHER_JOB: &str = "e-ledger-one";
const ASSUMES: &str = "e-assumes-the-interpreter";
const ASSUMES_NONE: &str = "e-assumes-no-record";
const ASSUMES_PROVED: &str = "e-assumes-while-proved";
const NO_MUTANT: &str = "e-holds-no-mutant";
const NAMED: &str = "e-names-its-project";
const UNFROZEN: &str = "e-names-an-unfrozen-project";
const ASSUMED: &str = r#"["one caller", "verification/obligations.json, record ledger-one"]"#;
const UNRESOLVED: &str = r#"["verification/obligations.json, record no-such-record"]"#;
/// The project files: the one beside the ledger, whose item names the mutant's target alone;
/// one a judge names, whose item is a directory above the target; and one that covers the
/// ledger's directory and no file of the crate.
const PROJECTS: [(&str, &str); 3] = [
    (
        "verification/e/project.yaml",
        "frozen_paths:\n  - crates/replay/src/lib.rs\n",
    ),
    (
        "verification/named.yaml",
        "frozen_paths:\n  - crates/replay/\n",
    ),
    (
        "verification/unfrozen.yaml",
        "frozen_paths:\n  - verification/e/\n",
    ),
];

/// `ledger` is the fixture's ledger with `mutant` as each row's old and new text: two rows on
/// records of the workspace lane, two on exact tests of the library target, one on a record of
/// another job, three that assume a record, one whose mutant holds no expected text, and two
/// whose judge names its project file.
fn ledger(mutant: [&str; 2]) -> String {
    let record = |id: &str, record: &str| format!("--row {id} --job workspace --record {record}");
    let tests = |id: &str, tests: &str| {
        format!("--row {id} --job workspace --package replay --target lib {tests}")
    };
    let project = |id: &str, file: &str| format!("--project {file} {}", record(id, "unit-one"));
    let within = "exhaustive-within-bounds";
    let plain = |id: &str, judge: String| row(id, &judge, within, "[]", mutant);
    let assumes = |id: &str, strength: &str, assumed: &str| {
        row(id, &record(id, "unit-one"), strength, assumed, mutant)
    };
    let rows = [
        plain(ONE, record(ONE, "unit-one")),
        plain(TWO, record(TWO, "unit-two")),
        plain(UNITS, tests(UNITS, "--test unit::two --test unit::one")),
        plain(GUEST, tests(GUEST, "--test unit::one --test guest::binds")),
        plain(OTHER_JOB, record(OTHER_JOB, "ledger-one")),
        assumes(ASSUMES, "sampled", ASSUMED),
        assumes(ASSUMES_NONE, "sampled", UNRESOLVED),
        assumes(ASSUMES_PROVED, "proved", ASSUMED),
        plain(NO_MUTANT, record(NO_MUTANT, "unit-one"))
            .replace(r#""expect": "the counter moved by 2""#, r#""expect": """#),
        plain(NAMED, project(NAMED, PROJECTS[1].0)),
        plain(UNFROZEN, project(UNFROZEN, PROJECTS[2].0)),
    ];
    format!(r#"{{"schema": 1, "rows": [{}]}}"#, rows.join(",\n"))
}

/// The stand-in of the lane's recipe, behind the declarations the verifier reads from the lane
/// script. Started as the lane, it requires a clean worktree in a directory `tree` with the
/// home directory and the evidence directory beside it, and writes the recorded evidence;
/// with `ROW_STANDIN=interrupt` it sends SIGTERM to the command that started the lane's step,
/// the parent of the `timeout` that runs this script, and waits to be stopped.
const LANE: &str = r#"
case "${1-}:${ROW_STANDIN-}" in
  workspace:interrupt)
    read -r _ _ _ judge _ < "/proc/$PPID/stat"
    kill -TERM "$judge"
    sleep 600 ;;
  workspace:*)
    [ "$HOME" = "${PWD%/tree}/home" ] && [ "$EVIDENCE" = "${PWD%/tree}/evidence" ] || exit 1
    [ -z "$(git status --porcelain)" ] && [ -z "${GITHUB_STEP_SUMMARY-}" ] || exit 1
    mkdir -p "$EVIDENCE" && cp fixture/e/* "$EVIDENCE"/ ;;
esac
"#;

/// The stand-in Cargo: its version, the one package of the working directory's tree, and a
/// build that requires a build directory outside that tree and puts the stand-in test
/// executable there.
const CARGO: &str = r#"#!/bin/sh
case "$1" in
  -V) echo "cargo 1.99.0 (stand-in)" ;;
  metadata)
    printf '{"packages": [{"name": "replay", "version": "0.0.0", "manifest_path": "%s/crates/replay/Cargo.toml", "source": null}]}\n' "$PWD" ;;
  test)
    case "${CARGO_TARGET_DIR-}" in "" | "$PWD"/*) exit 9 ;; esac
    mkdir -p "$CARGO_TARGET_DIR/debug/deps"
    cp "${0%/*}/replay-tests" "$CARGO_TARGET_DIR/debug/deps/replay-0a1b2c3d4e5f6a7b"
    printf '{"reason": "compiler-artifact", "target": {"kind": ["lib"], "name": "replay"}, "profile": {"test": true}, "executable": "%s/debug/deps/replay-0a1b2c3d4e5f6a7b"}\n' "$CARGO_TARGET_DIR" ;;
esac
"#;

/// The stand-in test executable, started in the package's directory. It lists the one test it
/// is asked for, and passes or fails that test by the step the target's line holds: 1, the
/// commit's own, passes; 2 fails the first unit's test with the row's text; 3 fails it with
/// another text; 4 fails the second unit's test with another text and the first with the row's
/// text beside the target's absolute path; 5 sends SIGTERM to the reproducer and waits; 6
/// fails the first unit's test with the row's text and leaves a file in the tree.
const TESTS: &str = r#"#!/bin/sh
for id; do :; done
if [ "$1" = --list ]; then
  case " $* " in
    *" --ignored "*) printf '\n0 tests, 0 benchmarks\n' ;;
    *) printf '%s: test\n\n1 test, 0 benchmarks\n' "$id" ;;
  esac
  exit 0
fi
id=$2
failed() {
  printf '\nrunning 1 test\ntest %s ... FAILED\n\nfailures:\n\n---- %s stdout ----\n\n' "$id" "$id"
  printf "thread '%s' (1) panicked at %s/src/lib.rs:6:5:\n%s\n" "$id" "$PWD" "$1"
  printf 'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n\n'
  printf 'failures:\n    %s\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n' "$id"
  exit 101
}
step=$(sed -n 's/.*fetch_add(\([0-9]*\), Ordering::Relaxed).*/\1/p' src/lib.rs)
case "$step:$id" in
  2:unit::one) failed "the counter moved by 2, the statement has 1" ;;
  3:unit::one | 4:unit::two) failed "$id saw another step" ;;
  4:unit::one) failed "the counter moved by 2 in $PWD/src/lib.rs" ;;
  5:*) kill -TERM "$PPID"; sleep 600 ;;
  6:unit::one) : > ../../stray.txt; failed "the counter moved by 2" ;;
esac
printf '\nrunning 1 test\ntest %s ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n' "$id"
"#;

fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    match value {
        Value::Object(members) => members.get(name).unwrap_or(&Value::Null),
        _ => &Value::Null,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().unwrap_or_default().to_owned(),
        other => json::line(other),
    }
}

/// The member `name` of the recorded credit document.
fn recorded(name: &str) -> Value {
    member(&document(CREDIT), name).clone()
}

/// One change of a file of the checkout, ahead of its commit, or of the lane's evidence, ahead
/// of its receipt step: the file with its second text in the place of its first, which stands
/// once.
type Edit = (&'static str, &'static str, &'static str);

fn edited(root: &Path, edits: &[Edit]) {
    for (path, old, new) in edits {
        let file = root.join(path);
        let before = fs::read_to_string(&file).expect("an edited file reads");
        assert_eq!(before.matches(old).count(), 1, "{path} holds {old:?} once");
        fs::write(file, before.replace(old, new)).expect("an edited file is written");
    }
}

/// One row of the table.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    /// The need the case shows or the falsifier it refutes.
    shows: &'static str,
    /// Changes of the checkout ahead of its one commit.
    committed: &'static [Edit],
    /// A change of a tracked file that the working tree holds behind the commit.
    change: &'static [Edit],
    /// Changes of the lane's evidence ahead of the lane's receipt step.
    evidence: &'static [Edit],
    /// Whether the fixture judges the selection again behind those changes, as the lane judges
    /// the suite's output: its report then states what the changed output holds.
    judged: bool,
    /// The revision the lane's receipt step is given, and `None` for the checkout's head.
    revision: Option<&'static str>,
    /// Whether `EVIDENCE` names the evidence directory; without it the command runs the lane.
    stored: bool,
    /// The variable `ROW_STANDIN` of the run, which the stand-in lane reads, where not empty.
    standin: &'static str,
    /// The row the command names.
    row: &'static str,
    /// The words behind `row` where they are not the row's own judge, with `{judge}` for it.
    words: &'static [&'static str],
    /// The old and the new text of each row's mutant, and whether the run is asked for it.
    mutant: [&'static str; 2],
    mutated: bool,
    /// The receipt's place: `{out}`, `{top}` and `{work}` name the receipts' directory, the
    /// checkout and the directory that holds the evidence directory `e`.
    receipt: &'static str,
    exit: u8,
    /// A part of the detail line, or of the crash where the run refuses its request; `{head}`
    /// names the checkout's head.
    said: &'static str,
    /// The outcome of the receipt the run leaves, and empty for a run that leaves none.
    leaves: &'static str,
}

/// What a run of the tool left: its exit status, its report, its standard error, the checkout's
/// head, and the text of the receipt where one stands at the case's place.
#[derive(Debug)]
struct Ran {
    code: u8,
    stdout: String,
    stderr: String,
    head: String,
    receipt: Option<String>,
}

fn tool(top: &Path, words: &[&str]) -> std::process::Output {
    let mut tool = Command::new(BINARY);
    tool.arg(top).args(words).current_dir(top).env_clear();
    tool.env("PATH", "/usr/bin:/bin").stdin(Stdio::null());
    tool.output().expect("the tool starts")
}

/// `judge_of` is the words of the judge of the row `id` of the fixture's ledger behind the
/// tool's name: `row` and its options.
fn judge_of(id: &str) -> Vec<String> {
    let ledger = json::parse(&ledger([OLD, NEW])).expect("the fixture's ledger is JSON");
    let Value::Array(rows) = member(&ledger, "rows") else {
        panic!("the fixture's ledger holds rows");
    };
    let row = rows.iter().find(|row| text(member(row, "id")) == id);
    let judge = text(member(row.expect("the fixture holds the row"), "judge"));
    judge.split(' ').skip(2).map(str::to_owned).collect()
}

/// `fixture` writes the case's checkout under `top` and commits it: the recorded credit
/// checkout with the ledger, the statement file, the project files, the recorded evidence for
/// the stand-in lane and that stand-in behind the lane script's declarations. It returns the
/// commit and the recorded evidence.
fn fixture(case: &Case, top: &Path) -> (String, Value) {
    let (Value::Object(checkout), Value::Array(rows)) = (recorded("checkout"), recorded("rows"))
    else {
        panic!("the recorded file holds its checkout and its rows");
    };
    let lane = rows.iter().find(|row| text(member(row, "name")) == RUN);
    let evidence = member(lane.expect("the recorded run"), "work").clone();
    let Value::Object(files) = &evidence else {
        panic!("the recorded run holds its evidence");
    };
    plant(top, &checkout).expect("the recorded checkout is written");
    plant(&top.join("fixture"), files).expect("the stand-in lane's evidence is written");
    let script = top.join("scripts/rust-lane.sh");
    let declared = fs::read_to_string(&script).expect("the lane script reads");
    fs::write(script, declared + LANE).expect("the stand-in lane is written");
    fs::create_dir_all(top.join("verification/e")).expect("the ledger's directory is made");
    fs::write(top.join(LEDGER), ledger(case.mutant)).expect("the ledger is written");
    fs::write(top.join(STATEMENT), "unit one holds\n").expect("the statement is written");
    for (path, text) in PROJECTS {
        fs::write(top.join(path), text).expect("a project file is written");
    }
    edited(top, case.committed);
    let run = |words: &[&str]| {
        let printed = git(top, words).unwrap_or_else(|failure| panic!("{}: {failure}", case.name));
        String::from_utf8(printed)
            .expect("git prints UTF-8")
            .trim()
            .to_owned()
    };
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "the judged commit"]);
    (run(&["rev-parse", "HEAD"]), evidence)
}

/// `ran` builds the case's checkout and the lane run's evidence, and runs `row` on them with
/// the stand-ins of Cargo and of the compiler first on the search path, a home directory and a
/// temporary directory of the case's own.
fn ran(case: &Case) -> Ran {
    let (scratch, _removed) = CommandLine.scratch();
    let [top, work, out, tmp, home] =
        ["checkout", "work", "out", "tmp", "home"].map(|name| scratch.join(name));
    for directory in [&top, &work, &out, &tmp, &home, &work.join("bin")] {
        fs::create_dir(directory).expect("a scratch directory is made");
    }
    let (head, evidence) = fixture(case, &top);
    let Value::Object(evidence) = evidence else {
        panic!("the recorded run holds its evidence");
    };
    plant(&work, &evidence).expect("the recorded evidence is written");
    edited(&work, case.evidence);
    let path = |path: &Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
    let within = |name: &str| path(&work.join("e").join(name));
    if case.judged {
        let code = fs::read_to_string(within("exit.txt")).expect("the suite's exit");
        let (list, ignored, output) =
            (within("list.txt"), within("ignored.txt"), within("run.txt"));
        let judge = [
            "select-tests",
            "--cfg",
            "ordinary",
            "--list",
            &list,
            "--ignored",
            &ignored,
        ];
        let judged = tool(
            &top,
            &[
                &judge[..],
                &["--output", &output, "--exit", code.trim(), "run"],
            ]
            .concat(),
        );
        fs::write(within("report.json"), judged.stdout).expect("the report is written");
    }
    let directory = within("");
    let mut step = vec![
        "verify-receipts",
        "credit",
        "--job",
        "workspace",
        "--evidence",
        &directory,
    ];
    step.extend(
        case.revision
            .iter()
            .flat_map(|revision| ["--revision", *revision]),
    );
    tool(&top, &step);
    assert!(
        Path::new(&within("receipt.json")).is_file(),
        "{}: the lane's receipt is saved",
        case.name
    );
    edited(&top, case.change);
    executable(&work.join("bin/cargo"), CARGO);
    executable(&work.join("bin/replay-tests"), TESTS);
    executable(
        &work.join("bin/rustc"),
        "#!/bin/sh\necho 'rustc 1.99.0 (stand-in)'\n",
    );
    let placed = |text: &str| {
        text.replace("{out}", &path(&out))
            .replace("{top}", &path(&top))
            .replace("{work}", &path(&work))
    };
    let receipt = out.join("r.json");
    if case.receipt == RECEIPT {
        fs::write(&receipt, "a receipt of an earlier run").expect("the stale receipt is written");
    }
    let judge = judge_of(case.row);
    let mut args: Vec<String> = match case.words {
        [] => judge,
        words => words
            .iter()
            .flat_map(|word| match *word {
                "{judge}" => judge.clone(),
                word => vec![word.to_owned()],
            })
            .collect(),
    };
    if !case.receipt.is_empty() {
        args.extend(["--receipt".to_owned(), placed(case.receipt)]);
    }
    args.extend(case.mutated.then(|| "--mutant".to_owned()));
    let args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
    let search = format!("{}/bin:/usr/bin:/bin", path(&work));
    let mut environ: Vec<(OsString, OsString)> = vec![
        ("PATH".into(), search.into()),
        ("HOME".into(), home.into()),
        ("TMPDIR".into(), tmp.clone().into()),
    ];
    if case.stored {
        environ.push(("EVIDENCE".into(), directory.clone().into()));
    }
    if !case.standin.is_empty() {
        environ.push(("ROW_STANDIN".into(), case.standin.into()));
    }
    let index = || fs::read(top.join(".git/index")).expect("the index reads");
    let before = (snapshot(&top), snapshot(&work), index());
    let (code, stdout, stderr) = CommandLine.run(&top, &args, &environ);
    let after = (snapshot(&top), snapshot(&work), index());
    assert!(
        before == after,
        "{}: the run changed the checkout, its index or the evidence",
        case.name
    );
    let listed = git(&top, &["worktree", "list", "--porcelain"]).expect("the worktrees list");
    let worktrees = String::from_utf8_lossy(&listed)
        .matches("worktree ")
        .count();
    let kept = fs::read_dir(&tmp)
        .expect("the temporary directory lists")
        .count();
    assert_eq!(
        (worktrees, kept),
        (1, 0),
        "{}: the run left a scratch copy",
        case.name
    );
    let left: Vec<_> = fs::read_dir(&out).expect("the receipts list").collect();
    let receipt = fs::read_to_string(&receipt).ok();
    assert_eq!(
        left.len(),
        usize::from(receipt.is_some()),
        "{}: the run left {left:?}",
        case.name
    );
    Ran {
        code,
        stdout: String::from_utf8(stdout).expect("the report is UTF-8"),
        stderr: String::from_utf8(stderr).expect("the standard error is UTF-8"),
        head,
        receipt,
    }
}

/// The place of a case's receipt in the receipts' directory, outside the tree and the evidence.
const RECEIPT: &str = "{out}/r.json";
/// The exits of `row` with the outcome of each.
const OUTCOMES: [&str; 4] = ["credited", "mismatch", "tool-failure", "incomplete"];

/// `difference` says how a run of `case` departs from what the case states, and `None` where
/// it ends with the case's exit, says the case's text in its detail line, its crash or its
/// standard error, and leaves the case's receipt: the row, the run's mode, the judge's words,
/// the digests of the row's statement file and mutant target at the commit, the verifier's
/// name with a digest, the report's outcome and detail, and the head as the judged commit.
fn difference(case: &Case, run: &Ran) -> Option<String> {
    let report = json::parse(&run.stdout).unwrap_or(Value::Null);
    let said = case.said.replace("{head}", &run.head);
    let detail = text(member(&report, "detail"));
    let told = [&detail, &text(member(&report, "crash")), &run.stderr];
    let judged = member(&report, "outcome") != &Value::Null;
    let outcome = OUTCOMES[usize::from(case.exit)];
    let mut holds = run.code == case.exit
        && told.iter().any(|told| told.contains(&said))
        && (!judged || text(member(&report, "outcome")) == outcome)
        && (case.exit == 2 || judged)
        && run.receipt.is_some() != case.leaves.is_empty();
    if let Some(receipt) = &run.receipt {
        let receipt = json::parse(receipt).unwrap_or(Value::Null);
        let key = member(&receipt, "key");
        let named = |name: &str| text(member(key, name));
        let digest = |path: &str| {
            let text = match path {
                STATEMENT => "unit one holds\n".to_owned(),
                _ => text(member(&recorded("checkout"), path)),
            };
            format!(r#""{path}": "{}""#, hexdigest(text.as_bytes()))
        };
        let inputs = format!("{{{}, {}}}", digest(STATEMENT), digest(TARGET));
        let words = judge_of(case.row).join(r#"", ""#);
        let command = format!(r#"["scripts/tool.sh", "verify-receipts", "{words}"]"#);
        let tool = member(key, "tool");
        let mode = if case.mutated { "mutant" } else { "live" };
        holds &= named("outcome") == case.leaves
            && case.leaves == outcome
            && named("row") == case.row
            && named("mode") == mode
            && text(member(&report, "mode")) == mode
            && named("detail") == detail
            && named("command") == command
            && named("inputs") == inputs
            && text(member(tool, "name")) == "verify-receipts"
            && text(member(tool, "sha256")).len() == 64
            && text(member(member(&receipt, "run"), "commit")) == run.head
            && text(member(&report, "receipt")).ends_with("/out/r.json");
    }
    (!holds).then(|| format!("{} ({}): {run:?}", case.name, case.shows))
}

/// The credited run of the fixture's first row on the stored lane run, which each row of the
/// table starts from.
#[rustfmt::skip]
const GOOD: Case = Case {
    name: "", shows: "", committed: &[], change: &[], evidence: &[], judged: false, revision: None, stored: true,
    standin: "", row: ONE, words: &[], mutant: [OLD, NEW], mutated: false, receipt: RECEIPT, exit: 0, said: "",
    leaves: "credited",
};
/// A run that refuses its request: exit 2 and no receipt.
const REFUSED: Case = Case {
    exit: 2,
    leaves: "",
    ..GOOD
};
/// A mutant run whose row's own check rejects the mutant, and one that leaves no receipt.
const REJECTED: Case = Case {
    mutated: true,
    exit: 1,
    leaves: "mismatch",
    ..GOOD
};
const UNJUDGED: Case = Case {
    mutated: true,
    ..REFUSED
};
/// The suite's output with the first row's test failed, and the suite's exit behind it.
const FAILED: &[Edit] = &[
    (
        "e/run.txt",
        "test unit::one ... ok",
        "test unit::one ... FAILED",
    ),
    (
        "e/run.txt",
        "test result: ok. 4 passed; 0 failed",
        "test result: FAILED. 3 passed; 1 failed",
    ),
    ("e/exit.txt", "0", "101"),
];
/// The selection's saved report as a refused judgment.
const SELECTION: &[Edit] = &[(
    "e/report.json",
    r#""credited": true, "module": null, "policy_gaps": [], "reason": null"#,
    r#""credited": false, "module": null, "policy_gaps": [], "reason": "the saved judgment refused""#,
)];
const CANCELLED: &[Edit] = &[(
    "e/run.txt",
    "finished in 0.01s\n",
    "finished in 0.01s\nTerminated\n",
)];
const CONTRACT: &[Edit] = &[(
    "e/contract.txt",
    "test unit::one ... ok",
    "test unit::one ... FAILED",
)];
const BASELINE: &[Edit] = &[(
    "verification/obligations.json",
    r#""baseline": "1111111111111111111111111111111111111111""#,
    r#""baseline": "2222222222222222222222222222222222222222""#,
)];
const TRACKED: &[Edit] = &[(STATEMENT, "unit one holds", "unit one held")];
const OTHER_REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
/// The stand-in lane without its copy of the evidence, so the clean-tree run leaves none.
const NO_EVIDENCE: &[Edit] = &[("scripts/rust-lane.sh", "cp fixture/e/* \"$EVIDENCE\"/", ":")];
/// The credited detail of the fixture's first row.
const CREDITED: &str = "unit-one: workspace credited at {head}; unit::one ... ok; control unit::negative_control ... ok";
/// The line by which the first unit's test rejects the fixture's mutant.
const REJECTION: &str = "unit::one FAILED: the counter moved by 2, the statement has 1";

/// The table: the six needs every body of work has of the judge, each exit, and the falsifiers
/// of the verdict (RW1), of the mutant's rejection (RW3) and of the one write (RW4).
#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "a record the lane's run credited",
        shows: "the selection, by one obligation record; exit 0",
        said: CREDITED, ..GOOD },
    Case { name: "exact tests of one cargo target",
        shows: "the selection, by exact tests; each holds an ok outcome in the lane's receipt",
        row: UNITS, said: "replay lib: workspace credited at {head}; unit::two ... ok; unit::one ... ok", ..GOOD },
    Case { name: "an exact test with no ok outcome",
        shows: "RW1: exit 0 on a test the run did not pass; exit 1",
        row: GUEST, exit: 1, said: "replay lib: workspace missing-result: guest::binds has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "a record's test with no ok outcome behind passed-over refusals",
        shows: "RW1: exit 0 on a record the run refused; the refused selection and the failed raw run are passed over; exit 1",
        evidence: FAILED, judged: true, exit: 1,
        said: "unit-one: workspace missing-result: unit::one has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "refusals that are passed over or name another record",
        shows: "RW1: exit 0 on passed-over refusals and refusals under other records alone",
        evidence: FAILED, judged: true, row: TWO,
        said: "no refusal names the row's selection, and a run with a refusal credits none", ..REFUSED },
    Case { name: "a passed-over refusal alone",
        shows: "RW1: exit 0 on passed-over refusals alone",
        evidence: SELECTION,
        said: "unit-one: workspace selection-refused: the saved judgment refused; no refusal names the row's selection", ..REFUSED },
    Case { name: "a lane run that was cancelled",
        shows: "an interrupted run; exit 3",
        evidence: CANCELLED, exit: 3, said: "unit-one: workspace timeout: ", leaves: "incomplete", ..GOOD },
    Case { name: "a lane-level refusal",
        shows: "RW1: exit 0 on a run the credit refuses; exit 2",
        evidence: CONTRACT, said: "unit-one: workspace missing-result: the protocol contract case", ..REFUSED },
    Case { name: "a record the run did not judge",
        shows: "RW1: exit 0 on a record the run did not judge",
        row: OTHER_JOB, said: "ledger-one: workspace unjudged: the lane's run did not judge the record", ..REFUSED },
    Case { name: "a receipt of another revision",
        shows: "one full commit: the evidence's revision is not the head",
        revision: Some(OTHER_REVISION),
        said: "unit-one: workspace unbound-input: the imported receipt differs from the receipt derived from the evidence", ..REFUSED },
    Case { name: "a tracked change in the checkout",
        shows: "one full commit: the checkout's files are not the commit's",
        change: TRACKED, said: "the checkout holds a tracked change", ..REFUSED },
    Case { name: "an unknown row",
        shows: "exit 2 for a row the ledger lacks",
        words: &["row", "--ledger", LEDGER, "--row", "e-no-such-row", "--job", "workspace", "--record", "unit-one"],
        said: "verification/e/ledger.json holds no row e-no-such-row", ..REFUSED },
    Case { name: "a judge that differs from the command's words",
        shows: "exit 2 for a command that names another record than the row's judge",
        words: &["row", "--ledger", LEDGER, "--row", ONE, "--job", "workspace", "--record", "unit-two"],
        said: "the judge of the row e-unit-one-holds differs from the command's words", ..REFUSED },
    Case { name: "a file that is no verification ledger",
        shows: "exit 2 for a ledger argument that names another file",
        words: &["row", "--ledger", STATEMENT, "--row", ONE, "--job", "workspace", "--record", "unit-one"],
        said: "verification/e/statements.md is no verification ledger of the tree", ..REFUSED },
    Case { name: "a catalog the admission refuses",
        shows: "exit 2 for a catalog the admission refuses",
        committed: BASELINE, said: "the admission refuses the catalog: baseline-mismatch", ..REFUSED },
    Case { name: "a sampled row that assumes a record",
        shows: "an assumed record: resolved in the catalog and named at the detail's end",
        row: ASSUMES, said: "control unit::negative_control ... ok; assumes ledger-one", ..GOOD },
    Case { name: "an assumed record the catalog lacks",
        shows: "an assumed record that does not resolve; exit 2",
        row: ASSUMES_NONE, said: "assumes the record no-such-record, which the catalog lacks", ..REFUSED },
    Case { name: "an assumed record on a row that is not sampled",
        shows: "an assumed record: a row of strength sampled alone may name one",
        row: ASSUMES_PROVED, said: "which a row of strength sampled alone may", ..REFUSED },
    Case { name: "a row whose mutant holds no expected text",
        shows: "exit 2 for a row with no text of its own check to reject its mutant",
        row: NO_MUTANT, said: "holds no statement path below the top with a mutant", ..REFUSED },
    Case { name: "an option of another command",
        shows: "exit 2 for words that are not the judge's, ahead of the reading of the receipt's place",
        words: &["{judge}", "--evidence", "e"], receipt: "", said: "--evidence is no option of row", ..REFUSED },
    Case { name: "a receipt inside the tree",
        shows: "RW4: a written file of the tree",
        receipt: "{top}/r.json", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt inside the Git directory",
        shows: "RW4: the index removed and overwritten as a receipt",
        receipt: "{top}/.git/index", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt inside the evidence",
        shows: "RW4: a written file of the stored evidence",
        receipt: "{work}/e/r.json", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt in no directory",
        shows: "exit 2 ahead of the judgment for a place that cannot be written",
        receipt: "{out}/none/r.json", said: "names no file in a directory", ..REFUSED },
    Case { name: "no receipt asked for",
        shows: "the verdict without a receipt: the run writes nothing",
        receipt: "", said: CREDITED, leaves: "", ..GOOD },
];

/// The table of the runs in a scratch copy: the lane's own recipe from a clean tree, and the
/// mutant, each removed behind the run.
#[rustfmt::skip]
const SCRATCH: &[Case] = &[
    Case { name: "the lane's recipe in a clean scratch copy",
        shows: "live from a clean tree: a stand-in of the lane's recipe, judged through the credit path",
        stored: false, said: CREDITED, ..GOOD },
    Case { name: "a clean-tree run whose lane leaves no evidence",
        shows: "RW1: exit 0 on a lane run that judged nothing",
        committed: NO_EVIDENCE, stored: false, said: "unit-one: workspace skipped: ", ..REFUSED },
    Case { name: "a clean-tree run that a signal interrupts",
        shows: "an interrupted run: exit 3 behind the lane's stop and the copy's removal",
        stored: false, standin: "interrupt", exit: 3,
        said: "the lane's run was interrupted by signal 15", leaves: "incomplete", ..GOOD },
    Case { name: "a mutant the row's own check rejects, by a record",
        shows: "the mutant: one line in a scratch copy, the record's tests rerun through the reproducer; exit 1",
        said: REJECTION, ..REJECTED },
    Case { name: "a mutant rejected behind another test's failure, by exact tests",
        shows: "RW3: a rejection from another test's failure; the detail names the first failed test whose output holds the text, with that test's own line and no absolute path",
        row: UNITS, mutant: [OLD, "fetch_add(4, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2 in crates/replay/src/lib.rs", ..REJECTED },
    Case { name: "a mutant behind a clean-tree run",
        shows: "the mutant behind the lane's own run, each in a scratch copy of its own",
        stored: false, said: REJECTION, ..REJECTED },
    Case { name: "a named project file whose directory covers the target",
        shows: "the mutant: a named path of the project file",
        row: NAMED, said: REJECTION, ..REJECTED },
    Case { name: "a surviving mutant",
        shows: "exit 0 under --mutant: every test passes with the line changed",
        mutant: ["AtomicU64::new(0)", "AtomicU64::new(7)"], mutated: true,
        said: "the mutant survived at {head}; unit::one ... ok", ..GOOD },
    Case { name: "an unapplied mutant",
        shows: "RW3: a mutant receipt from an unapplied line",
        mutant: ["fetch_add(9, Ordering::Relaxed)", NEW],
        said: "the mutant's old text stands 0 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "an ambiguous mutant",
        shows: "RW3: a mutant receipt from an ambiguous line",
        mutant: ["Ordering", "Ordered"],
        said: "the mutant's old text stands 2 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "a failure without the row's text",
        shows: "RW3: a mutant receipt with no line that holds the text",
        mutant: [OLD, "fetch_add(3, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "a mutant target no frozen path covers",
        shows: "the mutant: an unfrozen target; exit 2",
        row: UNFROZEN,
        said: "no item of frozen_paths of the project file verification/unfrozen.yaml covers the mutant's target crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a live mismatch under --mutant",
        shows: "a live exit 1 becomes 2 under --mutant, and no mutant is run",
        row: GUEST, said: "replay lib: workspace missing-result: guest::binds has no ok outcome", ..UNJUDGED },
    Case { name: "a rerun that a signal interrupts",
        shows: "an interrupted run: the reproducer's interruption is exit 3",
        mutant: [OLD, "fetch_add(5, Ordering::Relaxed)"], mutated: true, exit: 3,
        said: "unit::one: interruption: interrupted by signal 15", leaves: "incomplete", ..GOOD },
    Case { name: "a rerun that leaves a file in the copy",
        shows: "RW3: a mutant receipt where the copy differs from the commit in another file than the target",
        mutant: [OLD, "fetch_add(6, Ordering::Relaxed)"],
        said: "the scratch copy differs from the judged commit at stray.txt, beside crates/replay/src/lib.rs", ..UNJUDGED },
];

fn differing(cases: &[Case]) -> Vec<String> {
    let ended = cases.iter().filter_map(|case| difference(case, &ran(case)));
    ended.collect()
}

#[test]
fn each_case_of_the_row_table_ends_as_it_states() {
    let differing = differing(CASES);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

#[test]
fn each_run_in_a_scratch_copy_ends_as_it_states_and_leaves_no_copy() {
    let differing = differing(SCRATCH);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

/// RW2: two runs of one row at one commit, each on a lane run in a directory of its own, leave
/// receipts with equal keys, so a key holds no evidence path, time or host; the receipts differ
/// in their `run` alone, and each names the commit. The same holds for two runs from a clean
/// tree, each in a scratch copy of its own, and for two mutant runs.
#[test]
fn two_runs_of_one_row_at_one_commit_hold_equal_keys() {
    for case in [&CASES[0], &CASES[1], &SCRATCH[0], &SCRATCH[4]] {
        let runs = [ran(case), ran(case)];
        let receipts = runs.each_ref().map(|run| {
            let receipt = run.receipt.as_deref().expect("the run leaves its receipt");
            json::parse(receipt).expect("a receipt is JSON")
        });
        let key = |receipt: &Value| json::line(member(receipt, "key"));
        assert_eq!(
            runs[0].head, runs[1].head,
            "the fixture's commit is one commit"
        );
        assert_eq!(key(&receipts[0]), key(&receipts[1]), "{}", case.name);
        assert!(!key(&receipts[0]).contains("/tmp/"), "{}", case.name);
        for receipt in &receipts {
            let run = member(receipt, "run");
            assert_eq!(text(member(run, "commit")), runs[0].head);
            assert_eq!(
                text(member(run, "started")).len(),
                "2026-01-01T00:00:00Z".len()
            );
            assert!(matches!(member(run, "seconds"), Value::Float(_)), "{run:?}");
        }
    }
}

/// The comparison tells a run from the case it does not hold: another exit, another text,
/// another receipt, another row or mode, and a receipt whose key holds another detail than
/// the report's.
#[test]
fn a_run_that_departs_from_its_case_differs() {
    let case = CASES[0];
    let run = ran(&case);
    assert_eq!(difference(&case, &run), None);
    for other in [
        Case { exit: 1, ..case },
        Case {
            said: "unit-two: workspace credited",
            ..case
        },
        Case { leaves: "", ..case },
        Case {
            leaves: "mismatch",
            ..case
        },
        Case { row: TWO, ..case },
        Case {
            mutated: true,
            ..case
        },
    ] {
        assert!(difference(&other, &run).is_some(), "{}", other.said);
    }
    let receipt = run.receipt.as_deref().expect("the run leaves its receipt");
    let receipt = Some(receipt.replace("unit::one ... ok", "unit::one ... FAILED"));
    let altered = Ran { receipt, ..run };
    assert!(difference(&case, &altered).is_some());
    let refused = CASES.iter().find(|case| case.name == "an unknown row");
    let refused = refused.expect("the table holds a refused request");
    let run = ran(refused);
    assert_eq!(difference(refused, &run), None);
    assert!(
        difference(
            &Case {
                leaves: "tool-failure",
                ..*refused
            },
            &run
        )
        .is_some()
    );
    assert!(
        difference(
            &Case {
                exit: 0,
                leaves: "credited",
                ..*refused
            },
            &run
        )
        .is_some()
    );
}
