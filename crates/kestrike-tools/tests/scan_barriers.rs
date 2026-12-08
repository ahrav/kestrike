#![cfg(target_os = "linux")]
//! The tools binary runs each command of `scan-barriers` once on files a case writes, and `-h`. The
//! stand-in demangler answers `--version` by writing its environment to a file, so a case reads the
//! environment the tool handed its child. Each run has standard input on the null device and both
//! output streams on files of the case's scratch directory.

use std::fs;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::temp_dir::make_temp_dir;

use crate::restart::waitable;
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);
/// `REAPED` bounds the wait for a child killed past `WITHIN`.
const REAPED: Duration = Duration::from_secs(10);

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
        Self(make_temp_dir("scan-barriers-", &root).expect("the scratch directory is made"))
    }

    fn arg(&self, name: &str) -> String {
        self.0
            .join(name)
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `executable` pipes `text` to a child shell that runs `cat` with its output redirected to `path`.
/// Keeping the write descriptor in the writer prevents a concurrently forked test child from
/// inheriting it and causing `execve` of the stand-in to fail with `ETXTBSY`.
fn executable(path: &Path, text: &str) {
    let mut writer = Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 700 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the stand-in's writer starts");
    std::io::Write::write_all(
        &mut writer.stdin.take().expect("the writer's input is a pipe"),
        text.as_bytes(),
    )
    .expect("the stand-in's text reaches the writer");
    let status = writer.wait().expect("the stand-in's writer is reaped");
    assert!(status.success(), "the stand-in is written: {status}");
}

/// `ran` starts `kestrike-tools <checkout> scan-barriers <args>` in its own process group, with
/// `prefix` (as `env --ignore-signal=CHLD`) ahead of the binary where it is not empty, and with
/// `RECORD` naming the file the stand-in writes. It returns the exit code and both streams, and
/// kills the child's process group past [`WITHIN`].
fn ran(
    scratch: &Scratch,
    prefix: &[&str],
    env: &[(&str, &str)],
    args: &[&str],
) -> (Option<i32>, String, String) {
    let (out, err) = (scratch.0.join("out"), scratch.0.join("err"));
    let mut words = prefix.iter().copied();
    let mut command = Command::new(words.next().unwrap_or(BINARY));
    if !prefix.is_empty() {
        command.args(words).arg(BINARY);
    }
    command
        .arg(tree())
        .arg("scan-barriers")
        .args(args)
        .env("RECORD", scratch.0.join("record"))
        .env("SCAN_BARRIERS_CASE", "handed on")
        .envs(env.iter().copied())
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(fs::File::create(&out).expect("the output file is made"))
        .stderr(fs::File::create(&err).expect("the error file is made"));
    waitable().unwrap_or_else(|reason| panic!("the run is not started: {reason}"));
    let mut child = command.spawn().expect("the run starts");
    let deadline = Instant::now() + WITHIN;
    let status = loop {
        if let Some(status) = child.try_wait().expect("the run is waited on") {
            break status;
        }
        if Instant::now() >= deadline {
            let pid = libc::pid_t::try_from(child.id()).expect("a process id");
            // SAFETY: `waitable` passed, so SIGCHLD leaves an exited child unreaped, and this thread
            // is the child's one waiter: `child` stands unreaped and `-pid` names the group it leads.
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let reaped = Instant::now() + REAPED;
            while matches!(child.try_wait(), Ok(None)) && Instant::now() < reaped {
                std::thread::sleep(Duration::from_millis(10));
            }
            panic!("the run ends within {WITHIN:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let read = |path: &Path| fs::read_to_string(path).expect("a stream file reads");
    (status.code(), read(&out), read(&err))
}

const STAND_IN: &str = "#!/bin/sh\nif [ \"$1\" = --version ]; then env > \"$RECORD\"; echo 'stand-in 1.0'; exit 0; fi\nexec cat\n";

#[test]
fn each_command_runs_through_the_binary_with_the_caller_s_environment() {
    let scratch = Scratch::new();
    let none: &[(&str, &str)] = &[];
    executable(&scratch.0.join("demangler"), STAND_IN);
    let (code, out, _) = ran(&scratch, &[], none, &["-h"]);
    assert_eq!(code, Some(0));
    assert!(out.starts_with("usage: scan-barriers [-h] {limits,select,identity,scan,judge} ...\n"));
    let (code, out, _) = ran(&scratch, &[], none, &["limits"]);
    assert_eq!((code, out.lines().count()), (Some(0), 2));
    let executable_path = scratch.0.join("kestrike-1");
    fs::write(&executable_path, b"").expect("the executable is written");
    let message = format!(
        r#"{{"reason": "compiler-artifact", "executable": "{}", "profile": {{"test": true}}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#,
        executable_path.display()
    );
    fs::write(scratch.0.join("build.json"), format!("{message}\n")).expect("written");
    fs::write(scratch.0.join("pins.txt"), "- rustc 1.99.0\n").expect("written");
    let build = scratch.arg("build.json");
    let (code, out, err) = ran(&scratch, &[], none, &["select", "--cargo-json", &build]);
    assert_eq!(
        (code, out, err),
        (
            Some(0),
            format!("{}\n", executable_path.display()),
            String::new()
        )
    );
    let (pins, identity) = (scratch.arg("pins.txt"), scratch.arg("identity.json"));
    let lane = [
        ("CARGO_PROFILE_DEV_LTO", "false"),
        ("GITHUB_JOB", "barriers"),
    ];
    let (code, _, err) = ran(
        &scratch,
        &[],
        &lane,
        &[
            "identity",
            "--cargo-json",
            &build,
            "--target-features",
            "neon",
            "--pins",
            &pins,
            "--output",
            &identity,
        ],
    );
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let written = fs::read_to_string(scratch.0.join("identity.json")).expect("the identity reads");
    assert!(
        written.contains("\"lto\": \"false\"") && written.contains("\"GITHUB_JOB\": \"barriers\""),
        "{written}"
    );
    fs::write(scratch.0.join("x"), b"MZ").expect("written");
    let (x, report, demangler) = (
        scratch.arg("x"),
        scratch.arg("report.json"),
        scratch.arg("demangler"),
    );
    let (code, _, err) = ran(
        &scratch,
        &[],
        none,
        &[
            "scan",
            "--executable",
            &x,
            "--output",
            &report,
            "--demangler",
            &demangler,
        ],
    );
    assert_eq!(
        (code, err.as_str()),
        (Some(2), "scan-barriers: refused: not an ELF file\n")
    );
    let record =
        fs::read_to_string(scratch.0.join("record")).expect("the stand-in wrote its record");
    assert!(
        record
            .lines()
            .any(|line| line == "SCAN_BARRIERS_CASE=handed on"),
        "{record}"
    );
    let report = fs::read_to_string(scratch.0.join("report.json")).expect("the report reads");
    assert!(report.contains("\"stand-in 1.0\""), "{report}");
    let digest = "e".repeat(64);
    fs::write(
        scratch.0.join("extents.json"),
        format!(r#"{{"machine": "aarch64", "sha256": "{digest}", "sites": {{}}}}"#),
    )
    .expect("written");
    let extents = scratch.arg("extents.json");
    let (code, out, _) = ran(&scratch, &[], none, &["judge", "--extents", &extents]);
    assert_eq!(code, Some(0));
    assert!(
        out.starts_with(r#"{"credited":false,"sha256":"eeee"#),
        "{out}"
    );
    let missing = scratch.arg("missing.json");
    let (code, _, err) = ran(&scratch, &[], none, &["select", "--cargo-json", &missing]);
    assert_eq!(code, Some(2));
    assert!(
        err.starts_with("scan-barriers: refused: [Errno 2] No such file or directory: "),
        "{err}"
    );
}

/// A start with SIGCHLD ignored exits 2 with the refusal line before any command runs; the control
/// arm starts with SIGCHLD at its default action and prints the limits with exit 0.
#[test]
fn a_start_with_sigchld_ignored_is_refused() {
    let scratch = Scratch::new();
    let none: &[(&str, &str)] = &[];
    let (code, out, err) = ran(
        &scratch,
        &["env", "--ignore-signal=CHLD"],
        none,
        &["limits"],
    );
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert!(err.starts_with("scan-barriers: refused: SIGCHLD"), "{err}");
    let (code, out, _) = ran(
        &scratch,
        &["env", "--default-signal=CHLD"],
        none,
        &["limits"],
    );
    assert_eq!((code, out.lines().count()), (Some(0), 2));
}
