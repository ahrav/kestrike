#![cfg(target_os = "linux")]
//! `python3 scripts/verify-receipts.py receipt --job barriers` builds the tools binary before it
//! judges the lane's scan, through `bash scripts/tool.sh --fresh-build`. A case puts a stand-in
//! `bash` first on the verifier's `PATH` and ends the verifier while that build runs.

use std::env;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::temp_dir::make_temp_dir;

use crate::process_support::Stat;
use crate::restart::{executable, shell_word};
use crate::scratch_support::scratch_root;

/// Each case supplies `REVISION` as the expected revision and ends the verifier before the
/// revision check.
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

/// `VERIFIER_WITHIN` bounds the wait for the stand-in build's process id and for its end.
const VERIFIER_WITHIN: Duration = Duration::from_secs(1500);

/// `Fixture` owns a directory under the scratch root that holds the barrier lane's evidence
/// directory with an empty report, the verifier's `TMPDIR` and the directory of the stand-in `bash`.
/// On drop it unlinks the three files a case writes and removes the four directories it made; any
/// other entry keeps its directory in place.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let parent = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        let root = make_temp_dir("verify-scan-", &parent).expect("the scratch directory is made");
        for name in ["evidence", "tmp", "bin"] {
            made(&root.join(name));
        }
        let report = root.join("evidence/report.json");
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&report)
            .unwrap_or_else(|error| panic!("{}: {error}", report.display()));
        file.write_all(b"{}\n").expect("the report is written");
        Self { root }
    }

    /// `marker` is the file the stand-in build writes its process id to.
    fn marker(&self) -> PathBuf {
        self.root.join("build.pid")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for name in ["evidence/report.json", "bin/bash", "build.pid"] {
            let _ = fs::remove_file(self.root.join(name));
        }
        for name in ["evidence", "tmp", "bin", ""] {
            let _ = fs::remove_dir(self.root.join(name));
        }
    }
}

/// `made` creates the directory `path` with mode 0700 and sets that mode so that no umask narrows it.
fn made(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    fs::set_permissions(path, Permissions::from_mode(0o700)).expect("the mode is set");
}

/// `builder` writes to the fixture's `bin`, through the writer child, a stand-in `bash` with `body`
/// below its `#!/bin/sh` line, and returns `bin`, which belongs first on the verifier's `PATH`.
fn builder(fixture: &Fixture, body: &str) -> PathBuf {
    let dir = fixture.root.join("bin");
    executable(&dir.join("bash"), &format!("#!/bin/sh\n{body}\n"));
    dir
}

/// `receipt_command` is `python3 scripts/verify-receipts.py receipt --job barriers` on the fixture's
/// evidence from the checkout's top. The child's environment unsets `GITHUB_STEP_SUMMARY`, sets
/// `TMPDIR` to the fixture's `tmp` and puts `bin` first on `PATH`.
fn receipt_command(fixture: &Fixture, bin: &Path) -> Command {
    let top = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves");
    let mut command = Command::new("python3");
    command
        .current_dir(top)
        .env_remove("GITHUB_STEP_SUMMARY")
        .env("TMPDIR", fixture.root.join("tmp"))
        .arg("scripts/verify-receipts.py")
        .args(["receipt", "--job", "barriers", "--evidence"])
        .arg(fixture.root.join("evidence"))
        .args(["--revision", REVISION]);
    let mut path = OsString::from(bin.as_os_str());
    if let Some(inherited) = env::var_os("PATH") {
        path.push(":");
        path.push(inherited);
    }
    command.env("PATH", path);
    command
}

/// `stopped` starts the verifier on a stand-in build that writes its process id and sleeps 8
/// seconds, waits for the id, sends `number` to the verifier it holds unreaped, reaps it, and
/// returns whether the stand-in's process stands then.
fn stopped(number: libc::c_int) -> bool {
    let fixture = Fixture::new();
    let marker = fixture.marker();
    let bin = builder(
        &fixture,
        &format!("echo $$ > {}\nexec sleep 8", shell_word(&marker)),
    );
    let mut command = receipt_command(&fixture, &bin);
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::restart::waitable().unwrap_or_else(|reason| panic!("no verifier starts: {reason}"));
    let mut child = command.spawn().expect("the verifier starts");
    let deadline = std::time::Instant::now() + VERIFIER_WITHIN;
    let pid = loop {
        if let Some(pid) = fs::read_to_string(&marker)
            .ok()
            .and_then(|text| text.trim().parse::<libc::pid_t>().ok())
        {
            break pid;
        }
        if std::time::Instant::now() >= deadline || child.try_wait().ok().flatten().is_some() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the stand-in build writes no process id");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let verifier = libc::pid_t::try_from(child.id()).expect("a process id");
    // SAFETY: `verifier` is the id of `child`, which this process holds unreaped.
    assert_eq!(
        unsafe { libc::kill(verifier, number) },
        0,
        "the signal is sent"
    );
    child.wait().expect("the verifier is reaped");
    let standing = running(pid);
    while std::time::Instant::now() < deadline && running(pid) {
        std::thread::sleep(Duration::from_millis(50));
    }
    standing
}

/// A zombie counts as exited: this test process adopts orphans while another case holds it as a
/// child subreaper, and reaps none of them.
fn running(pid: libc::pid_t) -> bool {
    Stat::read(pid)
        .unwrap_or_else(|error| panic!("the stand-in's record reads: {error}"))
        .is_some_and(|stat| stat.state != b'Z')
}

/// A verifier handling SIGTERM or SIGINT during a build kills the build's process group and reaps
/// the launcher, so the stand-in is gone once the verifier is; the control arm ends the verifier by
/// SIGKILL, which no handler sees, and finds the stand-in standing.
#[test]
fn a_verifier_ended_by_sigterm_or_sigint_stops_its_build_and_one_killed_leaves_it() {
    assert!(!stopped(libc::SIGTERM), "SIGTERM");
    assert!(!stopped(libc::SIGINT), "SIGINT");
    assert!(stopped(libc::SIGKILL), "SIGKILL");
}
