//! The stand-ins the real runner starts in a leg: a test executable and a `cargo`, each Python text
//! that reads the leg's plan, and a stub runner that wraps the real runner. The test executable lists the test only when the carried
//! `table_tests.rs` is in its working directory; by default an attempt passes when `fix.marker` is there
//! and fails with the expected text otherwise, and a `plan.json` entry for the leg, named by the worktree
//! directory, sets another outcome.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};

use super::support::{BINARY, EXPECT, FAILED, PASSED};
use crate::restart::{
    Start, role_needs_its_token, shell_token, shell_word, started_again, started_by_shell,
};

/// The Python function `record_parent`, which each stand-in of a leg calls as it starts. It reads the
/// stand-in's parent once and writes that id to `<leg>.pid`, then the stand-in's own id and the same
/// parent id, as one line `<own> <parent>`, to `<leg>.standin`, which it renames into place whole. A
/// case that signals the recorded parent reads the pair and signals only where the kernel still names
/// that parent for the stand-in; `support::Fixture::recorded_parent` holds that rule.
const RECORD: &str = r#"def record_parent(state, leg):
    parent = os.getppid()
    (state / f"{leg}.pid").write_text(str(parent))
    (state / f"{leg}.standin.new").write_text(f"{os.getpid()} {parent}\n")
    (state / f"{leg}.standin.new").rename(state / f"{leg}.standin")
"#;

pub fn recorder() -> String {
    format!(
        "import os, sys, time\nfrom pathlib import Path\n{RECORD}\
         record_parent(Path(os.environ[\"FAKE_STATE\"]), sys.argv[1])\ntime.sleep(600)\n"
    )
}

const EXECUTABLE: &str = r#"#!/usr/bin/env python3
import ctypes, json, os, signal, subprocess, sys, time
from pathlib import Path
RECORD_PARENT
state = Path(os.environ["FAKE_STATE"])
tree = Path.cwd()
leg = json.loads((state / "plan.json").read_text()).get(tree.name, {})
test = sys.argv[sys.argv.index("--exact") + 1]
record_parent(state, tree.name)
if "--list" in sys.argv:
    files = {}
    for directory, _, names in os.walk(tree):
        for name in names:
            if name != ".git":
                path = Path(directory, name)
                files[str(path.relative_to(tree))] = path.read_text(errors="surrogateescape")
    (state / f"{tree.name}-tree.json").write_text(json.dumps(files))
    listed = (tree / "table_tests.rs").exists() and "--ignored" not in sys.argv
    print(f"{test}: test" if listed else "")
    sys.exit(0)
outcome = leg.get("attempt") or ("pass" if (tree / "fix.marker").exists() else "fail")
print("running 1 test", flush=True)
if outcome in ("hang", "stubborn"):
    if outcome == "stubborn":
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
    (state / "supervised.pid").write_text(str(os.getpid()))
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(600)"])
    (state / "grandchild.pid.new").write_text(str(child.pid))
    (state / "grandchild.pid.new").rename(state / "grandchild.pid")
    time.sleep(600)
if outcome == "crash":
    # An undumpable process dies of the signal with no core dump, so its end waits on no dump helper of the host
    # and the watchdog counts none. The file holds what the kernel reads as the flag (PR_GET_DUMPABLE) ahead of
    # the signal.
    libc = ctypes.CDLL(None, use_errno=True)
    if libc.prctl(4, 0, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "prctl(PR_SET_DUMPABLE, 0) failed")
    (state / f"{tree.name}.dumpable").write_text(str(libc.prctl(3, 0, 0, 0, 0)))
    os.kill(os.getpid(), signal.SIGSEGV)
if outcome.endswith("-receipt"):
    receipt = Path(os.readlink("/proc/self/fd/1")).parents[1] / "receipt.json"
    if outcome == "block-receipt":
        receipt.mkdir()
    elif outcome == "file-receipt":
        receipt.write_text("planted\n")
    else:
        receipt.symlink_to(state / "planted.txt")
    outcome = "pass"
if outcome == "other-test":
    test, outcome = "storage::device::table_tests::another_test", "fail"
if outcome == "pass":
    print(f"test {test} ... ok\n\nPASSED_LINE")
    sys.exit(0)
if outcome == "stderr-text":
    print(f"thread '{test}' (4242) panicked at stderr_fixture.rs:1:1:\nEXPECT_PLAIN", file=sys.stderr)
text = {"other-text": "assertion failed: the counters moved",
        "stderr-text": "assertion failed: the counters moved",
        "should-panic": "note: panic did not contain expected string\n      panic message: \"the counters moved\"\n"
                        " expected substring: \"zzz\"",
        "non-string": "Box<dyn Any>\nnote: expected panic with string value,\n found non-string value: "
                      "`TypeId(0x1)`\n     expected substring: \"zzz\"",
        "test-message": "test fixture lost a completion",
        "adjacent": "first payload line\nsecond payload line",
        "split": "first payload line\nnote: run with the payload split\nsecond payload line",
        "no-panic": "note: test did not panic as expected at table_tests.rs:9:5"}.get(outcome, EXPECT_TEXT)
