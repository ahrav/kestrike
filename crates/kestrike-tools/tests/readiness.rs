#![cfg(target_os = "linux")]
//! Three cases invoke `readiness` by the tools binary's path; one invokes it through `scripts/tool.sh`
//! on the checkout itself.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::symlink;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use kestrike_tools::json::Text;
use kestrike_tools::paths::DEPTH;
use kestrike_tools::readiness::{PINS, RECORD};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds a run of the binary started by its path.
const WITHIN: Duration = Duration::from_secs(120);
/// `BUILT_WITHIN` bounds a run through the launcher, which builds the binary under `target/tools`
/// when the checkout requires a fresh build.
const BUILT_WITHIN: Duration = Duration::from_secs(1800);
/// `LIMIT` is the soft file size limit of a run under `prlimit`, in bytes.
const LIMIT: usize = 4096;
/// `STACK_LIMIT` is the soft stack limit of a run under `prlimit`, in bytes. The walk of a chain of
/// `DEPTH` links needs more stack than this limit gives the main thread.
const STACK_LIMIT: usize = 256 << 10;
/// `KEPT` names the variables of the test process that reach the launcher: `PATH` holds rustup,
/// Cargo, Python and Git, `HOME`, `RUSTUP_HOME` and `CARGO_HOME` place the toolchains and Cargo's
/// registry, `RUSTUP_TOOLCHAIN` names the toolchain of the Cargo that builds the lister,
/// `CARGO_BUILD_JOBS` caps the jobs of both builds, and `TMPDIR` names the directory of their
/// scratch files.
const KEPT: [&str; 7] = [
    "PATH",
    "HOME",
    "RUSTUP_HOME",
    "CARGO_HOME",
    "RUSTUP_TOOLCHAIN",
    "CARGO_BUILD_JOBS",
    "TMPDIR",
];

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `Scratch` owns a directory made under the scratch root and removes its tree on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("readiness-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("UTF-8")
}

fn started(words: &[&OsStr]) -> Command {
    let mut command = Command::new(BINARY);
    command.arg(tree()).arg("readiness").args(words);
    command
}

/// `kestrike-tools <checkout> readiness check --record <path>` exits 2 when `<path>` is absent,
/// with the entry's refusal line on standard error and an empty standard output, and
/// `kestrike-tools <checkout> readiness -h` exits 0 with an empty standard error.
#[test]
fn the_script_run_as_a_command_exits_with_the_status_of_its_check() {
    let scratch = Scratch::new();
    let absent = scratch.0.join("absent.json");
    let refused: Output = bounded(
        started(&["check".as_ref(), "--record".as_ref(), absent.as_os_str()]),
        WITHIN,
    );
    let line = format!(
        "readiness: refused: readiness record {} is unreadable: No such file or directory\n",
        Text::from_os(absent.as_os_str()).repr()
    );
    assert_eq!(
        (
            refused.status.code(),
            text(refused.stdout),
            text(refused.stderr)
        ),
        (Some(2), String::new(), line)
    );
    let help = bounded(started(&["-h".as_ref()]), WITHIN);
    assert_eq!(
        (help.status.code(), text(help.stderr)),
        (Some(0), String::new())
    );
    assert!(text(help.stdout).starts_with("usage: readiness [-h] {check,judge,pin,digest} ...\n"));
}

/// The root catches SIGXFSZ: under a soft file size limit of `LIMIT` bytes, with SIGXFSZ at its default
/// action and standard output appended to a file of `LIMIT` bytes, `readiness -h` exits 120 with the
/// line of the failed write, where an uncaught SIGXFSZ would end the process. The shell that appends
/// starts under an empty environment, so standard error holds the tool's line alone.
#[test]
fn help_past_the_file_size_limit_exits_120_with_the_write_s_line() {
    let scratch = Scratch::new();
    let out = scratch.0.join("out");
    File::create_new(&out)
        .and_then(|mut full| full.write_all(&[b'x'; LIMIT]))
        .expect("the output file is made and filled");
    let fsize = format!("--fsize={LIMIT}:");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "exec \"$@\" >>\"$0\""])
        .arg(&out)
        .args(["/usr/bin/env", "--default-signal=XFSZ"])
        .args(["/usr/bin/prlimit", fsize.as_str()])
        .arg(BINARY)
        .arg(tree())
        .args(["readiness", "-h"])
        .env_clear();
    let ran = bounded(command, WITHIN);
    assert_eq!((ran.status.code(), ran.status.signal()), (Some(120), None));
    assert_eq!(
        text(ran.stderr),
        "readiness: standard output: File too large (os error 27)\n"
    );
    assert_eq!(fs::read(&out).expect("the output file reads").len(), LIMIT);
}

