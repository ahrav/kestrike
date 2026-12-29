use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::check::{BROKEN, NO_VERDICT, Run, checked};
use super::lock::packages;
use super::table::{CELL, IO2_ROW, Lock, ROWS, Row};
use crate::environ::Environ;
use crate::paths::tests::{Scratch, names_in};
use crate::process::{INTERRUPT, Interrupt, install_handlers};
use crate::python::hexdigest;
use crate::restart::{Start, case_id, exempt, started_again};
use crate::stand_in::executable as installed;
use crate::tools::baseline_executor::environment::children;
use crate::tools::baseline_executor::overlay::{IO2, IO2_PACKAGE, Overlay, Patch};

const TESTS: &str = "mod first;\nmod last;\n";
const VOLUME: &str = "one\ntwo\n";
const PATCHED: &str = "one\nbetween\ntwo\n";
const PATCH: &str =
    "--- a/src/volume.rs\n+++ b/src/volume.rs\n@@ -1,2 +1,3 @@\n one\n+between\n two\n";
const START_FORM: &str = "the form for the start commit\n";
const MODULE: [(&str, &str); 6] = [
    ("golden/tape.txt", "a golden file laid beside the module\n"),
    ("src/kind/deep/part.rs", "a file below a directory\n"),
    ("src/kind/form.rs", "the form for this tree\n"),
    ("src/kind/form.start.rs", START_FORM),
    ("src/kind/measure.rs", "the measure case\n"),
    ("src/kind/volume.patch", PATCH),
];
const LAID: [&str; 2] = ["src/kind", "golden/tape.txt"];
const LIMIT: &str = "30m";

/// A commit id that no scratch checkout holds.
const ABSENT: &str = "1234567890123456789012345678901234567890";

/// The stand-in for the build's supervisor: it records its words and starts the command behind
/// the tool's four words, or exits with the code its `.exit` file states.
const SUPERVISOR: &str = "#!/bin/sh\n\
    printf '%s\\n' \"$*\" >> \"$0.args\"\n\
    if [ -f \"$0.exit\" ]; then exit \"$(cat \"$0.exit\")\"; fi\n\
    shift 4\n\
    exec \"$@\"\n";

/// The stand-in for Cargo: it records its words and its working directory and runs the plan of
/// the package it is asked for, or the plan `metadata` for that command.
const CARGO: &str = "#!/bin/sh\n\
    printf '%s\\n' \"$*\" >> \"$0.args\"\n\
    pwd >> \"$0.cwd\"\n\
    plan=$1\n\
    while [ $# -gt 0 ]; do [ \"$1\" = -p ] && plan=$2; shift; done\n\
    [ -f \"$0.$plan\" ] || exit 0\n\
    . \"$0.$plan\"\n";

