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
/// `RECORD` is the committed readiness record's path under the checkout.
const RECORD: &str = "verification/readiness/failover.json";
/// `KEPT` names the variables of the test process that reach the launcher: `PATH` holds rustup,
/// Cargo, Python and Git, `HOME`, `RUSTUP_HOME` and `CARGO_HOME` place the toolchains and Cargo's
/// registry, and `RUSTUP_TOOLCHAIN` names the toolchain of the Cargo that builds the lister.
const KEPT: [&str; 5] = [
    "PATH",
    "HOME",
    "RUSTUP_HOME",
    "CARGO_HOME",
    "RUSTUP_TOOLCHAIN",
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
/// line of the failed write, where an uncaught SIGXFSZ would end the process.
#[test]
fn help_past_the_file_size_limit_exits_120_with_the_write_s_line() {
    let scratch = Scratch::new();
    let out = scratch.0.join("out");
    let mut full = File::options()
        .append(true)
        .create_new(true)
        .open(&out)
        .expect("the output file is made");
    full.write_all(&[b'x'; LIMIT])
        .expect("the output file is filled");
    drop(full);
    let fsize = format!("--fsize={LIMIT}:");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", "exec \"$@\" >>\"$0\""])
        .arg(&out)
        .args(["/usr/bin/env", "--default-signal=XFSZ"])
        .args(["/usr/bin/prlimit", fsize.as_str()])
        .arg(BINARY)
        .arg(tree())
        .args(["readiness", "-h"]);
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
/// stack limit of the main thread: under a soft stack limit of `STACK_LIMIT` bytes, `pin` over the
/// head of a chain of `DEPTH` links to a copy of the committed record exits 0 with both streams empty
/// and leaves the copy as it is, as the control does over the copy itself. With the entry on the
/// main thread the chain's run overflows that stack and the runtime aborts it.
#[test]
fn pin_resolves_a_record_behind_the_deepest_chain_of_links_under_a_stack_limit_of_256_kib() {
    let scratch = Scratch::new();
    let committed = fs::read(tree().join(RECORD)).expect("the committed record reads");
    let copy = scratch.0.join("record.json");
    File::create_new(&copy)
        .and_then(|mut made| made.write_all(&committed))
        .expect("the record's copy is written");
    let mut head = copy.clone();
    for link in 1..=DEPTH {
        let next = scratch.0.join(format!("link-{link}"));
        let target = head.file_name().expect("a link names an entry beside it");
        symlink(target, &next).expect("the link is made");
        head = next;
    }
    for (arm, record) in [("no link", &copy), ("the chain of links", &head)] {
        let ran = pinned(record);
        assert_eq!(
            (
                ran.status.code(),
                ran.status.signal(),
                text(ran.stdout),
                text(ran.stderr)
            ),
            (Some(0), None, String::new(), String::new()),
            "{arm}"
        );
        assert_eq!(
            fs::read(&copy).expect("the record's copy reads"),
            committed,
            "{arm}"
        );
    }
}

/// The launcher checks the live catalog and record under an environment of the variables of `KEPT`
/// alone, each with the test process's value.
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
