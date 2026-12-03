#![cfg(target_os = "linux")]
//! The cases run `readiness`: one invokes the tools binary directly by its path as the sole program
//! the case starts, and one runs the launcher `scripts/tool.sh` on the checkout itself.

use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::Text;
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds a run of the binary started by its path.
const WITHIN: Duration = Duration::from_secs(120);
/// `BUILT_WITHIN` bounds a run through the launcher, which builds the binary under `target/tools`
/// when the checkout requires a fresh build.
const BUILT_WITHIN: Duration = Duration::from_secs(1800);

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

/// `Ran` holds a run's exit code, `None` where a signal ended it, and its two output streams.
struct Ran {
    code: Option<i32>,
    out: String,
    err: String,
}

/// `ran` starts `command` with the null device as standard input and two new files of `scratch`,
/// named by `name`, as its standard output and standard error, and waits up to `limit` for its end.
/// The run's process group takes SIGKILL at the limit.
fn ran(mut command: Command, scratch: &Scratch, name: &str, limit: Duration) -> Ran {
    use std::os::unix::process::CommandExt;

    let out = scratch.0.join(format!("{name}.out"));
    let err = scratch.0.join(format!("{name}.err"));
    let file = |path: &Path| File::create_new(path).expect("an output file is made");
    let mut child = command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(file(&out))
        .stderr(file(&err))
        .spawn()
        .expect("the run starts");
    let deadline = Instant::now() + limit;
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
            panic!("{name} ends within {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let text =
        |path: &Path| String::from_utf8(fs::read(path).expect("an output reads")).expect("UTF-8");
    Ran {
        code: status.code(),
        out: text(&out),
        err: text(&err),
    }
}

/// `kestrike-tools <checkout> readiness check --record <path>` exits 2 when `<path>` is absent,
/// with the entry's refusal line on standard error and an empty standard output, and
/// `kestrike-tools <checkout> readiness -h` exits 0 with an empty standard error.
#[test]
fn the_script_run_as_a_command_exits_with_the_status_of_its_check() {
    let scratch = Scratch::new();
    let absent = scratch.0.join("absent.json");
    let started = |words: &[&OsStr]| {
        let mut command = Command::new(BINARY);
        command.arg(tree()).arg("readiness").args(words);
        command
    };
    let refused = ran(
        started(&["check".as_ref(), "--record".as_ref(), absent.as_os_str()]),
        &scratch,
        "absent",
        WITHIN,
    );
    let line = format!(
        "readiness: refused: readiness record {} is unreadable: No such file or directory\n",
        Text::from_os(absent.as_os_str()).repr()
    );
    assert_eq!(
        (refused.code, refused.out.as_str(), refused.err.as_str()),
        (Some(2), "", line.as_str())
    );
    let help = ran(started(&["-h".as_ref()]), &scratch, "help", WITHIN);
    assert_eq!((help.code, help.err.as_str()), (Some(0), ""));
    assert!(
        help.out
            .starts_with("usage: readiness [-h] {check,judge,pin,digest} ...\n")
    );
}

/// `bash scripts/tool.sh readiness check` over the checkout exits 0 with an empty standard error,
/// and its report ends with the verdict line `NOT READY` of the committed record.
#[test]
fn the_launcher_s_check_of_the_checkout_exits_0_with_an_empty_standard_error() {
    let scratch = Scratch::new();
    let top = tree();
    let mut command = Command::new("/bin/bash");
    command
        .arg(top.join("scripts/tool.sh"))
        .args(["readiness", "check"])
        .current_dir(&top);
    let checked = ran(command, &scratch, "check", BUILT_WITHIN);
    assert_eq!(
        (checked.code, checked.err.as_str()),
        (Some(0), ""),
        "{}",
        checked.out
    );
    assert!(checked.out.ends_with("\nNOT READY\n"), "{}", checked.out);
}