kind = " - should panic" if outcome in ("should-panic", "non-string", "no-panic") else ""
print(f"test {test}{kind} ... FAILED\n\nfailures:\n\n---- {test} stdout ----\n\n"
      f"thread '{test}' (4242) panicked at table_tests.rs:9:5:\n{text}\n"
      "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n"
      "note: Some details are omitted, run with `RUST_BACKTRACE=full` for a verbose backtrace.\n"
      "stack backtrace:\n   0: table_tests::frame\n             at ./table_tests.rs:9:5\n\n"
      f"\nfailures:\n    {test}\n\nFAILED_LINE")
sys.exit(101)
"#;

const CARGO: &str = r#"#!/usr/bin/env python3
import fcntl, json, os, subprocess, sys, time
from pathlib import Path
RECORD_PARENT
state = Path(os.environ["FAKE_STATE"])
tree = Path.cwd()
leg = json.loads((state / "plan.json").read_text()).get(tree.name, {})
if sys.argv[1:] == ["-V"]:
    print("cargo 1.99.0 (5f94df478 2026-08-27)")
    sys.exit(0)
if sys.argv[1:2] == ["metadata"]:
    print(json.dumps({"packages": [
        {"name": name, "version": "0.1.0", "manifest_path": str(tree / "Cargo.toml")}
        for name in ("kestrike", "fixture-pkg")
    ]}))
    sys.exit(leg.get("metadata_exit", 0))
record_parent(state, tree.name)
with open(Path(os.environ["CARGO_TARGET_DIR"]) / "red-green.lock", "a") as probe:
    try:
        fcntl.flock(probe, fcntl.LOCK_EX | fcntl.LOCK_NB)
        held = False
    except BlockingIOError:
        held = True
with (state / "builds.txt").open("a") as out:
    out.write(json.dumps({"leg": tree.name, "argv": sys.argv[1:], "lock_held": held, "stdin": sys.stdin.read(),
                          "runner_session": os.getsid(os.getppid()),
                          "target_dir": os.environ.get("CARGO_TARGET_DIR"),
                          "build_dir": os.environ.get("CARGO_BUILD_BUILD_DIR"),
                          "units": os.environ.get("CARGO_PROFILE_RELEASE_CODEGEN_UNITS")}) + "\n")
if leg.get("link_temp"):
    temp = tree.parent
    os.rename(temp, str(temp) + ".moved")
    os.symlink(leg["link_temp"], temp)
if leg.get("unlock"):
    fcntl.flock(0, fcntl.LOCK_UN)
    with open(Path(os.environ["CARGO_TARGET_DIR"]) / "red-green.lock", "a") as probe:
        try:
            fcntl.flock(probe, fcntl.LOCK_EX | fcntl.LOCK_NB)
            (state / "unlocked-held").write_text("false")
            fcntl.flock(probe, fcntl.LOCK_UN)
        except BlockingIOError:
            (state / "unlocked-held").write_text("true")
if leg.get("build_hang"):
    (state / "supervised.pid").write_text(str(os.getpid()))
    child = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(600)"])
    (state / "grandchild.pid.new").write_text(str(child.pid))
    (state / "grandchild.pid.new").rename(state / "grandchild.pid")
    time.sleep(600)
if leg.get("build_exit"):
    print("error: could not compile", file=sys.stderr)
    sys.exit(leg["build_exit"])
target = ({"name": sys.argv[sys.argv.index("--test") + 1], "kind": ["test"]} if "--test" in sys.argv
          else {"name": "kestrike", "kind": ["lib"]})
print(json.dumps({"reason": "compiler-artifact", "target": target,
                  "profile": {"test": True}, "executable": str(state / "kestrike")}))
"#;

/// `executable` is the test executable's text, with the result lines and the expected text set in.
pub fn executable() -> String {
    EXECUTABLE
        .replace("RECORD_PARENT", RECORD)
        .replace("PASSED_LINE", PASSED)
        .replace("FAILED_LINE", FAILED)
        .replace("EXPECT_TEXT", &format!("'{EXPECT}'"))
        .replace("EXPECT_PLAIN", EXPECT)
}

pub fn cargo() -> String {
    CARGO.replace("RECORD_PARENT", RECORD)
}