fn leaked(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

fn host_git() -> PathBuf {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    std::env::split_paths(&path)
        .map(|entry| entry.join("git"))
        .find(|git| {
            fs::metadata(git)
                .is_ok_and(|status| status.is_file() && status.permissions().mode() & 0o111 != 0)
        })
        .expect("the host's PATH holds git")
}

/// A scratch checkout of two commits. The first is the start commit: the file of test modules, a
/// file a patch changes, and nothing at a laid path. The second, `head`, holds the module with
/// both forms and its patch, a golden file beside it, and the module's line.
struct Fixture {
    _scratch: Option<Scratch>,
    root: PathBuf,
    top: PathBuf,
    tmp: PathBuf,
    caller: Environ,
    start: &'static str,
}

impl Fixture {
    /// The fixture's paths and its caller's environment over `root`: the stand-ins' directory
    /// ahead of Git's on `PATH`, and a `HOME` and a `TMPDIR` inside `root`.
    fn over(root: PathBuf) -> Self {
        let [top, bin, home, tmp] = ["top", "bin", "home", "tmp"].map(|name| root.join(name));
        let mut path = OsString::from(&bin);
        path.push(":");
        path.push(host_git().parent().expect("git has a directory"));
        path.push(":/usr/bin:/bin");
        let caller: Environ = vec![
            ("PATH".into(), path),
            ("HOME".into(), home.into()),
            ("TMPDIR".into(), tmp.clone().into()),
        ];
        let start = fs::read_to_string(root.join("start")).unwrap_or_default();
        Self {
            _scratch: None,
            root,
            top,
            tmp,
            caller,
            start: leaked(start),
        }
    }

    fn new() -> Self {
        let scratch = Scratch::new("start-form-overlays");
        let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
        for name in ["top", "bin", "home", "tmp"] {
            fs::create_dir(root.join(name)).expect("a directory of the fixture is made");
        }
        let mut fixture = Self::over(root);
        fixture._scratch = Some(scratch);
        fixture.git(&["init", "--quiet", "--template=", "--initial-branch=main"]);
        fixture.write("src/tests.rs", TESTS);
        fixture.write("src/volume.rs", VOLUME);
        fixture.write("src/cell.rs", "the start commit's cell\n");
        fixture.start = leaked(fixture.committed());
        fs::write(fixture.root.join("start"), fixture.start).unwrap();
        fixture.write("src/tests.rs", "mod first;\nmod kind;\nmod last;\n");
        for (path, text) in MODULE {
            fixture.write(path, text);
        }
        fixture.write("Cargo.lock", LOCK);
        fixture.committed();
        installed(&fixture.root.join("bin/tools"), SUPERVISOR);
        installed(&fixture.root.join("bin/cargo"), CARGO);
        fixture
    }

    /// `git` runs Git in the checkout, in the environment the tool gives its children.
    fn git(&self, args: &[&str]) -> String {
        let ran = Command::new(host_git())
            .arg("-C")
            .arg(&self.top)
            .args([
                "-c",
                "user.name=case",
                "-c",
                "user.email=case@example.invalid",
            ])
            .args(args)
            .env_clear()
            .envs(children(&self.caller))
            .output()
            .expect("git starts");
        let said = String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "git {args:?}: {said}");
        String::from_utf8(ran.stdout).expect("git prints text")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.top.join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory")).unwrap();
        fs::write(path, text).unwrap();
    }

    /// `committed` commits every change of the checkout and returns the commit's id.
    fn committed(&self) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", "a commit of the fixture"]);
        self.git(&["rev-parse", "HEAD"]).trim_end().to_owned()
    }

    /// A row of the fixture named `name`, whose package has the same name: the module and the
    /// golden file laid, the module's line ahead of `mod last;`, and the one patch.
    fn row(&self, name: &'static str) -> Row<'static> {
        let patch = Patch {
            path: "src/kind/volume.patch",
            sha256: leaked(hexdigest(PATCH.as_bytes())),
            file: "src/volume.rs",
            patched: leaked(hexdigest(PATCHED.as_bytes())),
        };
        Row {
            name,
            overlay: Overlay {
                start: self.start,
                laid: &LAID,
                form: ["form.rs", "form.start.rs"],
                tests: "src/tests.rs",
                beside: "mod last;",
                added: "mod kind;",
                ahead: true,
                patches: Box::leak(Box::new([patch])),
            },
            package: name,
            lock: Lock::Tracked,
            install: None,
        }
    }

    /// `run` runs the tool's core over `rows` and returns its exit with what it wrote on standard
    /// output and on standard error.
    fn run(&self, rows: &[Row<'_>]) -> (u8, String, String) {
        let interrupt = Interrupt::new();
        let image = self.root.join("bin/tools");
        let run = Run {
            rows,
            top: &self.top,
            caller: &self.caller,
            image: image.as_os_str(),
            limit: LIMIT,
            interrupt: &interrupt,
        };
        let (mut out, mut said) = (Vec::new(), Vec::new());
        let exit = checked(&run, &mut out, &mut said);
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
        (exit, text(out), text(said))
    }

    /// `plan` gives the stand-in for Cargo the shell text it runs for `package`.
    fn plan(&self, package: &str, text: &str) {
        fs::write(self.root.join(format!("bin/cargo.{package}")), text).unwrap();
    }

    /// What a stand-in recorded beside itself under `name`, and the empty text where it recorded
    /// nothing.
    fn recorded(&self, name: &str) -> String {
        fs::read_to_string(self.root.join("bin").join(name)).unwrap_or_default()
    }

    /// The entries of the scratch directory and the count of the checkout's worktrees: a run that
    /// left nothing behind gives no entry and the one worktree of the checkout itself.
    fn left(&self) -> (Vec<String>, usize) {
        let listed = self.git(&["worktree", "list", "--porcelain"]);
        let trees = listed.lines().filter(|line| line.starts_with("worktree "));
        (names_in(&self.tmp), trees.count())
    }
}

const LOCK: &str = "version = 4\n\n[[package]]\nname = \"kept\"\nversion = \"1.0.0\"\n\
    source = \"registry+https://example.invalid/index\"\nchecksum = \"aa\"\n\n\
    [[package]]\nname = \"left-out\"\nversion = \"2.0.0\"\n";

/// One compiler message of the build, as Cargo writes it on one line: an error with `code`, or
/// none for an empty one, whose primary span stands at `file` and `line`, inside a macro
/// expansion whose call site is `site` where one is given.
fn message(code: &str, said: &str, at: Option<(&str, u64)>, site: Option<(&str, u64)>) -> String {
    let span = |(file, line): (&str, u64), expansion: &str| {
        format!(
            "{{\"file_name\":\"{file}\",\"line_start\":{line},\"is_primary\":true,\
             \"expansion\":{expansion}}}"
        )
    };
    let expansion = site.map_or("null".to_owned(), |site| {
        format!(
            "{{\"span\":{},\"macro_decl_name\":\"m!\"}}",
            span(site, "null")
        )
    });
    let spans = at.map_or(String::new(), |at| span(at, &expansion));
    let code = match code {
        "" => "null".to_owned(),
        code => format!("{{\"code\":\"{code}\",\"explanation\":null}}"),
    };
    format!(
        "{{\"reason\":\"compiler-message\",\"package_id\":\"pkg\",\"message\":{{\"message\":\
         \"{said}\",\"code\":{code},\"level\":\"error\",\"spans\":[{spans}]}}}}"
    )
}

/// The plan of a build that prints `messages` and fails as Cargo does behind a compiler error.
fn failing(messages: &[String]) -> String {
    format!(
        "cat <<'MESSAGES'\n{}\nMESSAGES\nexit 101\n",
        messages.join("\n")
    )
}

/// A row that compiles prints `ROW: compiles over START`, the run exits 0, and no directory and no
/// worktree is left. The build is `cargo check` of the package's library test target at the test
/// profile, with Cargo's JSON messages, under the supervisor and the limit, in a start tree that
/// holds the overlay: the module's line ahead of the line the row names, the start form over the
/// exchanged file, the patched file and the file laid beside the module.
#[test]
fn each_row_that_compiles_prints_one_line_and_leaves_no_tree() {
    let fixture = Fixture::new();
    let keeps = "for file in src/tests.rs src/kind/form.rs src/volume.rs golden/tape.txt; do \
                 cat \"$file\"; done > \"$0.tree\"\nprintf '%s\\n' \"$CARGO_TARGET_DIR\" > \"$0.target\"\n";
    fixture.plan("one", keeps);
    let rows = [fixture.row("one"), fixture.row("two")];
    let start = fixture.start;
    let passed = format!("one: compiles over {start}\ntwo: compiles over {start}\n");
    assert_eq!(fixture.run(&rows), (0, passed, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1), "nothing is left behind");
    let checks = "check --locked -p one --lib --profile test --message-format=json\n\
                  check --locked -p two --lib --profile test --message-format=json\n";
    assert_eq!(fixture.recorded("cargo.args"), checks);
    let supervised = fixture.recorded("tools.args");
    let top = fixture.top.display();
    let first = format!("{top} lane-supervise --drain {LIMIT} cargo check --locked -p one ");
    assert!(supervised.starts_with(&first), "{supervised}");
    let laid = format!(
        "mod first;\nmod kind;\nmod last;\n{START_FORM}{PATCHED}{}",
        MODULE[0].1
    );
    assert_eq!(fixture.recorded("cargo.tree"), laid);
    let (cwd, target) = (
        fixture.recorded("cargo.cwd"),
        fixture.recorded("cargo.target"),
    );
    let tree = cwd.lines().next().expect("the build's working directory");
    let under = format!("{}/kestrike-start-form-", fixture.tmp.display());
    assert!(
        tree.starts_with(&under) && tree.ends_with("/tree"),
        "{tree}"
    );
    assert_eq!(target, format!("{tree}/target\n"));
}

/// A row whose start commit the checkout lacks, as in a shallow clone, gets `no verdict` with the
/// commit named, and no build starts for it; the other row is judged, and the run exits 3. A check
/// that read a failed `git worktree add` as a pass or as a break fails here.
#[test]
fn a_row_whose_start_commit_the_checkout_lacks_gets_no_verdict_and_no_build() {
    let fixture = Fixture::new();
    let mut shallow = fixture.row("one");
    shallow.overlay.start = ABSENT;
    let rows = [shallow, fixture.row("two")];
    let lines = format!(
        "one: no verdict: the start commit {ABSENT} is not in this checkout\n\
         two: compiles over {}\n",
        fixture.start
    );
    assert_eq!(fixture.run(&rows), (NO_VERDICT, lines, String::new()));
    let two = "check --locked -p two --lib --profile test --message-format=json\n";
    assert_eq!(
        fixture.recorded("cargo.args"),
        two,
        "no build of the first row"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A build that fails otherwise than by an error in a laid file is no break: an error in a file
/// that is not laid, an error with no place, a build the supervisor ended at its limit, and a
/// build that fails with no compiler message each give `no verdict` with their cause and exit 3.
#[test]
fn a_build_that_fails_by_no_error_in_a_laid_file_gets_no_verdict_with_its_cause() {
    let fixture = Fixture::new();
    let rows = [fixture.row("one")];
    let outside = message(
        "E0425",
        "cannot find value gone",
        Some(("src/cell.rs", 3)),
        None,
    );
    let unplaced = message("", "linking with cc failed", None, None);
    fixture.plan("one", &failing(&[outside, unplaced]));
    let lines = "one: no verdict: an error outside the laid files: src/cell.rs:3: error[E0425]: \
                 cannot find value gone\n\
                 one: no verdict: an error with no place: error: linking with cc failed\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, lines.to_owned(), String::new())
    );

    fixture.plan(
        "one",
        "echo 'error: failed to run custom build command' >&2\nexit 101\n",
    );
    let unnamed = "one: no verdict: the build failed with no compiler error, Cargo's exit 101\n";
    let shown = "error: failed to run custom build command\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, unnamed.to_owned(), shown.to_owned())
    );

    fs::write(fixture.root.join("bin/tools.exit"), "124").unwrap();
    let limit = format!("one: no verdict: the build passed its limit of {LIMIT}\n");
    assert_eq!(fixture.run(&rows), (NO_VERDICT, limit, String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A file under a laid path that is changed and not committed, or that Git does not track,
/// refuses its row ahead of the worktree: the tool lays `HEAD`'s blobs, so a pass would be read
/// for other bytes than the working files hold.
#[test]
fn a_laid_file_changed_and_not_committed_is_refused_ahead_of_the_worktree() {
    let fixture = Fixture::new();
    let rows = [fixture.row("one")];
    fixture.write("src/kind/measure.rs", "a change that is not committed\n");
    let changed = "one: no verdict: src/kind/measure.rs is changed and not committed\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, changed.to_owned(), String::new())
    );
    fixture.git(&["checkout", "--quiet", "--", "src/kind/measure.rs"]);
    fixture.write("src/kind/added.rs", "a file Git does not track\n");
    let added = "one: no verdict: src/kind/added.rs is changed and not committed\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, added.to_owned(), String::new())
    );
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1), "no worktree was made");
}

