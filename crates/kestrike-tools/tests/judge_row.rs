#![cfg(target_os = "linux")]

//! The built tool `judge-row` on a scratch repository, with a stand-in `cargo` first on `PATH`.
//! The stand-in answers the probe, records how the judge started it and prints a libtest run of
//! one test with two checks, a depth and a limit, each of which passes or fails by the text of
//! the mutant's target in its working directory; no case starts a real build.
//!
//! The judge refuses a temporary directory below a directory that holds a Cargo configuration,
//! and the directory of `scratch_root` stands below the checkout, whose own `.cargo/config.toml`
//! is one. Each case therefore gives the judge a temporary directory of its own under the
//! system's, and an empty Cargo home.

use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{Value, parse};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const TEST: &str = "storage::unit::tests::the_limit_holds";
const TARGET: &str = "crates/kestrike/src/lib.rs";
const STATEMENT: &str = "crates/kestrike/tests/unit.rs";
const WORKFLOW: &str = "env:\n  STABLE: \"1.99.0\"\n";

/// The path of the scratch repository's ledger from its top.
const LEDGER: &str = "verification/ledger.json";

/// A second ledger of the scratch repository, which holds the row `d-limit-holds` with another
/// statement file and another mutant than [`LEDGER`] holds under that id.
const OTHER_LEDGER: &str = "verification/other/ledger.json";
const OTHER_STATEMENT: &str = "crates/kestrike/tests/depth.rs";

/// The message of the limit's check, which the rows of [`LEDGER`] expect of their mutants.
const LIMIT_SAID: &str = "the planted limit is exceeded";

/// The message of the depth's check, which stands ahead of the limit's in the one test.
const DEPTH_SAID: &str = "the planted depth is exceeded";

/// A library module of the tools crate, which the launcher builds the judge from.
const LIBRARY_MODULE: &str = "crates/kestrike-tools/src/selector/summaries.rs";

const STAND_IN: &str = r#"#!/bin/bash
if [ "$1" = --version ]; then
  echo "${STAND_IN_PROBE:-cargo 1.99.0 (0123abcd 2026-01-01)}"
  exit "${STAND_IN_PROBE_EXIT:-0}"
fi
id="${@: -1}"
printf '%s\n' "$PWD" "$CARGO_TARGET_DIR" "$CARGO_BUILD_BUILD_DIR" "$RUSTUP_TOOLCHAIN" \
  "$CARGO_PROFILE_DEV_OPT_LEVEL" "$CARGO_PROFILE_DEV_DEBUG" "$CARGO_TERM_COLOR" \
  "${RUSTFLAGS-unset}" "$*" > "$STAND_IN_RECORD"
mkdir -p "$CARGO_TARGET_DIR/debug"
echo "     Running tests/storage_unit.rs ($CARGO_TARGET_DIR/debug/deps/storage_unit-0123456789abcdef)" >&2
if [ -n "${STAND_IN_HOLD:-}" ]; then
  sleep 600 &
  echo "$!" > "$STAND_IN_HOLD"
  wait
fi
said=
if ! grep -q 'DEPTH: u32 = 2;' crates/kestrike/src/lib.rs; then
  said="the planted depth is exceeded in $PWD/crates/kestrike/src/lib.rs"
elif ! grep -q 'LIMIT: u32 = 4;' crates/kestrike/src/lib.rs; then
  said="the planted limit is exceeded in $PWD/crates/kestrike/src/lib.rs"
fi
if [ -z "$said" ]; then
  printf '\nrunning 1 test\ntest %s ... ok\n\n' "$id"
  echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 0.01s"
  exit 0
fi
cat <<EOF

running 1 test
test $id ... FAILED

failures:

---- $id stdout ----