/// `pinned` starts `readiness pin --record <record>` under an empty environment and a soft stack
/// limit of `STACK_LIMIT` bytes, which `prlimit` sets ahead of its exec of the binary. The limit
/// bounds the main thread's stack with the arguments and the environment on it.
fn pinned(record: &Path) -> Output {
    let mut command = Command::new("/usr/bin/prlimit");
    command
        .arg(format!("--stack={STACK_LIMIT}:"))
        .arg(BINARY)
        .arg(tree())
        .args(["readiness", "pin", "--record"])
        .arg(record)
        .env_clear();
    bounded(command, WITHIN)
}

/// The root runs the entry on a stack that holds `DEPTH` levels of the walk's recursion whatever the
/// stack limit of the main thread. The copy of the committed record holds zeros at its first pin.
/// Under a soft stack limit of `STACK_LIMIT` bytes, `pin` over the head of a chain of `DEPTH` links
/// to the copy exits 0, writes that pin's line on standard output and nothing on standard error,
/// and leaves the committed bytes at the copy and a link at the head, as the control does over the
/// copy itself. With the entry on the main thread the chain's run overflows that stack and the
/// runtime aborts it.
#[test]
fn pin_repairs_a_record_behind_the_deepest_chain_of_links_under_a_stack_limit_of_256_kib() {
    let scratch = Scratch::new();
    let committed = text(fs::read(tree().join(RECORD)).expect("the committed record reads"));
    let (key, file, _) = PINS[0];
    let opening = format!("\"{key}\": \"");
    let at = committed.find(&opening).expect("the record holds the pin") + opening.len();
    let digest = &committed[at..at + 64];
    let zeros = "0".repeat(64);
    assert_ne!(digest, zeros);
    let stale = [&committed[..at], &zeros, &committed[at + 64..]].concat();
    let wrote = format!("wrote pin {key}: {digest} of {file}\n");
    let copy = scratch.0.join("record.json");
    let mut head = copy.clone();
    for link in 1..=DEPTH {
        let next = scratch.0.join(format!("link-{link}"));
        let target = head.file_name().expect("a link names an entry beside it");
        symlink(target, &next).expect("the link is made");
        head = next;
    }
    for (arm, record) in [("no link", &copy), ("the chain of links", &head)] {
        fs::write(&copy, &stale).expect("the stale copy is written");
        let ran = pinned(record);
        assert_eq!(
            (
                ran.status.code(),
                ran.status.signal(),
                text(ran.stdout),
                text(ran.stderr)
            ),
            (Some(0), None, wrote.clone(), String::new()),
            "{arm}"
        );
        assert_eq!(
            text(fs::read(&copy).expect("the record's copy reads")),
            committed,
            "{arm}"
        );
    }
    let kept = fs::symlink_metadata(&head).expect("the head stands");
    assert!(kept.file_type().is_symlink());
}

/// The launcher checks the live catalog and record under an environment of the variables of `KEPT`
/// alone, each with the test process's value. The launcher's shell, Cargo, Python and Git then read
/// their defaults where the test process names a startup file, a trace, a locale, a repository or a
/// target directory.
#[test]
fn the_launcher_s_check_of_the_checkout_exits_0_with_an_empty_standard_error() {
    let top = tree();
    let mut command = Command::new("/bin/bash");
    command
        .arg(top.join("scripts/tool.sh"))
        .args(["readiness", "check"])
        .env_clear()
        .envs(
            KEPT.iter()
                .filter_map(|name| Some((name, std::env::var_os(name)?))),
        )
        .current_dir(&top);
    let checked = bounded(command, BUILT_WITHIN);
    let report = text(checked.stdout);
    assert_eq!(
        (checked.status.code(), text(checked.stderr)),
        (Some(0), String::new()),
        "{report}"
    );
    assert!(report.ends_with("\nNOT READY\n"), "{report}");
}
