#![cfg(target_os = "linux")]

//! The built tool `start-form-overlays` by its command line: the usage fault, the rows of a
//! checkout that holds neither start commit, and a standard output that refuses the lines. The
//! cases of the tool's own directory hold the lay, the build's reads and the signals over a
//! scratch checkout with rows of its own, which the built tool cannot take: its two rows name
//! start commits that a scratch checkout does not hold. So no case here builds a start form, and
//! the built tool's two real rows are run on a checkout of the repository alone.

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::paths::tests::Scratch;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const CELL: &str = "a6887b8829ef52ac6262eb9e3ec8a1675a2bddf3";
const IO2: &str = "430275f9df4520fac3c0244232bde336efae994f";

/// `git` runs Git in `top` in a cleared environment: the test process's `PATH`, `top` as `HOME`
/// and no configuration of the system's.
fn git(top: &Path, args: &[&str]) {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let ran = crate::git_support::unmaintained(&mut Command::new("git"))
        .arg("-C")
        .arg(top)
        .args([
            "-c",
            "user.name=case",
            "-c",
            "user.email=case@example.invalid",
        ])
        .args(args)
        .env_clear()
        .env("PATH", path)
        .env("HOME", top)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git starts");
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "git {args:?}: {said}");
}

/// A scratch checkout of one commit, which holds neither start commit, and an empty scratch
/// directory of mode 0700 for the tool beside it: a umask of 002 leaves a new directory writable
/// by its group, and the tool refuses a scratch directory of that mode. The cases' root is one
/// that `scratch_root` has judged: no directory above the fixture is another user's to write,
/// which the tool asks of the directories above its scratch directory.
fn shallow() -> Scratch {
    let scratch = Scratch::within(scratch_root(), "start-form-overlays");
    let top = scratch.0.join("top");
    for directory in [&top, &scratch.0.join("tmp")] {
        fs::create_dir(directory).expect("a directory of the fixture is made");
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
            .expect("the directory's mode is set");
    }
    git(&top, &["init", "--quiet", "--template="]);
    fs::write(top.join("tracked"), "a file of the checkout\n").unwrap();
    git(&top, &["add", "tracked"]);
    git(&top, &["commit", "--quiet", "--message", "the one commit"]);
    scratch
}

/// The tool's command over the checkout of `scratch`, in an environment of the test process's
/// `PATH`, the checkout as `HOME` and the fixture's scratch directory.
fn tool(scratch: &Scratch, args: &[&str]) -> Command {
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    let top = scratch.0.join("top");
    let mut tool = Command::new(BINARY);
    tool.arg(&top).arg("start-form-overlays").args(args);
    tool.env_clear().env("PATH", path).env("HOME", &top);
    tool.env("TMPDIR", scratch.0.join("tmp"))
        .stdin(Stdio::null());
    tool
}

fn ran(mut tool: Command) -> (Option<i32>, String, String) {
    let output = tool.output().expect("the tool starts");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the tool writes text");
    (
        output.status.code(),
        text(output.stdout),
        text(output.stderr),
    )
}

#[test]
fn an_argument_that_names_no_row_and_a_second_one_give_the_usage_line_and_exit_2() {
    let scratch = shallow();
    let usage = (
        Some(2),
        String::new(),
        "usage: start-form-overlays [cell|io2]\n".to_owned(),
    );
    for args in [&["--help"][..], &["io"], &["io2 "], &[""], &["io2", "cell"]] {
        assert_eq!(ran(tool(&scratch, args)), usage, "{args:?}");
    }
}

/// A row's name judges that row alone: the other row prints no line and takes no part in the exit.
/// A tool that judged every row whatever its caller named prints both lines here.
#[test]
fn a_row_s_name_judges_that_row_alone() {
    let scratch = shallow();
    for (name, start) in [("cell", CELL), ("io2", IO2)] {
        let line =
            format!("{name}: no verdict: the start commit {start} is not in this checkout\n");
        assert_eq!(ran(tool(&scratch, &[name])), (Some(3), line, String::new()));
    }
}

/// In a checkout that holds neither start commit, as a clone of depth 1 does, each row gets `no
/// verdict` with its commit named and the tool exits 3: a missing start commit reads neither as a
/// pass nor as a broken form. Nothing is made in the scratch directory.
#[test]
fn a_checkout_without_the_start_commits_gets_no_verdict_for_each_row_and_exit_3() {
    let scratch = shallow();
    let lines = format!(
        "cell: no verdict: the start commit {CELL} is not in this checkout\n\
         io2: no verdict: the start commit {IO2} is not in this checkout\n"
    );
    assert_eq!(ran(tool(&scratch, &[])), (Some(3), lines, String::new()));
    let made = fs::read_dir(scratch.0.join("tmp")).unwrap().count();
    assert_eq!(made, 0, "nothing is made in the scratch directory");
}

/// A standard output that refuses the rows' lines gives exit 120 behind one line on standard
/// error that names the stream, over a full device and over a pipe whose reader has gone; a
/// closed descriptor, where the lines go nowhere, keeps the rows' own exit. The rows of this
/// checkout get no verdict, so the case holds the built tool's streams; that a run which would
/// exit 0 exits 120 is held by a unit case of the tool's directory, over a row that compiles.
#[test]
fn a_standard_output_that_refuses_the_rows_lines_gives_exit_120() {
    let scratch = shallow();
    let unwritten = "start-form-overlays: standard output takes no line\n";
    let mut full = tool(&scratch, &[]);
    full.stdout(File::options().write(true).open("/dev/full").unwrap());
    assert_eq!(ran(full), (Some(120), String::new(), unwritten.to_owned()));
    let (reader, writer) = std::io::pipe().expect("a pipe is made");
    drop(reader);
    let mut piped = tool(&scratch, &[]);
    piped.stdout(writer);
    assert_eq!(ran(piped), (Some(120), String::new(), unwritten.to_owned()));
    let mut closed = Command::new("sh");
    closed.args(["-c", "exec \"$@\" >&-", "sh"]);
    closed
        .arg(BINARY)
        .arg(scratch.0.join("top"))
        .arg("start-form-overlays");
    let path = std::env::var_os("PATH").expect("the test process has a PATH");
    closed
        .env_clear()
        .env("PATH", path)
        .env("HOME", scratch.0.join("top"));
    closed
        .env("TMPDIR", scratch.0.join("tmp"))
        .stdin(Stdio::null());
    assert_eq!(ran(closed), (Some(3), String::new(), String::new()));
}