/// An error in the start tree's exchanged file is named by the start form's path at `HEAD`, with
/// its line, and an error inside a macro expansion by the laid file that holds the call. Beside a
/// row with no verdict the run prints both rows' lines and exits 1, whichever row comes first: an
/// exit taken from the last row alone would be 3 in one of the two orders.
#[test]
fn a_broken_row_and_a_row_with_no_verdict_give_both_lines_and_exit_1_in_either_order() {
    let fixture = Fixture::new();
    let exchanged = message(
        "E0599",
        "no method named ring",
        Some(("src/kind/form.rs", 7)),
        None,
    );
    let expanded = message(
        "E0560",
        "struct has no field named rest",
        Some(("src/cell.rs", 2)),
        Some(("src/kind/measure.rs", 12)),
    );
    fixture.plan("one", &failing(&[exchanged, expanded]));
    let mut shallow = fixture.row("two");
    shallow.overlay.start = ABSENT;
    let broken = "one: src/kind/form.start.rs:7: error[E0599]: no method named ring\n\
                  one: src/kind/measure.rs:12: error[E0560]: struct has no field named rest\n";
    let absent = format!("two: no verdict: the start commit {ABSENT} is not in this checkout\n");
    let first = fixture.run(&[fixture.row("one"), shallow]);
    assert_eq!(first, (BROKEN, format!("{broken}{absent}"), String::new()));
    let second = fixture.run(&[shallow, fixture.row("one")]);
    assert_eq!(second, (BROKEN, format!("{absent}{broken}"), String::new()));
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

/// A row whose start commit tracks no lock takes `HEAD`'s, which Cargo adapts once. A lock that
/// leaves a package of `HEAD`'s out builds, and one that adds a package, or holds one at another
/// version, refuses the row ahead of its build.
#[test]
fn a_lock_that_cargo_adapts_by_adding_or_moving_a_package_refuses_the_row() {
    let fixture = Fixture::new();
    let mut row = fixture.row("one");
    row.lock = Lock::Head;
    let rows = [row];
    let cut = "cat > Cargo.lock <<'LOCK'\nversion = 4\n\n[[package]]\nname = \"kept\"\n\
               version = \"1.0.0\"\nsource = \"registry+https://example.invalid/index\"\n\
               checksum = \"aa\"\nLOCK\n";
    fixture.plan("metadata", cut);
    let passed = format!("one: compiles over {}\n", fixture.start);
    assert_eq!(fixture.run(&rows), (0, passed, String::new()));
    let ran = fixture.recorded("cargo.args");
    let both = "metadata --format-version 1\n\
                check --locked -p one --lib --profile test --message-format=json\n";
    assert_eq!(
        ran, both,
        "the lock is adapted once, ahead of the locked build"
    );

    fixture.plan("metadata", &cut.replace("1.0.0", "1.0.1"));
    let moved = "one: no verdict: Cargo adds or moves the package kept 1.0.1 in the lock it \
                 adapts from HEAD's\n";
    assert_eq!(
        fixture.run(&rows),
        (NO_VERDICT, moved.to_owned(), String::new())
    );
    assert_eq!(
        fixture.recorded("cargo.args").lines().count(),
        3,
        "no build of that row"
    );
    assert_eq!(fixture.left(), (Vec::new(), 1));
    let rows = packages(LOCK);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1], ["left-out", "2.0.0", "", ""].map(str::to_owned));
}