const STUB_STARTS: &str = "RED_GREEN_STUB_STARTS";
const STUB_ROLE: &str = "red_green::standins::stub";
const FEEDER_STARTED: &str = "RED_GREEN_FEEDER_STARTED";
const FEEDER_ROLE: &str = "red_green::standins::feeder";
/// `WAIT` bounds each stub or feeder wait.
const WAIT: Duration = Duration::from_secs(60);

/// `stub_runner` writes at `path` the POSIX `sh` stub runner: it starts this test executable in the
/// role [`stub`] with the stub's arguments, its standard output as descriptor 3 and its standard error
/// as descriptor 4, and takes its token in `starts`.
pub fn stub_runner(path: &Path, starts: &Path) {
    if !starts.exists() {
        fs::create_dir(starts).expect("the stub's starts directory is made");
    }
    let exe = std::env::current_exe().expect("the test executable is known");
    let text = format!(
        "#!/bin/sh\n{STUB_STARTS}={}\nexport {STUB_STARTS}\n{}exec {} --exact {STUB_ROLE} \
         --test-threads 1 -- \"$@\" 3>&1 4>&2 1>/dev/null 2>/dev/null\n",
        shell_word(starts),
        shell_token(STUB_STARTS),
        shell_word(&exe)
    );
    super::support::executable(path, &text);
}

/// In the leg's `stub` mode `stop`, from `plan.json`, the stub prints a traceback line and exits 1
/// before it starts the tool. In the other modes it forwards the arguments after `--` to the built
/// tool, and its mode can drop the verdict or the announcement, remove the stderr file, announce the
/// base leg's artifact, or, in `fifo` mode, move the artifact aside and leave a named pipe in its
/// place that [`feeder`] fills once the stub has exited. In `holder` mode, the stub writes its process
/// ID to `stub.pid`, leaves a `sleep` that holds its standard error open, records the `sleep` process
/// ID in `holder.pid`, and exits with the tool's output.
#[test]
fn stub() {
    if started_by_shell(STUB_STARTS).is_none() {
        return;
    }
    let state = PathBuf::from(std::env::var_os("FAKE_STATE").expect("the stub has its state"));
    for descriptor in [3, 4] {
        // SAFETY: `fcntl` takes two integers and a flag; the wrapper opened both descriptors.
        let set = unsafe { libc::fcntl(descriptor, libc::F_SETFD, libc::FD_CLOEXEC) };
        assert_eq!(set, 0, "descriptor {descriptor} closes on exec");
    }
    // SAFETY: the wrapper opened descriptors 3 and 4 for this process, and nothing else owns them.
    let (mut out, mut err) = unsafe { (File::from_raw_fd(3), File::from_raw_fd(4)) };
    let here = std::env::current_dir().expect("the working directory is named");
    let leg = here
        .file_name()
        .expect("a leg tree has a name")
        .to_string_lossy();
    let plan = json::parse(&fs::read_to_string(state.join("plan.json")).unwrap_or_default())
        .unwrap_or(Value::Null);
    let mode = match &plan {
        Value::Object(plan) => match plan.get(&leg) {
            Some(Value::Object(step)) => match step.get("stub") {
                Some(Value::String(mode)) => mode.to_string(),
                _ => "stop".to_owned(),
            },
            _ => "stop".to_owned(),
        },
        _ => "stop".to_owned(),
    };
    if mode == "stop" {
        out.write_all(b"Traceback (most recent call last): the runner stopped\n")
            .expect("the line is written");
        std::process::exit(1);
    }
    let args: Vec<OsString> = std::env::args_os()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .collect();
    let done = Command::new(BINARY)
        .args(&args)
        .stdin(Stdio::inherit())
        .output()
        .expect("the built tool runs");
    let mut stdout = String::from_utf8_lossy(&done.stdout).into_owned();
    let mut stderr = String::from_utf8_lossy(&done.stderr).into_owned();
    let own = stderr
        .lines()
        .filter_map(|line| line.strip_prefix("artifact: "))
        .next_back()
        .map(PathBuf::from)
        .expect("the tool names its artifact");
    match mode.as_str() {
        "no-verdict" => stdout.clear(),
        "no-artifact" => {
            stderr = stderr
                .split_inclusive('\n')
                .filter(|line| !line.starts_with("artifact: "))
                .collect();
        }
        "no-stderr" => {
            fs::remove_file(own.with_file_name("attempt-1.stderr")).expect("the file goes");
        }
        "other-leg" => {
            let run = own.parent().and_then(Path::parent).expect("the leg's run");
            let base = fs::read_dir(run)
                .expect("the run lists")
                .map(|entry| entry.expect("an entry lists").path())
                .find(|path| path.to_string_lossy().ends_with("-base"))
                .expect("the base leg's directory stands");
            stderr.push_str(&format!(
                "artifact: {}\n",
                base.join("artifact.json").display()
            ));
        }
        "fifo" => fed(&own, &state.join(format!("{leg}-fed"))),
        "holder" => held(&state, &err),
        _ => {}
    }
    out.write_all(stdout.as_bytes())
        .expect("the output is written");
    err.write_all(stderr.as_bytes())
        .expect("the errors are written");
    std::process::exit(done.status.code().unwrap_or(1));
}

