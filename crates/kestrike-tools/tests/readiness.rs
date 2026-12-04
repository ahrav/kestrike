#![cfg(target_os = "linux")]
//! Two cases invoke `readiness` by the tools binary's path; one invokes it through `scripts/tool.sh`
//! on the checkout itself.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::Text;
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
    let err = scratch.0.join("err");
    let mut full = File::options()
        .append(true)
        .create_new(true)
        .open(&out)
        .expect("the output file is made");
    full.write_all(&[b'x'; LIMIT])
        .expect("the output file is filled");
    let fsize = format!("--fsize={LIMIT}:");
    let mut child = Command::new("/usr/bin/env")
        .args(["--default-signal=XFSZ", "/usr/bin/prlimit", fsize.as_str()])
        .arg(BINARY)
        .arg(tree())
        .args(["readiness", "-h"])
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(full)
        .stderr(File::create_new(&err).expect("the error file is made"))
        .spawn()
        .expect("the run starts");
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `kill` takes the negated id of the group `child` leads, which `try_wait` has not
            // yet reaped.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = child.wait();
            panic!("the run ends within {WITHIN:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!((status.code(), status.signal()), (Some(120), None));
    assert_eq!(
        text(fs::read(&err).expect("the error file reads")),
        "readiness: standard output: File too large (os error 27)\n"
    );
    assert_eq!(fs::read(&out).expect("the output file reads").len(), LIMIT);
}

/// The check runs over the live catalog and record. The test process's own `BASH_ENV` and `SHELLOPTS`
/// would run a startup file or trace the launcher's shell onto standard error, which the case holds
/// empty.
#[test]
fn the_launcher_s_check_of_the_checkout_exits_0_with_an_empty_standard_error() {
    let top = tree();
    let mut command = Command::new("/bin/bash");
    command
        .arg(top.join("scripts/tool.sh"))
        .args(["readiness", "check"])
        .env_remove("BASH_ENV")
        .env_remove("SHELLOPTS")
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