thread '$id' (4242) panicked at $PWD/crates/kestrike/tests/unit.rs:7:5:
$said
note: run with \`RUST_BACKTRACE=1\` environment variable to display a backtrace


failures:
    $id

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 7 filtered out; finished in 0.01s

EOF
echo "error: test failed, to rerun pass \`-p kestrike --test storage_unit\`" >&2
exit 101
"#;

/// One row of a scratch ledger: its statement file, and the mutant that writes `new` in the
/// place of `old` in the file at `path` and expects the message `expect` of its own check.
fn changed(id: &str, statement: &str, path: &str, [old, new, expect]: [&str; 3]) -> String {
    format!(
        r#"{{"id": "{id}", "statement": {{"path": "{statement}", "text": "fn the_limit_holds()"}},
  "mutant": {{"path": "{path}", "old": "{old}", "new": "{new}", "expect": "{expect}"}}}}"#
    )
}

/// A row whose mutant raises the limit, the change the limit's check fails for.
fn row(id: &str, path: &str, old: &str) -> String {
    changed(id, STATEMENT, path, [old, "LIMIT: u32 = 5;", LIMIT_SAID])
}

fn ledger(rows: &[String]) -> String {
    format!(
        "{{\"schema\": 1, \"system\": \"kestrike\", \"rows\": [\n{}\n], \"excluded\": []}}\n",
        rows.join(",\n")
    )
}

/// A scratch directory `root` with a committed repository `repo`, the stand-in in `bin`, an empty
/// Cargo home `home` and `out` for the receipts and records, and beside it an empty directory
/// `tmp` under the system's temporary directory, which the judge takes its scratch directory
/// from.
struct Scratch {
    root: PathBuf,
    tmp: PathBuf,
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let _ = fs::remove_dir_all(&self.tmp);
    }
}

/// How one start of the tool ended, with the receipt it wrote.
struct Judged {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    receipt: Option<Value>,
    text: String,
}

fn member<'a>(value: &'a Value, names: &[&str]) -> &'a Value {
    names.iter().fold(value, |held, name| match held {
        Value::Object(object) => object.get(name).expect("the member stands"),
        other => panic!("{name} is asked of {other:?}"),
    })
}

impl Scratch {
    fn new() -> Self {
        let root = scratch_root().canonicalize().expect("the root resolves");
        let temporary = std::env::temp_dir();
        let temporary = temporary.canonicalize().expect("the temporary directory");
        let scratch = Self {
            root: make_temp_dir("judge-row-", &root).expect("a scratch directory"),
            tmp: make_temp_dir("judge-row-", &temporary).expect("a temporary directory"),
        };
        let outside = scratch.root.join("out/outside.rs");
        let depth = ["DEPTH: u32 = 2;", "DEPTH: u32 = 3;"];
        let rows = [
            row("d-limit-holds", TARGET, "LIMIT: u32 = 4;"),
            changed(
                "d-limit-holds-elsewhere",
                STATEMENT,
                TARGET,
                [depth[0], depth[1], LIMIT_SAID],
            ),
            row("d-old-absent", TARGET, "LIMIT: u32 = 9;"),
            row("d-old-twice", TARGET, "u32"),
            row("d-path-parent", "../out/outside.rs", "LIMIT: u32 = 4;"),
            row(
                "d-path-absolute",
                outside.to_str().expect("a text path"),
                "LIMIT: u32 = 4;",
            ),
            row("d-path-link", "crates/link/outside.rs", "LIMIT: u32 = 4;"),
        ];
        let other = changed(
            "d-limit-holds",
            OTHER_STATEMENT,
            TARGET,
            [depth[0], depth[1], DEPTH_SAID],
        );
        let (ledger, other) = (ledger(&rows), ledger(&[other]));
        let files = [
            (".cargo/config.toml", "[build]\n"),
            (".github/workflows/agent-checks.yml", WORKFLOW),
            ("Cargo.lock", "version = 4\n"),
            ("Cargo.toml", "[workspace]\n"),
            ("scripts/tool.sh", "#!/usr/bin/env bash\n"),
            ("crates/kestrike-tools/Cargo.toml", "[package]\n"),
            ("crates/kestrike-tools/build.rs", "fn main() {}\n"),
            (LIBRARY_MODULE, "\n"),
            ("crates/kestrike-tools/src/tools/judge_row/mod.rs", "\n"),
            (
                TARGET,
                "pub const LIMIT: u32 = 4;\npub const DEPTH: u32 = 2;\n",
            ),
            (STATEMENT, "fn the_limit_holds() {}\n"),
            (OTHER_STATEMENT, "fn the_depth_holds() {}\n"),
            (LEDGER, ledger.as_str()),
            (OTHER_LEDGER, other.as_str()),
        ];
        for (path, text) in files {
            let file = scratch.top().join(path);
            fs::create_dir_all(file.parent().expect("a parent")).expect("a directory");
            fs::write(file, text).expect("a file of the tree");
        }
        for dir in ["bin", "home", "out"] {
            fs::create_dir(scratch.root.join(dir)).expect("a directory");
        }
        let cargo = scratch.root.join("bin/cargo");
        fs::write(&cargo, STAND_IN).expect("the stand-in");
        fs::set_permissions(&cargo, Permissions::from_mode(0o755)).expect("its mode");
        fs::write(&outside, "pub const LIMIT: u32 = 4;\n").expect("a file outside the tree");
        // A committed link that leads out of the tree, and so out of each copy of it.
        symlink(scratch.root.join("out"), scratch.top().join("crates/link")).expect("a link");
        scratch.git(&["init", "--quiet"]);
        scratch.git(&["add", "--all"]);
        let identity = ["-c", "user.name=judge", "-c", "user.email=judge@localhost"];
        scratch.git(&[&identity[..], &["commit", "--quiet", "-m", "a tree"]].concat());
        scratch
    }

    fn top(&self) -> PathBuf {
        self.root.join("repo")
    }

    /// Git on the scratch repository. A hook that runs the cases exports the variables that point
    /// Git at its own repository, so each is removed and the command reaches `repo` alone.
    fn git(&self, args: &[&str]) -> String {
        let mut git = Command::new("git");
        for name in kestrike_tools::git::REPOSITORY_VARIABLES {
            git.env_remove(name);
        }
        let git = git
            .arg("-C")
            .arg(self.top())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .output()
            .expect("git starts");
        assert!(git.status.success(), "git {args:?}: {git:?}");
        String::from_utf8(git.stdout).expect("git prints text")
    }

    /// The tool's command on `words`, with the stand-in first on `PATH`, `tmp` as the temporary
    /// directory, the empty `home` as the Cargo home and `record` as the file the stand-in writes
    /// its start into.
    fn tool(&self, words: &[&str], record: &Path) -> Command {
        let path = std::env::var("PATH").expect("a PATH");
        let mut tool = Command::new(BINARY);
        tool.arg(self.top())
            .arg("judge-row")
            .args(words)
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            .env("TMPDIR", &self.tmp)
            .env("CARGO_HOME", self.root.join("home"))
            .env("STAND_IN_RECORD", record)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("RUSTFLAGS", "-Copt-level=3")
            .env("CARGO_BUILD_BUILD_DIR", self.root.join("out/elsewhere"))
            .env("CARGO_TERM_COLOR", "always")
            .stdin(Stdio::null());
        tool
    }

    fn receipt(&self, label: &str) -> PathBuf {
        self.root.join(format!("out/{label}.json"))
    }

    fn read(&self, label: &str, output: Output) -> Judged {
        let text = fs::read_to_string(self.receipt(label)).ok();
        Judged {
            code: output.status.code(),
            stdout: String::from_utf8(output.stdout).expect("text on standard output"),
            stderr: String::from_utf8(output.stderr).expect("text on standard error"),
            receipt: text
                .as_deref()
                .map(|text| parse(text).expect("a JSON receipt")),
            text: text.unwrap_or_default(),
        }
    }

    /// One run of the row `id` of [`LEDGER`] in the grammar, with `extra` behind the receipt's
    /// words and `set` in the tool's environment.
    fn judge(&self, label: &str, id: &str, extra: &[&str], set: &[(&str, &str)]) -> Judged {
        self.judge_by(label, LEDGER, id, extra, set)
    }

    /// One run of the row `id` of the ledger at `ledger`.
    fn judge_by(
        &self,
        label: &str,
        ledger: &str,
        id: &str,
        extra: &[&str],
        set: &[(&str, &str)],
    ) -> Judged {
        let receipt = self.receipt(label);
        let receipt = receipt.to_str().expect("a text path");
        let grammar = [
            id,
            "--ledger",
            ledger,
            "--lane",
            "workspace",
            "--target",
            "storage_unit",
            "--test",
            TEST,
        ];
        let words = [&grammar[..], &["--receipt", receipt], extra].concat();
        let mut tool = self.tool(&words, &self.root.join(format!("out/{label}.record")));
        tool.envs(set.iter().copied());
        self.read(label, tool.output().expect("the tool starts"))
    }

    /// The lines the stand-in recorded at its start for the run `label`.
    fn record(&self, label: &str) -> Vec<String> {
        let record = fs::read_to_string(self.root.join(format!("out/{label}.record")));
        record
            .expect("the stand-in ran")
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// A run leaves the tree, its worktree list and the judge's temporary directory as they were.
    fn assert_untouched(&self, what: &str) {
        assert_eq!(
            self.git(&["status", "--porcelain"]),
            "",
            "{what}: the tree changed"
        );
        let listed = self.git(&["worktree", "list", "--porcelain"]);
        let trees = listed.lines().filter(|line| line.starts_with("worktree "));
        assert_eq!(
            trees.count(),
            1,
            "{what}: a worktree stays listed: {listed}"
        );
        let left = fs::read_dir(&self.tmp).expect("the temporary directory");
        assert_eq!(left.count(), 0, "{what}: the scratch directory stays");
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text without a surrogate"),
        other => panic!("{other:?} is no string"),
    }
}

fn ended(pid: i32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => true,
    }
}

#[test]
fn a_live_run_exits_0_removes_its_copy_and_two_runs_give_equal_keys() {
    let scratch = Scratch::new();
    let first = scratch.judge("first", "d-limit-holds", &[], &[]);
    let line = format!("d-limit-holds: live: credited: 1 of 1 selected tests ok: {TEST}\n");
    assert_eq!(
        (first.code, first.stdout.as_str(), first.stderr.as_str()),
        (Some(0), line.as_str(), "")
    );
    scratch.assert_untouched("the first run");
    let record = scratch.record("first");
    let (cwd, build) = (Path::new(&record[0]), Path::new(&record[1]));
    let made = cwd
        .parent()
        .expect("the copy stands in the judge's directory");
    assert_eq!(made.parent(), Some(scratch.tmp.as_path()));
    assert_eq!(build, made.join("target"), "the target directory");
    assert_eq!(Path::new(&record[2]), build, "the build directory");
    let command = format!("test --locked -p kestrike --test storage_unit -- --exact {TEST}");
    let values = ["1.99.0", "1", "line-tables-only", "never", "unset"];
    assert_eq!(record[3..], [&values[..], &[command.as_str()]].concat());
    assert!(
        !scratch.root.join("out/elsewhere").exists(),
        "a build outside the scratch directory"
    );

    let second = scratch.judge("second", "d-limit-holds", &[], &[]);
    assert_eq!(second.code, Some(0), "{}", second.stderr);
    let (one, two) = (
        first.receipt.expect("a receipt"),
        second.receipt.expect("a receipt"),
    );
    assert_eq!(member(&one, &["key"]), member(&two, &["key"]));
    let words: Vec<&str> = match member(&one, &["key", "command"]) {
        Value::Array(words) => words.iter().map(text).collect(),
        other => panic!("{other:?} is no command"),
    };
    assert_eq!(words.join(" "), format!("cargo {command}"));
    let inputs: Vec<&str> = match member(&one, &["key", "inputs"]) {
        Value::Object(inputs) => inputs
            .iter()
            .map(|(path, _)| path.to_str().unwrap())
            .collect(),
        other => panic!("{other:?} holds no inputs"),
    };
    let own = "crates/kestrike-tools/src/tools/judge_row/mod.rs";
    let pins = [".cargo/config.toml", ".github/workflows/agent-checks.yml"];
    let rest = [
        "Cargo.lock",
        "Cargo.toml",
        own,
        TARGET,
        STATEMENT,
        "scripts/tool.sh",
    ];
    assert_eq!(inputs, [&pins[..], &rest].concat());
    let committed = fs::read(scratch.top().join(TARGET)).expect("the mutant's target");
    assert_eq!(
        text(member(&one, &["key", "inputs", TARGET])),
        kestrike_tools::python::hexdigest(&committed)
    );
    assert_eq!(text(member(&one, &["key", "mode"])), "live");
    assert_eq!(text(member(&one, &["key", "tool", "name"])), "cargo-test");
    assert_eq!(text(member(&one, &["key", "tool", "version"])), "1.99.0");
    assert_eq!(member(&one, &["key", "tool", "sha256"]), &Value::Null);
    let head = scratch.git(&["rev-parse", "HEAD"]);
    assert_eq!(text(member(&one, &["run", "commit"])), head.trim());
    let root = scratch.root.to_str().expect("a text path");
    assert!(
        !first.text.contains(root),
        "the receipt names the scratch root"
    );
}

#[test]
fn a_mutant_run_exits_1_with_the_planted_message_and_the_live_command_tool_and_inputs() {
    let scratch = Scratch::new();
    let live = scratch.judge("live", "d-limit-holds", &[], &[]);
    let mutant = scratch.judge("mutant", "d-limit-holds", &["--mutant"], &[]);
    let detail = format!("{TEST}: failed: {LIMIT_SAID} in {TARGET}");
    let line = format!("d-limit-holds: mutant: mismatch: {detail}\n");
    assert_eq!(
        (mutant.code, mutant.stdout.as_str(), mutant.stderr.as_str()),
        (Some(1), line.as_str(), "")
    );
    scratch.assert_untouched("the mutant run");
    let target = fs::read_to_string(scratch.top().join(TARGET)).expect("the mutant's target");
    assert!(
        target.contains("LIMIT: u32 = 4;"),
        "the mutant reached the tree"
    );
    let (live, judged) = (
        live.receipt.expect("a receipt"),
        mutant.receipt.expect("a receipt"),
    );
    for name in ["command", "tool", "inputs"] {
        assert_eq!(
            member(&live, &["key", name]),
            member(&judged, &["key", name]),
            "{name}"
        );
    }
    assert_eq!(text(member(&judged, &["key", "mode"])), "mutant");
    assert_eq!(text(member(&judged, &["key", "outcome"])), "mismatch");
    assert_eq!(text(member(&judged, &["key", "detail"])), detail);
    let root = scratch.root.to_str().expect("a text path");
    assert!(!mutant.text.contains("--mutant") && !mutant.text.contains(root));
}

/// The judge observes one run and compares a row's `mutant.expect` with nothing: that is the
/// grader's comparison, made on the detail of the mutant run's receipt. Two rows select one
/// test and expect the message of its limit check. One row's mutant breaks that check and the
/// other's breaks the depth check, which stands ahead of it in the test. Both runs end as a
/// mismatch with exit 1, and only the detail of the first holds the expectation.
#[test]
fn a_mutant_run_s_detail_holds_the_row_s_expectation_only_where_its_own_check_failed() {
    let scratch = Scratch::new();
    let committed = scratch.git(&["show", &format!("HEAD:{LEDGER}")]);
    let committed = parse(&committed).expect("the committed ledger");
    let expected = |id: &str| {
        let Value::Array(rows) = member(&committed, &["rows"]) else {
            panic!("the ledger holds no rows");
        };
        let row = rows.iter().find(|row| text(member(row, &["id"])) == id);
        text(member(row.expect("the row"), &["mutant", "expect"])).to_owned()
    };
    let judged = |id: &str| {
        let judged = scratch.judge(id, id, &["--mutant"], &[]);
        assert_eq!(judged.code, Some(1), "{id}: {}", judged.stderr);
        let receipt = judged.receipt.expect("a receipt");
        assert_eq!(text(member(&receipt, &["key", "outcome"])), "mismatch");
        text(member(&receipt, &["key", "detail"])).to_owned()
    };
    let (own, elsewhere) = ("d-limit-holds", "d-limit-holds-elsewhere");
    assert_eq!(
        (expected(own).as_str(), expected(elsewhere).as_str()),
        (LIMIT_SAID, LIMIT_SAID)
    );
    assert!(judged(own).contains(&expected(own)), "the row's own check");
    let other = judged(elsewhere);
    assert_eq!(other, format!("{TEST}: failed: {DEPTH_SAID} in {TARGET}"));
    assert!(
        !other.contains(&expected(elsewhere)),
        "another check's failure holds the row's expectation"
    );
}

/// The judge reads the row from the ledger its command line names, as the commit holds it. Two
/// ledgers hold a row of one id with another statement file and another mutant, and each run
/// judges the row of the ledger it names. A path that the commit does not hold names no ledger.
#[test]
fn two_ledgers_that_hold_one_row_id_are_each_judged_by_their_path() {
    let scratch = Scratch::new();
    let judged = |label: &str, ledger: &str| {
        let judged = scratch.judge_by(label, ledger, "d-limit-holds", &["--mutant"], &[]);
        assert_eq!(judged.code, Some(1), "{ledger}: {}", judged.stderr);
        let receipt = judged.receipt.expect("a receipt");
        let inputs: Vec<String> = match member(&receipt, &["key", "inputs"]) {
            Value::Object(inputs) => inputs
                .iter()
                .map(|(path, _)| path.to_str().expect("a text path").to_owned())
                .collect(),
            other => panic!("{other:?} holds no inputs"),
        };
        let detail = text(member(&receipt, &["key", "detail"])).to_owned();
        (detail, inputs)
    };
    let (first, inputs) = judged("first", LEDGER);
    assert_eq!(first, format!("{TEST}: failed: {LIMIT_SAID} in {TARGET}"));
    let stands = |inputs: &[String], path: &str| inputs.iter().any(|input| input == path);
    assert!(stands(&inputs, STATEMENT) && !stands(&inputs, OTHER_STATEMENT));
    assert!(
        !stands(&inputs, LEDGER),
        "a ledger is an input, and a status written into it would make its receipts stale"
    );
    let (second, inputs) = judged("second", OTHER_LEDGER);
    assert_eq!(second, format!("{TEST}: failed: {DEPTH_SAID} in {TARGET}"));
    assert!(stands(&inputs, OTHER_STATEMENT) && !stands(&inputs, STATEMENT));
    scratch.assert_untouched("the runs of two ledgers");

    let absent = "verification/absent/ledger.json";
    let refused = scratch.judge_by("absent", absent, "d-limit-holds", &[], &[]);
    assert_eq!((refused.code, refused.stdout.as_str()), (Some(2), ""));
    assert!(
        refused.stderr.starts_with("judge-row: ")
            && refused.stderr.contains(absent)
            && refused.stderr.matches('\n').count() == 1,
        "{}",
        refused.stderr
    );
    assert!(refused.receipt.is_none(), "a receipt is written");
    assert!(
        !scratch.root.join("out/absent.record").exists(),
        "a test started"
    );
}

#[test]
fn an_old_text_that_is_absent_or_stands_twice_exits_2_and_leaves_the_tree_unchanged() {
    let scratch = Scratch::new();
    for (id, count) in [("d-old-absent", 0), ("d-old-twice", 2)] {
        fs::write(scratch.receipt(id), "an earlier run's receipt").expect("a standing file");
        let judged = scratch.judge(id, id, &["--mutant"], &[]);
        let line = format!(
            "judge-row: the mutant's old text stands {count} times in {TARGET}, not once\n"
        );
        assert_eq!(
            (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
            (Some(2), "", line.as_str())
        );
        assert!(
            judged.receipt.is_none(),
            "{id}: a receipt stands behind the refusal"
        );
        scratch.assert_untouched(id);
    }
}

/// A mutant's path that leaves the copy, by `..`, as an absolute path or through a link the
/// commit holds, is refused ahead of any write: the file it names outside the tree keeps its
/// bytes.
#[test]
fn a_mutant_path_that_leaves_the_copy_exits_2_and_changes_no_file() {
    let scratch = Scratch::new();
    for id in ["d-path-parent", "d-path-absolute", "d-path-link"] {
        let judged = scratch.judge(id, id, &["--mutant"], &[]);
        assert_eq!((judged.code, judged.stdout.as_str()), (Some(2), ""), "{id}");
        let refused = judged.stderr.strip_prefix("judge-row: ");
        assert!(
            refused.is_some_and(|line| line.matches('\n').count() == 1),
            "{id}: {}",
            judged.stderr
        );
        if id == "d-path-link" {
            let line = "crates/link/outside.rs leaves the checkout through a link\n";
            assert_eq!(refused, Some(line));
        }
        assert!(judged.receipt.is_none(), "{id}: a receipt is written");
        let outside = fs::read_to_string(scratch.root.join("out/outside.rs"));
        assert_eq!(
            outside.expect("the file outside"),
            "pub const LIMIT: u32 = 4;\n",
            "{id}"
        );
        scratch.assert_untouched(id);
    }
}

/// The judge copies the commit, so an edit that no commit holds is neither judged nor lost: the
/// stand-in reads the committed text in the copy, the receipt holds the committed digest, and
/// the row is the one the committed ledger holds. A file of the crate under test and a ledger
/// are no file the judge is built from, so the tree may differ in them.
#[test]
fn a_run_judges_the_committed_tree_and_keeps_an_uncommitted_edit() {
    let scratch = Scratch::new();
    let target = scratch.top().join(TARGET);
    let committed = fs::read(&target).expect("the mutant's target");
    let edited = "pub const LIMIT: u32 = 5;\npub const DEPTH: u32 = 2;\n";
    fs::write(&target, edited).expect("an uncommitted edit");
    let ledger = scratch.top().join(LEDGER);
    fs::write(&ledger, "no ledger\n").expect("an uncommitted edit");
    let judged = scratch.judge("edited", "d-limit-holds", &[], &[]);
    assert_eq!(judged.code, Some(0), "{}{}", judged.stdout, judged.stderr);
    let receipt = judged.receipt.expect("a receipt");
    assert_eq!(
        text(member(&receipt, &["key", "inputs", TARGET])),
        kestrike_tools::python::hexdigest(&committed)
    );
    assert_eq!(fs::read_to_string(&target).expect("the target"), edited);
    assert_eq!(
        fs::read_to_string(&ledger).expect("the ledger"),
        "no ledger\n"
    );
    assert_eq!(
        scratch.git(&["status", "--porcelain"]),
        format!(" M {TARGET}\n M {LEDGER}\n")
    );
}

/// The launcher builds the judge that runs from the tree, and the receipt names the commit. A
/// tree that differs from the commit in a file the judge is built from is refused: a pin file,
/// the manifest of the tools crate, its build script, or a source of the crate, a library module
/// as well as the judge's own, by an edit, an added file or a removed one. The comparison reads
/// the tree's working bytes, so a change that the index holds too is found.
#[test]
fn a_tree_that_differs_in_a_file_the_judge_is_built_from_exits_2() {
    let scratch = Scratch::new();
    let own = "crates/kestrike-tools/src/tools/judge_row/mod.rs";
    let added = "crates/kestrike-tools/src/selector/added.rs";
    let edits = [
        (own, Some("// edited\n")),
        (LIBRARY_MODULE, Some("// edited\n")),
        (LIBRARY_MODULE, None),
        (added, Some("\n")),
        (
            "crates/kestrike-tools/Cargo.toml",
            Some("[package]\nedition = \"2024\"\n"),
        ),
        ("crates/kestrike-tools/build.rs", None),
        ("Cargo.lock", Some("version = 3\n")),
    ];
    for (at, (path, edit)) in edits.into_iter().enumerate() {
        let file = scratch.top().join(path);
        match edit {
            Some(text) => fs::write(&file, text).expect("an uncommitted edit"),
            None => fs::remove_file(&file).expect("an uncommitted removal"),
        }
        if at % 2 == 0 {
            scratch.git(&["add", "--all"]);
        }
        let label = format!("differs-{at}");
        let judged = scratch.judge(&label, "d-limit-holds", &[], &[]);
        let line = format!(
            "judge-row: {path} differs between the tree and HEAD, and the launcher builds the \
             judge from the tree\n"
        );
        assert_eq!(
            (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
            (Some(2), "", line.as_str()),
            "{path}"
        );
        assert!(judged.receipt.is_none(), "{path}: a receipt is written");
        assert!(
            !scratch.root.join(format!("out/{label}.record")).exists(),
            "{path}: a test started"
        );
        scratch.git(&["reset", "--quiet", "--hard"]);
        scratch.git(&["clean", "--quiet", "--force", "-d"]);
        scratch.assert_untouched(path);
    }
    let judged = scratch.judge("restored", "d-limit-holds", &[], &[]);
    assert_eq!(judged.code, Some(0), "{}", judged.stderr);
}

/// A temporary directory inside the tree would put the copy and its build output into the tree.
#[test]
fn a_scratch_place_inside_the_tree_exits_2() {
    let scratch = Scratch::new();
    let inside = scratch.top().join("crates");
    let placed = [("TMPDIR", inside.to_str().expect("a text path"))];
    let judged = scratch.judge("inside", "d-limit-holds", &[], &placed);
    let line = "judge-row: no scratch directory: the temporary directory stands inside the tree\n";
    assert_eq!((judged.code, judged.stderr.as_str()), (Some(2), line));
    assert!(judged.receipt.is_none(), "a receipt is written");
    scratch.assert_untouched("the run with its scratch place inside the tree");
}

/// Cargo merges a configuration file of its home, and of each directory above its working
/// directory, into the build's configuration, and a receipt binds the copy's own alone. A run
/// that would read one of either source is refused ahead of the probe, with the file's path on
/// standard error and in no receipt.
#[test]
fn a_cargo_configuration_outside_the_copy_exits_2_ahead_of_the_probe() {
    let scratch = Scratch::new();
    let above = scratch.tmp.join(".cargo");
    fs::create_dir(&above).expect("a directory above the copy");
    let files = [
        scratch.root.join("home/config.toml"),
        scratch.root.join("home/config"),
        above.join("config.toml"),
        above.join("config"),
    ];
    for (at, file) in files.iter().enumerate() {
        fs::write(file, "[build]\nrustflags = [\"-Copt-level=3\"]\n").expect("a configuration");
        let label = format!("configured-{at}");
        let probe = [("STAND_IN_PROBE_EXIT", "1")];
        let judged = scratch.judge(&label, "d-limit-holds", &[], &probe);
        let line = format!(
            "judge-row: the Cargo configuration {} stands outside the copy, and a receipt binds \
             the copy's own alone\n",
            file.display()
        );
        assert_eq!(
            (judged.code, judged.stdout.as_str(), judged.stderr.as_str()),
            (Some(2), "", line.as_str())
        );
        assert!(judged.receipt.is_none(), "a receipt is written");
        fs::remove_file(file).expect("the configuration is removed");
    }
    fs::remove_dir(&above).expect("the directory is removed");
    scratch.assert_untouched("the refused runs");
    let judged = scratch.judge("unconfigured", "d-limit-holds", &[], &[]);
    assert_eq!(judged.code, Some(0), "{}", judged.stderr);
}

/// A run removes what stands at the receipt's path and writes its receipt there, so it refuses
/// a path that names a file the tree tracks, with that file as it stood, and a path whose
/// directory does not stand, ahead of the copy and of any test.
#[test]
fn a_receipt_path_that_names_a_tracked_file_or_no_directory_exits_2_and_removes_nothing() {
    let scratch = Scratch::new();
    let record = scratch.root.join("out/refused.record");
    let run = |receipt: &Path| {
        let file = receipt.to_str().expect("a text path");
        let grammar = ["d-limit-holds", "--ledger", LEDGER, "--lane", "workspace"];
        let rest = [
            "--target",
            "storage_unit",
            "--test",
            TEST,
            "--receipt",
            file,
        ];
        let words = [&grammar[..], &rest].concat();
        let output = scratch.tool(&words, &record).output();
        let output = output.expect("the tool starts");
        let said = String::from_utf8(output.stderr).expect("text on standard error");
        (output.status.code(), output.stdout, said)
    };
    let tracked = scratch.top().join("Cargo.toml");
    let line = "judge-row: the receipt's path Cargo.toml names a tracked file of the tree\n";
    assert_eq!(run(&tracked), (Some(2), Vec::new(), line.to_owned()));
    assert_eq!(
        fs::read_to_string(&tracked).expect("the tracked file"),
        "[workspace]\n"
    );
    fs::remove_file(&tracked).expect("an uncommitted removal");
    assert_eq!(run(&tracked), (Some(2), Vec::new(), line.to_owned()));
    assert!(!tracked.exists(), "a receipt stands at a tracked path");
    scratch.git(&["checkout", "--", "Cargo.toml"]);

    let absent = scratch.root.join("out/absent");
    let line = format!(
        "judge-row: the receipt's directory {} is no directory\n",
        absent.display()
    );
    assert_eq!(
        run(&absent.join("receipt.json")),
        (Some(2), Vec::new(), line)
    );
    assert!(!absent.exists(), "the receipt's directory is made");
    assert!(!record.exists(), "a refused run started a test");
    scratch.assert_untouched("the refused receipts");

    let untracked = scratch.top().join("receipt.json");
    let (code, _, said) = run(&untracked);
    assert_eq!((code, said.as_str()), (Some(0), ""));
    assert!(
        untracked.exists(),
        "a receipt at a path the tree does not track"
    );
}

#[test]
fn a_command_line_outside_the_grammar_exits_2_with_one_line_and_writes_no_receipt() {
    let scratch = Scratch::new();
    let receipt = scratch.receipt("refused");
    let file = receipt.to_str().expect("a text path");
    let lanes = [
        "miri", "loom", "quint", "long-run", "verus", "kani", "tlc", "genmc", "bench",
    ];
    let lanes = lanes.map(|lane| {
        let said = format!("argument --lane: the judge runs no lane '{lane}'");
        (vec!["--lane", lane, "--test", TEST], said)
    });
    let others = [
        (
            vec![
                "--lane",
                "workspace",
                "--target",
                "kestrike",
                "--test",
                TEST,
            ],
            "argument --target: no cargo target of a row: 'kestrike'".to_owned(),
        ),
        (
            vec!["--lane", "workspace", "--test", "storage::a b"],
            "argument --test: no test id of [A-Za-z0-9_:]+: 'storage::a b'".to_owned(),
        ),
        (
            vec!["--lane", "workspace", "--lane", "workspace", "--test", TEST],
            "--lane stands 2 times, not once".to_owned(),
        ),
        (
            vec!["--lane", "workspace", "--test", TEST, "--test", TEST],
            format!("--test names {TEST} twice"),
        ),
        (
            vec!["--lane", "workspace"],
            "--test stands 0 times, and a row selects a test".to_owned(),
        ),
        (
            vec!["--lane", "workspace", "--test", TEST, "--replay"],
            "unrecognized arguments: --replay".to_owned(),
        ),
    ];
    for (words, said) in lanes.into_iter().chain(others) {
        let named = ["d-limit-holds", "--ledger", LEDGER];
        let words = [&named[..], &words[..], &["--receipt", file]].concat();
        let record = scratch.root.join("out/refused.record");
        let refused = scratch
            .tool(&words, &record)
            .output()
            .expect("the tool starts");
        let refused = scratch.read("refused", refused);
        assert_eq!(
            (
                refused.code,
                refused.stdout.as_str(),
                refused.stderr.as_str()
            ),
            (Some(2), "", format!("judge-row: {said}\n").as_str()),
            "{words:?}"
        );
        assert!(!receipt.exists() && !record.exists(), "{words:?}");
    }
    scratch.assert_untouched("the refusals");
}

#[test]
fn a_probe_of_another_release_exits_2_with_the_drift_in_its_receipt_and_starts_no_test() {
    let scratch = Scratch::new();
    let probe = "cargo 1.98.0 (0123abcd 2026-01-01)";
    let judged = scratch.judge("drift", "d-limit-holds", &[], &[("STAND_IN_PROBE", probe)]);
    let detail = format!("version drift: pinned 1.99.0, found {probe}");
    let line = format!("d-limit-holds: live: tool-failure: {detail}\n");
    assert_eq!(
        (judged.code, judged.stdout.as_str()),
        (Some(2), line.as_str())
    );
    let receipt = judged.receipt.expect("a receipt");
    assert_eq!(text(member(&receipt, &["key", "detail"])), detail);
    assert_eq!(member(&receipt, &["key", "tool", "version"]), &Value::Null);
    assert!(
        !scratch.root.join("out/drift.record").exists(),
        "a test started"
    );
    scratch.assert_untouched("the drifted run");

    let failed = scratch.judge(
        "failed",
        "d-limit-holds",
        &[],
        &[("STAND_IN_PROBE_EXIT", "1")],
    );
    let line = "d-limit-holds: live: tool-failure: version drift: pinned 1.99.0, found nothing\n";
    assert_eq!((failed.code, failed.stdout.as_str()), (Some(2), line));
    assert!(
        !scratch.root.join("out/failed.record").exists(),
        "a test started"
    );
}

#[test]
fn a_signal_to_the_judge_stops_the_command_s_group_and_exits_3_with_a_receipt() {
    let scratch = Scratch::new();
    let (hold, receipt) = (scratch.root.join("out/hold"), scratch.receipt("signal"));
    let file = receipt.to_str().expect("a text path");
    let grammar = [
        "d-limit-holds",
        "--ledger",
        LEDGER,
        "--lane",
        "workspace",
        "--target",
        "storage_unit",
    ];
    let words = [&grammar[..], &["--test", TEST, "--receipt", file]].concat();
    let mut tool = scratch.tool(&words, &scratch.root.join("out/signal.record"));
    tool.env("STAND_IN_HOLD", &hold)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = tool.spawn().expect("the tool starts");
    let limit = Instant::now() + Duration::from_secs(120);
    let wait = |what: &str, done: &dyn Fn() -> Option<i32>| loop {
        if let Some(found) = done() {
            break found;
        }
        assert!(Instant::now() < limit, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    };
    let held = || fs::read_to_string(&hold).ok()?.trim().parse().ok();
    let sleeper = wait("the stand-in did not start its sleeper", &held);
    let judge = libc::pid_t::try_from(child.id()).expect("a process id");
    // SAFETY: `kill` takes a process id and a signal number. The judge is a child this test
    // holds unreaped, so its id names it and no other process.
    assert_eq!(unsafe { libc::kill(judge, libc::SIGTERM) }, 0);
    let judged = scratch.read("signal", child.wait_with_output().expect("the tool ends"));
    let line = "d-limit-holds: live: incomplete: stopped by signal 15\n";
    assert_eq!(
        (judged.code, judged.stdout.as_str()),
        (Some(3), line),
        "{}",
        judged.stderr
    );
    let receipt = judged.receipt.expect("a receipt");
    assert_eq!(text(member(&receipt, &["key", "outcome"])), "incomplete");
    wait("the sleeper of the command's group still runs", &|| {
        ended(sleeper).then_some(0)
    });
    scratch.assert_untouched("the stopped run");
}