#[test]
fn the_stub_acts_only_where_it_claims_its_token() {
    role_needs_its_token(
        STUB_ROLE,
        &[STUB_STARTS],
        STUB_STARTS,
        "the stub has its state",
    );
}

/// `fed` moves `artifact` aside to `artifact.held`, makes a named pipe at its name and starts
/// [`feeder`] in its own process group so it can outlive the stub.
fn fed(artifact: &Path, marker: &Path) {
    let held = artifact.with_file_name("artifact.held");
    fs::rename(artifact, &held).expect("the artifact moves aside");
    let mut made = Command::new("/usr/bin/mkfifo");
    made.arg(artifact).stdin(Stdio::null());
    assert!(
        made.status().expect("mkfifo runs").success(),
        "the pipe is made"
    );
    let exe = std::env::current_exe().expect("the test executable is known");
    let mut command = Command::new(exe);
    command
        .args(["--exact", FEEDER_ROLE, "--test-threads", "1", "--"])
        .args([artifact.as_os_str(), held.as_os_str(), marker.as_os_str()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let start = Start::of(&mut command, FEEDER_STARTED);
    drop(command.spawn().expect("the feeder starts"));
    let begun = Instant::now();
    while !start.taken() {
        assert!(begun.elapsed() < WAIT, "the feeder claims its start");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `held` writes this process's ID to `stub.pid` and starts a `sleep` that holds `err` as its standard
/// error, with the `sleep` process ID published whole in `holder.pid`.
fn held(state: &Path, err: &File) {
    fs::write(state.join("stub.pid"), std::process::id().to_string()).expect("stub.pid");
    let holder = Command::new("/usr/bin/sleep")
        .arg("600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(err.try_clone().expect("the errors are held")))
        .process_group(0)
        .spawn()
        .expect("the holder starts");
    fs::write(state.join("holder.pid.new"), holder.id().to_string()).expect("holder.pid");
    drop(holder);
    fs::rename(state.join("holder.pid.new"), state.join("holder.pid")).expect("holder.pid");
}

/// The feeder takes three paths in order: the named pipe, the saved artifact and the marker prefix.
/// It opens the pipe to write once the tool has opened it to read the artifact, writes the pipe's
/// real path as `MARKER.pipe`, creates `MARKER.reached` and waits up to 60 s for `MARKER.signalled`,
/// which the case creates after sending its signal. If `MARKER.signalled` exists, the feeder creates
/// `MARKER.released`. It then writes the bytes, creates `MARKER.written` and closes the pipe; a write
/// the tool no longer reads fails and leaves no `MARKER.written`. The tool's read lasts until the
/// feeder writes or closes.
#[test]
fn feeder() {
    if started_again(FEEDER_STARTED).is_none() {
        return;
    }
    let args: Vec<PathBuf> = std::env::args_os()
        .skip_while(|arg| arg != "--")
        .skip(1)
        .map(PathBuf::from)
        .collect();
    let [fifo, held, marker] = args.as_slice() else {
        panic!("the feeder takes a pipe, the bytes and a marker: {args:?}");
    };
    let mark = |suffix: &str| {
        let mut path = marker.clone().into_os_string();
        path.push(suffix);
        PathBuf::from(path)
    };
    let data = fs::read(held).expect("the held artifact reads");
    let begun = Instant::now();
    let mut pipe = loop {
        match OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo)
        {
            Ok(pipe) => break pipe,
            Err(error) if error.raw_os_error() == Some(libc::ENXIO) && begun.elapsed() < WAIT => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("the pipe opens: {error}"),
        }
    };
    let real = fs::canonicalize(fifo).expect("the pipe resolves");
    fs::write(mark(".pipe"), real.as_os_str().as_encoded_bytes()).expect("the pipe's path");
    fs::write(mark(".reached"), "").expect("the reached mark");
    let waited = Instant::now();
    while !mark(".signalled").exists() && waited.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
    }
    if mark(".signalled").exists() {
        fs::write(mark(".released"), "").expect("the released mark");
    }
    std::thread::sleep(Duration::from_millis(200));
    // SAFETY: `pipe` owns the descriptor throughout the call, and `F_SETFL` takes an integer flags
    // argument. Clearing `O_NONBLOCK` lets the write block when the pipe buffer lacks space.
    let cleared = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, 0) };
    assert_eq!(cleared, 0, "the pipe blocks");
    if pipe.write_all(&data).is_ok() {
        fs::write(mark(".written"), "").expect("the written mark");
    }
}
