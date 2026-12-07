//! The stand-ins the real runner starts in a leg: a test executable and a `cargo`, each Python text
//! that reads the leg's plan, and a stub runner that wraps the real runner. The test executable lists the test only when the carried
//! `table_tests.rs` is in its working directory; by default an attempt passes when `fix.marker` is there
//! and fails with the expected text otherwise, and a `plan.json` entry for the leg, named by the worktree
//! directory, sets another outcome.

use super::support::{EXPECT, FAILED, PASSED};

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
                          "units": os.environ.get("CARGO_PROFILE_RELEASE_CODEGEN_UNITS"),
                          "staged": sorted(os.listdir(tree.parent / "scripts"))}) + "\n")
if leg.get("stage"):
    (tree.parent / "scripts" / leg["stage"]).write_text("left by the base build\n")
if leg.get("replace"):
    Path(leg["replace"]).write_text("import sys\nprint('Traceback (most recent call last): replaced')\nsys.exit(1)\n")
if leg.get("link_runner"):
    copy = tree.parent / "scripts" / "reproduce-test.py"
    copy.unlink()
    copy.symlink_to(leg["link_runner"])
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

/// The stub runner loads the real runner at `REAL` and, by the leg's `stub` mode, stops at once or runs
/// the real runner and changes what it printed or left: no verdict, no announcement, no stderr file,
/// an announcement of the base leg's artifact, or, in the mode `fifo`, the artifact moved aside and a
/// named pipe in its place that [`FEEDER`] fills once the runner has exited. The mode `fifo` places a
/// signal inside the tool's read of the artifact because that read opens the named pipe and blocks on
/// it; a tool that refuses an artifact that is no regular file reads no pipe, and these rows then need
/// another way into that read. In the mode `holder`, the stub writes its process ID to `stub.pid`,
/// leaves a `sleep` that holds its standard error open with its process ID in `holder.pid`, and exits
/// with the real runner's output.
const STUB_RUNNER: &str = r#"import importlib.util, json, os, subprocess, sys
from pathlib import Path
FEEDER = FEEDER_TEXT
spec = importlib.util.spec_from_file_location("real_runner", REAL)
real = importlib.util.module_from_spec(spec)
spec.loader.exec_module(real)
globals().update({name: value for name, value in vars(real).items() if not name.startswith("__")})
if __name__ == "__main__":
    plan = json.loads((Path(os.environ["FAKE_STATE"]) / "plan.json").read_text())
    mode = plan.get(Path.cwd().name, {}).get("stub", "stop")
    if mode == "stop":
        print("Traceback (most recent call last): the runner stopped")
        sys.exit(1)
    done = subprocess.run([sys.executable, REAL, *sys.argv[1:]], capture_output=True, text=True)
    out, err = done.stdout, done.stderr
    own = Path([line for line in err.splitlines() if line.startswith("artifact: ")][-1].split(": ", 1)[1])
    if mode == "no-verdict":
        out = ""
    if mode == "no-artifact":
        err = "".join(line for line in err.splitlines(True) if not line.startswith("artifact: "))
    if mode == "no-stderr":
        own.with_name("attempt-1.stderr").unlink()
    if mode == "other-leg":
        [base] = own.parent.parent.glob("*-base")
        err += f"artifact: {base / 'artifact.json'}\n"
    if mode == "fifo":
        held = own.with_name("artifact.held")
        own.rename(held)
        os.mkfifo(own)
        marker = Path(os.environ["FAKE_STATE"]) / f"{Path.cwd().name}-fed"
        subprocess.Popen([sys.executable, "-c", FEEDER, str(own), str(held), str(marker)],
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                         start_new_session=True)
    if mode == "holder":
        state = Path(os.environ["FAKE_STATE"])
        (state / "stub.pid").write_text(str(os.getpid()))
        holder = subprocess.Popen(["/usr/bin/sleep", "600"], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                  start_new_session=True)
        (state / "holder.pid.new").write_text(str(holder.pid))
        (state / "holder.pid.new").rename(state / "holder.pid")
    sys.stdout.write(out)
    sys.stderr.write(err)
    sys.exit(done.returncode)
"#;

/// The feeder takes the named pipe, the artifact's bytes beside it and the path of a place's marks. It
/// opens the pipe to write once the tool has opened it to read the artifact, writes the pipe's real
/// path as `MARKER.pipe`, creates `MARKER.reached` and waits up to 60 s for `MARKER.signalled`, which
/// the case creates once it has sent its signal. Where that mark is there it creates
/// `MARKER.released`. It then writes the bytes,
/// creates `MARKER.written` and closes the pipe; a write the tool no longer reads fails and leaves no
/// `MARKER.written`. The tool's read lasts until the feeder writes or closes, so the case's signal
/// arrives inside that read.
const FEEDER: &str = r#"
import errno, os, sys, time
fifo, held, marker = sys.argv[1:]
data = open(held, "rb").read()
deadline = time.monotonic() + 60
while True:
    try:
        fd = os.open(fifo, os.O_WRONLY | os.O_NONBLOCK)
        break
    except OSError as error:
        if error.errno != errno.ENXIO or time.monotonic() > deadline:
            raise
        time.sleep(0.01)
with open(marker + ".pipe", "w") as pipe:
    pipe.write(os.path.realpath(fifo))
open(marker + ".reached", "w").close()
until = time.monotonic() + 60
while not os.path.exists(marker + ".signalled") and time.monotonic() < until:
    time.sleep(0.01)
if os.path.exists(marker + ".signalled"):
    open(marker + ".released", "w").close()
time.sleep(0.2)
os.set_blocking(fd, True)
view = memoryview(data)
while view:
    view = view[os.write(fd, view):]
open(marker + ".written", "w").close()
os.close(fd)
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

/// `stub_runner` is the stub runner's text, loading the real runner at `real`.
pub fn stub_runner(real: &std::path::Path) -> String {
    STUB_RUNNER
        .replace("FEEDER_TEXT", &format!("{FEEDER:?}"))
        .replace(
            "REAL",
            &kestrike_tools::text::Text::from_os(real.as_os_str()).repr(),
        )
}