/// A lay that the overlay's own checks refuse is no verdict with the lay's words, and the start
/// tree it made goes with the row's directory.
#[test]
fn a_lay_that_its_checks_refuse_gets_no_verdict_and_leaves_no_tree() {
    let fixture = Fixture::new();
    let mut row = fixture.row("one");
    let mut patch = row.overlay.patches[0];
    patch.sha256 = leaked(hexdigest(b"another patch"));
    row.overlay.patches = Box::leak(Box::new([patch]));
    let refused = "one: no verdict: the lay failed: src/kind/volume.patch is not the patch at \
                   its digest\n";
    assert_eq!(
        fixture.run(&[row]),
        (NO_VERDICT, refused.to_owned(), String::new())
    );
    assert_eq!(fixture.recorded("cargo.args"), "", "no build starts");
    assert_eq!(fixture.left(), (Vec::new(), 1));
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The row `cell` holds each constant that the cell's recipe states for the lay by hand: the start
/// commit, the four laid paths, the two binding files, the module's line ahead of `mod
/// warm_cycle;`, and each patch and each file a patch changes at the digest the recipe checks. The
/// case reads the recipe as text, so a constant that drifts from it fails here. The row `io2` is
/// the overlay of the baseline executor's kind itself, and the table holds the two rows.
#[test]
fn the_table_s_rows_are_the_cell_as_its_recipe_states_it_and_the_kind_io2_itself() {
    let cell = &CELL.overlay;
    let path = format!("{}/start-commit-recipe.md", cell.laid[0]);
    let recipe = fs::read_to_string(checkout().join(&path)).expect("the cell's recipe reads");
    let holds = |line: String| {
        let found = recipe.lines().filter(|held| **held == line).count();
        assert!(found >= 1, "the recipe holds the line {line:?}");
    };
    holds(format!("start={}", cell.start));
    holds(format!("cell={}", cell.laid[0]));
    let measure = "crates/kestrike-tools/tests/measure";
    holds(format!("measure={measure}"));
    let golden =
        ["tape.jsonl", "samples.jsonl", "workload.json"].map(|name| format!("{measure}/{name}"));
    assert_eq!(cell.laid[1..], golden.each_ref().map(String::as_str));
    holds(
        "overlay=(\"$cell\" \"$measure/tape.jsonl\" \"$measure/samples.jsonl\" \
         \"$measure/workload.json\")"
            .to_owned(),
    );
    holds(format!("parent={}", cell.tests));
    let [form, start_form] = cell.form;
    holds(format!(
        "cp --remove-destination \"$tree/$cell/{start_form}\" \"$tree/$cell/{form}\""
    ));
    holds(format!(
        "sed -i 's/^{}$/{}\\n{}/' \"$tree/$parent\"",
        cell.beside, cell.added, cell.beside
    ));
    assert!(
        cell.ahead,
        "the module's line goes ahead of the line beside it"
    );
    let volume = "crates/kestrike/src/storage/volume";
    holds(format!("volume={volume}"));
    let names: Vec<&str> = cell.patches.iter().map(|patch| patch.path).collect();
    let patches = ["warmed.patch", "tick.patch"].map(|name| format!("{}/{name}", cell.laid[0]));
    assert_eq!(names, patches.each_ref().map(String::as_str));
    holds("git -C \"$tree\" apply \"$cell/warmed.patch\" \"$cell/tick.patch\"".to_owned());
    for patch in cell.patches {
        let [laid, file] = [
            (patch.path, cell.laid[0], "$cell"),
            (patch.file, volume, "$volume"),
        ]
        .map(|(path, under, named)| path.replacen(under, named, 1));
        holds(format!("{}  $tree/{laid}", patch.sha256));
        holds(format!("{}  $tree/{file}", patch.patched));
    }
    assert_eq!(
        (CELL.name, CELL.package, CELL.lock),
        ("cell", "kestrike", Lock::Head)
    );
    let io2 = &IO2_ROW.overlay;
    assert_eq!(
        (
            io2.start, io2.laid, io2.form, io2.tests, io2.beside, io2.added, io2.ahead
        ),
        (
            IO2.start, IO2.laid, IO2.form, IO2.tests, IO2.beside, IO2.added, IO2.ahead
        )
    );
    assert_eq!(
        (IO2_ROW.name, IO2_ROW.package, IO2_ROW.lock),
        ("io2", IO2_PACKAGE, Lock::Tracked)
    );
    assert_eq!(ROWS.map(|row| row.name), ["cell", "io2"]);
}

/// The start forms under the hardware tests that no row builds, each with the reason.
const EXCEPTED: [(&str, &str); 2] = [
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2_duties/host_form.start.rs",
        "its lay over the start commit of the kind io2 is stated in the decision record and made \
         by no tool",
    ),
    (
        "crates/kestrike/src/storage/device/spdk/hardware_tests/io2_journal/volume_form.start.rs",
        "its lay does not build: the journal module calls items the start tree lacks through no \
         form",
    ),
];

/// `unrowed` walks `under` below `top` and returns each file named `*start.rs`, by its path below
/// `top`, that is neither the start form of a row nor an excepted path, in ascending order.
fn unrowed(top: &Path, under: &str, rows: &[Row<'_>], excepted: &[(&str, &str)]) -> Vec<String> {
    let forms: Vec<String> = rows
        .iter()
        .map(|row| format!("{}/{}", row.overlay.module(), row.overlay.form[1]))
        .collect();
    let (mut pending, mut found) = (vec![PathBuf::from(under)], Vec::new());
    while let Some(directory) = pending.pop() {
        let listed = fs::read_dir(top.join(&directory)).expect("a directory of the walk reads");
        for entry in listed.map(|entry| entry.expect("an entry of the walk reads")) {
            let path = directory.join(entry.file_name());
            let named = path
                .to_str()
                .expect("a path of the walk is text")
                .to_owned();
            if entry.file_type().expect("an entry's type reads").is_dir() {
                pending.push(path);
            } else if named.ends_with("start.rs")
                && !forms.contains(&named)
                && !excepted.iter().any(|(path, _)| *path == named)
            {
                found.push(named);
            }
        }
    }
    found.sort();
    found
}

/// Every file named `*start.rs` under the hardware tests is the start form of a row of the table
/// or an excepted path with its reason, and each excepted path stands: a start form that gains no
/// row fails here, and so does an exception whose file is gone.
#[test]
fn each_start_form_under_the_hardware_tests_has_a_row_or_a_stated_exception() {
    let top = checkout();
    let under = "crates/kestrike/src/storage/device/spdk/hardware_tests";
    assert_eq!(unrowed(&top, under, &ROWS, &EXCEPTED), Vec::<String>::new());
    for (path, reason) in EXCEPTED {
        assert!(top.join(path).is_file(), "{path} stands");
        assert!(!reason.is_empty(), "{path} states its reason");
    }
    for row in ROWS {
        let form = format!("{}/{}", row.overlay.module(), row.overlay.form[1]);
        assert!(top.join(&form).is_file(), "{form} stands");
    }
}

/// The walk names a start form that has no row and no exception: in a scratch tree with a row's
/// start form, an excepted one and one more, it returns the one more, at any depth.
#[test]
fn the_walk_names_a_start_form_that_has_no_row_and_no_exception() {
    let scratch = Scratch::new("start-form-walk");
    let files = [
        "under/kind/form.start.rs",
        "under/kind/form.rs",
        "under/excepted/host_form.start.rs",
        "under/deep/more/binding_start.rs",
        "beside/other.start.rs",
    ];
    for file in files {
        let path = scratch.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
    }
    let mut row = IO2_ROW;
    row.overlay.laid = &["under/kind"];
    row.overlay.form = ["form.rs", "form.start.rs"];
    let excepted = [("under/excepted/host_form.start.rs", "a stated reason")];
    let unheld = unrowed(&scratch.0, "under", &[row], &excepted);
    assert_eq!(unheld, ["under/deep/more/binding_start.rs"]);
    assert_eq!(unrowed(&scratch.0, "under", &[row], &[]).len(), 2);
}

const SIGNAL_START: &str = "KESTRIKE_START_FORM_SIGNAL_START";
const SIGNAL_ROOT: &str = "KESTRIKE_START_FORM_SIGNAL_ROOT";

/// The stand-in for the supervisor of a build that runs until it is stopped: it records its
/// process id, and the SIGTERM that ends it.
const RUNNING: &str = "#!/bin/sh\n\
    trap 'echo TERM > \"$0.signal\"; exit 143' TERM\n\
    echo $$ > \"$0.pid\"\n\
    while :; do sleep 0.05; done\n";

/// The role of a process that runs the tool's core over the fixture another process made, with
/// the tool's own signal handlers, and exits with the core's exit.
fn signal_role() -> ! {
    let root = PathBuf::from(std::env::var_os(SIGNAL_ROOT).expect("the role is given its root"));
    let fixture = Fixture::over(root);
    install_handlers().expect("the role installs the tool's handlers");
    let image = fixture.root.join("bin/tools");
    let rows = [fixture.row("one")];
    let run = Run {
        rows: &rows,
        top: &fixture.top,
        caller: &fixture.caller,
        image: image.as_os_str(),
        limit: LIMIT,
        interrupt: &INTERRUPT,
    };
    let exit = exempt(|| checked(&run, &mut Vec::new(), &mut Vec::new()));
    std::process::exit(i32::from(exit));
}

fn stands_within(path: &Path, limit: std::time::Duration) -> bool {
    let start = std::time::Instant::now();
    while start.elapsed() < limit {
        if path.exists() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    path.exists()
}

/// SIGINT, SIGHUP and SIGTERM, each sent while the build runs, end the build through its
/// supervisor, remove the row's directory and the worktree, and exit with 128 plus the signal's
/// number. SIGKILL ends the build as well, by the supervisor's parent-death signal, and leaves the
/// tree. A removal on the good way out alone fails the first three, and a build that outlives the
/// tool fails all four.
#[test]
fn a_signal_ends_the_build_and_a_caught_one_removes_the_tree() {
    const NAME: &str = "a_signal_ends_the_build_and_a_caught_one_removes_the_tree";
    if started_again(SIGNAL_START).is_some() {
        signal_role();
    }
    let limit = std::time::Duration::from_secs(60);
    for (signal, number) in [("INT", 2), ("HUP", 1), ("TERM", 15), ("KILL", 9)] {
        let fixture = Fixture::new();
        installed(&fixture.root.join("bin/tools"), RUNNING);
        let mut role = Command::new("env");
        role.arg("--default-signal=INT,HUP,TERM")
            .arg(std::env::current_exe().expect("the test executable is named"))
            .args([
                "--exact",
                &case_id(module_path!(), NAME),
                "--test-threads=1",
            ])
            .env(SIGNAL_ROOT, &fixture.root)
            .env("LLVM_PROFILE_FILE", "/dev/null")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        let start = Start::of(&mut role, SIGNAL_START);
        let mut role = role.spawn().expect("the role starts");
        let started = stands_within(&fixture.root.join("bin/tools.pid"), limit);
        let sent = Command::new("kill")
            .args(["-s", signal, &role.id().to_string()])
            .status();
        let ended = role.wait().expect("the role is reaped");
        assert!(started, "{signal}: the role started the build's supervisor");
        assert!(sent.is_ok_and(|sent| sent.success()), "{signal} is sent");
        start.expect_taken();
        let stopped = stands_within(&fixture.root.join("bin/tools.signal"), limit / 3);
        if !stopped {
            let pid = fs::read_to_string(fixture.root.join("bin/tools.pid"));
            let pid = pid.expect("the supervisor's id reads");
            let _ = Command::new("kill").args(["-KILL", pid.trim()]).status();
        }
        assert!(stopped, "{signal}: the build's supervisor took SIGTERM");
        let (left, trees) = fixture.left();
        match signal {
            "KILL" => {
                assert_eq!(ended.code(), None, "SIGKILL ended the role");
                assert_eq!((left.len(), trees), (1, 2), "SIGKILL leaves the tree");
            }
            _ => {
                assert_eq!(ended.code(), Some(128 + number), "{signal}");
                assert_eq!((left, trees), (Vec::new(), 1), "{signal} leaves nothing");
            }
        }
    }
}
