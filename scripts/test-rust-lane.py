#!/usr/bin/env python3
"""Cancel lane steps the way the Actions runner does and check what survives.

On cancellation the runner sends SIGINT to the step's shell process, waits 7.5
seconds, sends SIGTERM, waits 2.5 seconds, then kills the process tree. Each
test runs a lane step's `run:` text from agent-checks.yml under the runner's
`bash -eo pipefail` shell, with a stub `cargo` on PATH whose long command
takes a second to exit after SIGTERM. A test sends the SIGINT once the long
command has recorded its process ID and waits for the step to end by the
lane's stop handler, however long this host takes over it. Each long command
records the stop signal it receives, and a step has ended well only when
every one has: a command the handler reached by its last KILL alone would
outlive the runner's kill of the step's shell. When the step process has
exited, no process carrying the step's RUNNER_TRACKING_ID may remain: a
survivor would still be writing evidence while the `if: always()` Summary and
Evidence steps run.

Further checks guard the workflow's shape and the lane script's evidence:
every Rust lane installs the pinned toolchains under its own bound, while
checker lanes verify their provisioned prerequisites. `needs` orders jobs
without binding them to one runner, and every lane's job timeout keeps a
ten-minute margin above its prerequisites and run; a command failure anywhere
in the script still writes `failure.txt` for the always-run upload.
"""

import ast
import contextlib
import ctypes
import gzip
import hashlib
import importlib.util
import json
import os
import platform
import re
import shlex
import shutil
import signal
import stat
import struct
import subprocess
import sys
import textwrap
import tempfile
import time
import unittest
import uuid
from pathlib import Path
from typing import Any, Dict, Optional

ROOT = Path(__file__).resolve().parents[1]
WORKFLOW = ROOT / ".github/workflows/agent-checks.yml"
# The hardware job waits for a provisioned host, so it runs from its own workflow and holds back only itself.
HARDWARE_WORKFLOW = ROOT / ".github/workflows/hardware.yml"


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


genmc_fixture = load("test_judge_genmc", ROOT / "scripts/test-judge-genmc.py")
select_fixture = load("test_select_tests", ROOT / "scripts/test-select-tests.py")
LANES = ("preflight", "workspace", "campaigns", "search", "fuzz-smoke", "long-run", "search-nightly", "isa-x86-64", "isa-aarch64", "loom", "miri", "asan", "qemu", "sweep", "rc11", "verus", "genmc", "kani", "tlc", "quint", "fuzz", "quarantine", "plants",
         "hardware", "fis", "barriers", "tag-compare-x86-64", "tag-compare-aarch64")
# The jobs that need a native AArch64 host, and their runner selectors.
AARCH64 = {"barriers": "[self-hosted, linux, arm64, kestrike-aarch64-native]",
           "isa-aarch64": "[self-hosted, linux, arm64, kestrike-isa-aarch64]",
           "tag-compare-aarch64": "[self-hosted, linux, arm64, kestrike-aarch64-native]"}
# Jobs that run on a GitHub-hosted runner on every event.
HOSTED = {"comment-policy", "lane-script", "rust-format", "rust-gate"}
# Jobs that run on a dedicated host rather than the shared pool: the hardware and FIS hosts, and the native
# x86-64 host whose CPU carries every feature the x86-64 architecture qualification lane declares.
DEDICATED = {"hardware": '[self-hosted, linux, "${{ matrix.arch }}", kestrike-hardware]',
             "fis": "[self-hosted, linux, x64, kestrike-fis]",
             "isa-x86-64": "[self-hosted, linux, x64, kestrike-isa-x86-64]"}
# The jobs of the hardware workflow: the gate reads the completed agent-checks run, then the lane and the FIS
# campaign run for it, each on its own registration.
HARDWARE_JOBS = {"gate", "hardware", "fis"}
CHECKER_LANES = ("rc11",)
RUST_LANES = tuple(lane for lane in LANES if lane not in CHECKER_LANES)
# A lane whose cases run in a job other than the one that judges and credits them: the Quint shards run the cases
# and the `quint` job joins their evidence.
RUNNERS = {"quint": "quint-shard"}
MARGIN_MINUTES = 10
# Steps a job runs beside its lane, each under its own evidence directory, with the deadline constants of
# rust-lane.sh its budget must cover.
ADDED_STEPS = {"isa-aarch64": {"tsan": ("TSAN_BUILD_MINUTES", "TSAN_RUN_MINUTES", "TSAN_CONTROL_MINUTES"),
                               "litmus": ("LITMUS_BUILD_MINUTES", "LITMUS_RUN_MINUTES")}}
SIGINT_GRACE = 7.5
# The seconds a case gives an event it waits for and then judges: the end of a stopped step, a process's leaving.
# The figure bounds a hang. No case passes or fails by how long the event took within it.
HANG = 120

STUB_CARGO = r"""#!/usr/bin/env bash
[ -z "${STUB_ENV_DUMP:-}" ] || env > "$STUB_ENV_DUMP"

if [ -n "${STUB_ENV:-}" ]; then
  if [ -n "${CARGO_ENCODED_RUSTFLAGS+set}" ]; then
    echo "encoded=[$CARGO_ENCODED_RUSTFLAGS] $*"
  else
    echo "encoded unset $*"
  fi >> "$STUB_ENV"
fi
case " $* " in
  *" config get "*) echo "${STUB_CARGO_CONFIG:-{\}}"; exit 0 ;;
  *" kani list "*) [ -z "${STUB_LISTING:-}" ] || { cp "$STUB_LISTING" kani-list.json; exit 0; } ;;&
  *" tree "*) echo "loom v$LOOM"; exit 0 ;;
  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
  *" miri setup "*) exit 0 ;;
  *" miri --version "*) echo "miri 0.1.0 (stub)"; exit 0 ;;
  *" --no-run --message-format=json-render-diagnostics "*) [ -z "${STUB_BUILD:-}" ] || { cat "$STUB_BUILD"; exit 0; } ;;
  *" -Zbuild-std "*" --no-run ") [ -z "${STUB_RUN:-}" ] || exit 0 ;;
  *" --list --ignored "*) [ -z "${STUB_IGNORED:-}" ] || { cat "$STUB_IGNORED"; exit 0; } ;;
  *" --list "*) [ -z "${STUB_LIST:-}" ] || { cat "$STUB_LIST"; exit 0; } ;;
  *" --exact "*"::negative_control_"*) [ -z "${STUB_CONTROL:-}" ] || { cat "$STUB_CONTROL"; exit "${STUB_CONTROL_EXIT:-1}"; } ;;&
  *) [ -z "${STUB_RUN:-}" ] || { cat "$STUB_RUN"; exit "${STUB_RUN_EXIT:-0}"; } ;;
esac
[ -z "${STUB_EXIT:-}" ] || exit "$STUB_EXIT"
trap 'echo "$$" >> "$STUB_PIDS.stopped"; sleep 1; exit 143' TERM
echo "$$" >> "$STUB_PIDS"
while :; do sleep 0.1; done
"""


# A stub `cargo` for the Kani lane's batches: the listing writes every declared harness, and a run prints Kani's
# terse output for the harnesses its argv names, each at its declared covers and unreachable count. The harness
# STUB_FAIL names fails one check, and at STUB_HANG's harness the run records its pid and waits to be stopped. At
# STUB_LINGER's harness the run forks a process that ignores TERM and records its pid, and the run goes on once the
# pid is recorded, so the lane's drain finds the process in the group. A run of STUB_SLOW's harness takes two seconds
# before it prints. With STUB_NO_LISTING set, the listing exits 0 and writes nothing.
KANI_STUB = """#!/usr/bin/env python3
import importlib.util, json, os, signal, sys, time
from pathlib import Path

args = sys.argv[1:]
if "config" in args:
    print("{}")
    sys.exit(0)
spec = importlib.util.spec_from_file_location("judge_kani", Path(os.environ["STUB_ROOT"]) / "scripts/judge-kani.py")
judge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(judge)
expected = judge.declaration()
if args[:2] == ["kani", "list"]:
    if os.environ.get("STUB_NO_LISTING"):
        sys.exit(0)
    Path("kani-list.json").write_text(json.dumps({"standard-harnesses": {"src/lib.rs": sorted(expected["harnesses"])}}))
    sys.exit(0)
names = [args[at + 1] for at in range(len(args) - 1) if args[at] == "--harness"]
with open(os.environ["STUB_KANI_LOG"], "a") as log:
    log.write(" ".join(names) + "\\n")
if os.environ.get("STUB_HANG") in names:
    with open(os.environ["STUB_PIDS"], "a") as pids:
        pids.write(f"{os.getpid()}\\n")
    while True:
        time.sleep(0.1)
if os.environ.get("STUB_SLOW") in names:
    time.sleep(2)
if os.environ.get("STUB_LINGER") in names:
    ready, recorded = os.pipe()
    if os.fork() == 0:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        with open(os.environ["STUB_PIDS"], "a") as pids:
            pids.write(f"{os.getpid()}\\n")
        os.write(recorded, b"1")
        while True:
            time.sleep(0.1)
    os.read(ready, 1)
print("Kani Rust Verifier 0.68.0 (cargo plugin)")
print("CBMC 6.11.0")
failed = 0
for index, name in enumerate(names):
    declared = expected["harnesses"][name]
    unreachable, bad = declared["unreachable"], name == os.environ.get("STUB_FAIL")
    failed += bad
    print(f"Thread {index % 2}: Checking harness {name}...")
    print(f"Thread {index % 2}: ")
    print("VERIFICATION RESULT:")
    print(f" ** {int(bad)} of {max(40, unreachable + 1)} failed" + (f" ({unreachable} unreachable)" if unreachable else ""))
    print(f" ** {declared['covers']} of {declared['covers']} cover properties satisfied")
    print("VERIFICATION:- FAILED" if bad else "VERIFICATION:- SUCCESSFUL")
    print("Verification Time: 1.25s")
print("Manual Harness Summary:")
print(f"Complete - {len(names) - failed} successfully verified harnesses, {failed} failures, {len(names)} total.")
sys.exit(1 if failed else 0)
"""

# A stub rustc's `--print cfg` prints `lse` only when its arguments hold `-C` followed by
# `target-feature=+lse` as two arguments, as rustc reads them.
STUB_LSE = ("previous=; for argument; do [ \"$previous $argument\" != '-C target-feature=+lse' ] || "
            "echo 'target_feature=\"lse\"'; previous=$argument; done")


def env_dump(path):
    """The variables of the `env` output at `path`, one `NAME=value` per line."""
    return dict(line.split("=", 1) for line in Path(path).read_text().splitlines() if "=" in line)


def lane_commands(text):
    """Map each lane to the `run:` text of the step that launches it.

    Handles the two forms the workflow uses: an inline scalar and a folded
    `>-` block, whose lines join with single spaces.
    """
    lines = text.splitlines()
    commands = {}
    for index, line in enumerate(lines):
        found = re.match(r"^(\s*)run: (.*)$", line)
        if not found:
            continue
        indent, value = len(found.group(1)), found.group(2)
        if value == ">-":
            body = []
            for following in lines[index + 1:]:
                if following.strip() and len(following) - len(following.lstrip()) <= indent:
                    break
                body.append(following.strip())
            value = " ".join(part for part in body if part)
        lane = re.search(r"scripts/rust-lane\.sh ([\w-]+)", value)
        if lane and lane.group(1) in LANES:
            commands[lane.group(1)] = value
    return commands


def workflow_jobs(text):
    """Map each workflow job to its YAML body."""
    jobs, name = {}, None
    for line in text.partition("\njobs:\n")[2].splitlines():
        found = re.match(r"^  ([\w-]+):$", line)
        if found:
            name = found.group(1)
            jobs[name] = []
        elif name:
            jobs[name].append(line)
    return {name: "\n".join(body) for name, body in jobs.items()}


PROFILE_CHOICE = re.compile(r"_PROFILE: >-\n\s+\$\{\{ github\.event_name == '(\w+)' && '(\w+)' \|\| '(\w+)' \}\}")


def gate_lanes(text, event, loom_modules):
    """The lanes whose evidence the rust-gate selects on `event`, keyed (job, module) as the aggregate keys them.

    A lane is a selected job with a credit step, or the barrier job, whose scan report stands in for its receipt.
    A Loom lane is one per module, and a GenMC, Kani or TLC lane carries the profile its job's environment picks
    for `event`.
    """
    jobs = workflow_jobs(text)
    lanes = set()
    for job in load("verify_receipts", ROOT / "scripts/verify-receipts.py").selected_jobs(event):
        body = jobs[job]
        if job != "barriers" and f"verify-receipts.py credit --job {job}" not in body:
            continue
        if job == "loom":
            lanes |= {("loom", module) for module in loom_modules}
        elif "_PROFILE: >-" in body:
            when, chosen, otherwise = matched(PROFILE_CHOICE, body).groups()
            lanes.add((job, chosen if event == when else otherwise))
        else:
            lanes.add((job, None))
    return lanes


def rust_jobs(text):
    """Map each lane that needs Rust toolchains rather than a provisioned checker to the job that runs its cases."""
    jobs = workflow_jobs(text)
    return {lane: jobs[RUNNERS.get(lane, lane)] for lane in RUST_LANES if RUNNERS.get(lane, lane) in jobs}


def tracked(marker):
    """Live processes whose environment carries RUNNER_TRACKING_ID=marker. A process that leaves between two of the
    reads of it is not listed."""
    needle = f"RUNNER_TRACKING_ID={marker}\0".encode()
    found = []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            if needle not in (entry / "environ").read_bytes():
                continue
            stat = (entry / "stat").read_text()
            listed = (entry / "cmdline").read_bytes()
        except OSError:
            continue
        if stat[stat.rindex(")") + 2] == "Z":
            continue
        found.append((int(entry.name), listed.replace(b"\0", b" ").decode().strip()))
    return found


def host_cpu(cpuinfo):
    """The CPU name `target_dir` keys the target cache with: the x86 `model name`, else the first AArch64 core's
    implementer and part."""
    fields = {}
    for line in cpuinfo.splitlines():
        key, _, value = line.partition(": ")
        fields.setdefault(key.rstrip(), value)
    if "model name" in fields:
        return fields["model name"]
    return f"implementer {fields['CPU implementer']} part {fields['CPU part']}"


def matched(pattern, text, flags=0, message=None):
    """Return the first match of `pattern` in `text`; a text the pattern misses fails the test here."""
    match = re.search(pattern, text, flags)
    if match is None:
        raise AssertionError(message or f"{pattern!r} matched nothing")
    return match


def measured_run(lane):
    """The seconds the lane script declares for the longest run of `lane`'s scheduled profile on the runner class
    that runs it, with the comment that stands above the declaration."""
    found = matched(rf"(?m)((?:^#.*\n)+){lane}_MEASURED_SECONDS=(\d+)$", (ROOT / "scripts/rust-lane.sh").read_text())
    return int(found[2]), found[1]


def default_sigint():
    """Give a process the default SIGINT before it runs a lane. A runner's step starts with it, and a non-interactive
    bash cannot trap a signal it started with ignored, which a test run started as a shell's background job passes
    to its children."""
    signal.signal(signal.SIGINT, signal.SIG_DFL)


def reap_orphans():
    """Make a process the reaper of its orphaned descendants before it runs a shell (`PR_SET_CHILD_SUBREAPER`). Bash
    reaps each child that exits, one it adopted included, so a group whose last member has exited is empty at the
    shell's next probe on any host, one whose PID 1 reaps no orphan included."""
    libc, child_subreaper = ctypes.CDLL(None, use_errno=True), 36
    if libc.prctl(child_subreaper, 1, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "prctl(PR_SET_CHILD_SUBREAPER)")


def fill_landlock_layers():
    """Put a process in sixteen Landlock domains, the most the kernel stacks, before it runs a lane: the kernel then
    refuses the lane's processes one more, as a kernel without Landlock refuses the first. Each of the sixteen
    forbids the making of a block device and nothing else."""
    libc = ctypes.CDLL(None, use_errno=True)
    no_new_privs, create_ruleset, restrict_self, make_block = 38, 444, 446, 1 << 11
    if libc.prctl(no_new_privs, 1, 0, 0, 0) != 0:
        raise OSError(ctypes.get_errno(), "prctl(PR_SET_NO_NEW_PRIVS)")
    for _ in range(16):
        ruleset = libc.syscall(create_ruleset, struct.pack("=Q", make_block), 8, 0)
        if ruleset < 0 or libc.syscall(restrict_self, ruleset, 0) != 0:
            raise OSError(ctypes.get_errno(), "a Landlock layer")
        os.close(ruleset)


def landlock_refusal():
    """The line with which this host's kernel refuses a Landlock ruleset that handles truncation, or None where it
    offers one. The kernel's own version query answers, not scripts/peak-rss.py."""
    libc = ctypes.CDLL(None, use_errno=True)
    create_ruleset, version = 444, 1
    abi = libc.syscall(create_ruleset, None, 0, version)
    if abi < 0:
        return f"landlock_create_ruleset: {os.strerror(ctypes.get_errno())}"
    return None if abi >= 3 else f"Landlock ABI {abi} handles no truncation"


def plant_lock(path, text):
    """Create `path` holding `text` where no name stands there and return the new file's stat. Where a file or a link
    stands at the name, a link to a missing target included, write nothing and return None. The create is exclusive,
    so a file another process puts at the name is never opened, and the stat is of the file this call created."""
    try:
        descriptor = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o644)
    except FileExistsError:
        return None
    with os.fdopen(descriptor, "w") as file:
        file.write(text)
        file.flush()
        return os.fstat(descriptor)


def wait_exit(process, seconds):
    try:
        process.wait(timeout=seconds)
        return True
    except subprocess.TimeoutExpired:
        return False


def process(pid):
    """The state, the parent, the process group and the name of the process at `pid`, as /proc states them; None where
    no process stands at the ID. A zombie stands at its ID, in state `Z`, until its parent has reaped it."""
    try:
        stat = Path(f"/proc/{pid}/stat").read_text()
    except OSError:
        return None
    state, parent, group = stat[stat.rindex(")") + 2:].split()[:3]
    return state, int(parent), int(group), stat[stat.index("(") + 1:stat.rindex(")")]


# ptrace(2) requests and the option that marks a system call's stop with bit 7 of its signal.
PTRACE_SYSCALL, PTRACE_DETACH, PTRACE_SEIZE, PTRACE_INTERRUPT, PTRACE_O_TRACESYSGOOD = 24, 17, 0x4206, 0x4207, 1
SYSCALL_STOP = signal.SIGTRAP | 0x80


def trace(request, pid, data=0):
    """One ptrace(2) request on `pid`. `data` is the options of a seize and the signal a resumed process receives."""
    libc = ctypes.CDLL(None, use_errno=True)
    libc.ptrace.restype = ctypes.c_long
    if libc.ptrace(ctypes.c_long(request), ctypes.c_long(pid), ctypes.c_void_p(0), ctypes.c_void_p(data)) == -1:
        raise OSError(ctypes.get_errno(), f"ptrace({request:#x}) of {pid}: {os.strerror(ctypes.get_errno())}")


# A worker the fuzz lane drives: `--seeds` writes the plan's seeds, the planted control audits and aborts, a seed
# pass passes every seed it names, and a timed run loads its seeds and prints the plan's counts line for its target.
FUZZ_WORKER = textwrap.dedent("""\
    #!/usr/bin/env python3
    import json, os, sys
    from pathlib import Path
    plan, args = json.loads(os.environ["STUB_FUZZ_PLAN"]), sys.argv[1:]
    if args[0] == "--seeds":
        for name in plan["seeds"].get(args[1], ["one"]):
            (Path(args[2]) / f"{name}.input").write_text(name)
        sys.exit(0)
    target, rest = args[1], args[args.index("--") + 1:]
    if target == "planted":
        print("fuzz: audited and tore down planted: planted: complete violation", file=sys.stderr)
        print("==1== ERROR: libFuzzer: deadly signal", file=sys.stderr)
        sys.exit(1)
    if any(arg.startswith("-max_total_time=") for arg in rest):
        seeds = len(list(Path(rest[-1]).iterdir()))
        print(f"INFO: seed corpus: files: {seeds} min: 1b max: 1b", file=sys.stderr)
        print("Done 500 runs in 20 second(s)", file=sys.stderr)
        print(plan["lines"][target], file=sys.stderr)
    else:
        print(f"fuzz: {target} executed={len(rest)} pass={len(rest)} unsuccessful=0 invalid=0 incomplete=0 "
              "unsupported=0 failure=0", file=sys.stderr)
""")


class LaneCancellation(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-lane-")
        self.addCleanup(self.temp.cleanup)
        self.dir = Path(self.temp.name)
        self.marker = f"lane-test-{uuid.uuid4()}"
        self.addCleanup(self.kill_tracked)
        stub = self.dir / "bin"
        stub.mkdir()
        (stub / "cargo").write_text(STUB_CARGO)
        (stub / "cargo").chmod(0o755)
        (stub / "rustc").write_text(
            '#!/usr/bin/env bash\ncase " $* " in\n'
            '  *" --print sysroot "*) echo "${STUB_SYSROOT:-/stub-sysroot}" ;;\n'
            '  *" -vV "*) echo "rustc ${1#+} (stub)"; echo "LLVM version: 22.1.8" ;;\n'
            '  *) echo "rustc ${1#+} (stub)" ;;\nesac\n')
        (stub / "rustc").chmod(0o755)
        (stub / "ldd").write_text('#!/usr/bin/env bash\nprintf \'\\tlibLLVM.so.22.1 => %s (0x00007f00)\\n\' "$STUB_LDD_LIBLLVM"\n')
        (stub / "ldd").chmod(0o755)
        self.pids = self.dir / "pids"
        # Where a long command of a cancel case records the stop signal it handles, by its process ID.
        self.stopped = Path(f"{self.pids}.stopped")
        self.env = dict(
            os.environ,
            PATH=f"{stub}:{os.environ['PATH']}",
            STABLE="1.99.0",
            NIGHTLY="nightly-2026-07-27",
            CARGO_FUZZ="0.13.2",
            LOOM="0.7.2",
            HERDTOOLS7="7.58",
            LLVM="22.1.8",
            SPDK_COMMIT="spdk-commit",
            SPDK_VERSION="25.5.1",
            DPDK_COMMIT="dpdk-commit",
            DPDK_VERSION="25.03.0",
            SPDK_PKG_CONFIG_PATH=str(self.dir / "pkgconfig"),
            KESTRIKE_HARDWARE_PLATFORM="x86_64-nitro-ebs",
            EVIDENCE=str(self.dir / "evidence"),
            GITHUB_STEP_SUMMARY=str(self.dir / "summary.md"),
            RUNNER_TRACKING_ID=self.marker,
            STUB_PIDS=str(self.pids),
        )
        self.env.pop("WEAKEN_BUILD_RECORD", None)
        self.commands = lane_commands(WORKFLOW.read_text() + HARDWARE_WORKFLOW.read_text())

    def test_quint_summary_accepts_core_replay_and_blocked_cases(self):
        evidence = Path(self.env["EVIDENCE"])
        evidence.mkdir()
        (evidence / "report.json").write_text(json.dumps({"credited": True, "cases": {
            "detect-replay": {"command": "replay", "traces": 2, "actions": 45},
            "detect-progress": {"command": "tlc", "distinct": 10, "depth": 7, "seconds": 1, "blocked": "AQ-15"},
        }}))
        result = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "quint"], cwd=ROOT, env=self.env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        summary = (self.dir / "summary.md").read_text()
        self.assertIn("detect-replay: core replay, 2 traces, 45 actions", summary)
        self.assertIn("detect-progress: withheld at AQ-15; no credit", summary)

    def quint_lane(self, run, *argv, evidence=None):
        """Run `rust-lane.sh quint` with `argv` under an environment that names `run`, a host run, a GitHub run or
        none, with a home directory that holds no Quint tools and a `curl` that records its call and fails, so a
        lane that reaches the tool install stops at its first fetch. `evidence` names another `EVIDENCE` than this
        case's own."""
        fixture = load("test_judge_quint", ROOT / "scripts/test-judge-quint.py")
        curl = self.dir / "bin/curl"
        curl.write_text(f'#!/usr/bin/env bash\ntouch "{self.dir / "fetched"}"\nexit 22\n')
        curl.chmod(0o755)
        env = {**{key: value for key, value in self.env.items() if key not in fixture.RUN_VARIABLES}, **run,
               "HOME": str(self.dir / "home")}
        if evidence is not None:
            env["EVIDENCE"] = str(evidence)
        return subprocess.run(["bash", "scripts/rust-lane.sh", "quint", *argv], cwd=ROOT, env=env, capture_output=True,
                              text=True, timeout=900)

    def test_a_quint_shard_under_no_one_run_ends_with_the_judges_line_ahead_of_the_tools(self):
        """A shard's evidence joins under its run's name. A shard started with no run variable set, or with a run of
        each kind, ends with the judge's line before the lane fetches a tool; one started under a host run prints
        the directory its evidence joins as and goes on to the tools."""
        evidence = Path(self.env["EVIDENCE"])
        refused = "::error::python3 scripts/judge-quint.py artifact --shard 0 refused: judge-quint: "
        shard = self.quint_lane({}, "0")
        self.assertEqual(shard.returncode, 1, shard.stdout + shard.stderr)
        self.assertIn(refused + "Quint shards require a GitHub run and attempt in GITHUB_RUN_ID and GITHUB_RUN_ATTEMPT, or a "
                      "host run's name in QUINT_HOST_RUN, which `python3 scripts/judge-quint.py host-run` mints\n", shard.stdout)
        name = "host-20261204T112307Z-9f2c61ab"
        shard = self.quint_lane({"QUINT_HOST_RUN": name, "GITHUB_RUN_ID": "42"}, "0")
        self.assertEqual(shard.returncode, 1, shard.stdout + shard.stderr)
        self.assertIn(refused + "Quint shards name one run: QUINT_HOST_RUN is set beside GITHUB_RUN_ID\n", shard.stdout)
        self.assertFalse((self.dir / "fetched").exists() or (evidence / "fetch.txt").exists())
        shard = self.quint_lane({"QUINT_HOST_RUN": name}, "1")
        self.assertEqual(shard.returncode, 1, shard.stdout + shard.stderr)
        self.assertIn(f"Quint shard 1's evidence joins as shards/quint-shard-1-{name}\n", shard.stdout)
        self.assertNotIn("refused", shard.stdout)
        self.assertTrue((self.dir / "fetched").exists())

    def test_the_quint_join_step_judges_both_shards_of_a_host_run_into_the_lanes_receipt(self):
        """`rust-lane.sh quint join` runs no case and fetches no tool: it judges the two shard directories under
        `EVIDENCE/shards` as the run the environment names and writes the lane's receipt and exit record. A join
        short of a shard is the lane's refusal with the judge's reason, and a directory without `shards/` is no
        join."""
        fixture = load("test_judge_quint", ROOT / "scripts/test-judge-quint.py")
        judge, run = fixture.judge_quint, fixture.HOST_RUN
        evidence = Path(self.env["EVIDENCE"])
        revision = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
        shards = {index: evidence / "shards" / fixture.shard_directory(index, run) for index in judge.SHARDS}
        (evidence / "shards").mkdir(parents=True)
        for index, shard in shards.items():
            fixture.shard_artifact(self.dir / str(index), shard, index, list(judge.shard_cases(fixture.CASES, index)), run, revision)
        join = self.quint_lane(run, "join")
        self.assertEqual(join.returncode, 0, join.stdout + join.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        receipt = json.loads((evidence / "receipt.json").read_text())
        self.assertEqual((receipt["host"], receipt["revision"], set(receipt["ci"].values())), (run, revision, {None}))
        declared = json.loads((ROOT / "verification/quint/expected.json").read_text())
        self.assertEqual(receipt["executed"], sorted(set(declared["tests"]) - set(declared.get("blocked", {}))))
        self.assertEqual(sorted(json.loads((evidence / "quint-shards.json").read_text())), [shard.name for shard in shards.values()])
        self.assertFalse((self.dir / "fetched").exists())
        shutil.rmtree(shards[1])
        join = self.quint_lane(run, "join")
        self.assertEqual(join.returncode, 1, join.stdout + join.stderr)
        self.assertIn("::error::the Quint judgment refused: Quint needs precisely this attempt's shard artifacts: "
                      f"{[shard.name for shard in shards.values()]}\n", join.stdout)
        self.assertEqual((evidence / "exit.txt").read_text(), "3\n")
        self.assertEqual(json.loads((evidence / "receipt.json").read_text())["executions"], 0)
        shutil.rmtree(evidence / "shards")
        (evidence / "exit.txt").unlink()
        join = self.quint_lane(run, "join")
        self.assertEqual(join.returncode, 1, join.stdout + join.stderr)
        self.assertIn(f"::error::the Quint join needs both shards' evidence under {evidence}/shards\n", join.stdout)
        self.assertFalse((evidence / "exit.txt").exists())

    def test_the_quint_join_credits_behind_a_linked_directory_and_refuses_an_evidence_directory_that_is_a_link(self):
        """A join credits where the path of `EVIDENCE` passes through a symbolic link, as a temporary directory's
        can: the lane keeps `EVIDENCE` as it is named, and the judge builds each case's command from the shard's
        records, which hold the producer's physical path. An `EVIDENCE` that is itself a link is another matter:
        the judge's writer refuses it and writes no report, so the lane ends with a line of its own ahead of the
        judge and leaves the directory behind the link without an exit record."""
        fixture = load("test_judge_quint", ROOT / "scripts/test-judge-quint.py")
        judge, run = fixture.judge_quint, fixture.HOST_RUN
        revision = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
        (self.dir / "real").mkdir()
        (self.dir / "link").symlink_to("real")
        evidence, named = self.dir / "real/join", self.dir / "link/join"
        (evidence / "shards").mkdir(parents=True)
        for index in judge.SHARDS:
            fixture.shard_artifact(self.dir / "link" / str(index), named / "shards" / fixture.shard_directory(index, run), index,
                                   list(judge.shard_cases(fixture.CASES, index)), run, revision)
        join = self.quint_lane(run, "join", evidence=named)
        self.assertEqual(join.returncode, 0, join.stdout + join.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        receipt = json.loads((evidence / "receipt.json").read_text())
        self.assertEqual((receipt["host"], receipt["revision"]), (run, revision))
        self.assertIs(json.loads((evidence / "report.json").read_text())["credited"], True)
        behind = self.dir / "real/behind"
        (behind / "shards").mkdir(parents=True)
        link = self.dir / "real/a-link"
        link.symlink_to("behind")
        join = self.quint_lane(run, "join", evidence=link)
        self.assertEqual(join.returncode, 1, join.stdout + join.stderr)
        self.assertEqual((join.stdout, join.stderr),
                         (f"::error::the Quint join reads EVIDENCE as it is named, and {link} is a symbolic link\n", ""))
        self.assertFalse((behind / "exit.txt").exists() or (behind / "report.json").exists())

    def test_the_usage_names_the_quint_shards_and_the_join(self):
        usage = subprocess.run(["bash", "scripts/rust-lane.sh", "no-such-lane"], cwd=ROOT, env=self.env, capture_output=True, text=True)
        self.assertEqual(usage.returncode, 2)
        self.assertIn("|quinttools|quint [0|1|join]|", usage.stderr)

    def test_the_judge_holds_a_host_shards_start_to_the_lanes_runner_deadline(self):
        """The join holds a host shard's start to the minutes the lane gives a shard's runner, which the judge
        states as a constant of its own: the two are one number."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        deadlines = re.findall(r"\n  deadline (\d+)m ", script.split("\nquint() {", 1)[1].split("\n}\n", 1)[0])
        judge = load("judge_quint", ROOT / "scripts/judge-quint.py")
        self.assertEqual(deadlines, [str(judge.SHARD_DEADLINE_MINUTES)])

    def test_tlc_summary_prints_each_unreached_span_or_the_one_empty_line(self):
        """A credited TLC report prints one line per unreached span with its model, section, location and text in a
        code span; three empty lists print the one line with the cases and span lines read; a refusal string prints
        that string and no empty line."""
        evidence = Path(self.env["EVIDENCE"])
        evidence.mkdir()
        empty = {"tla/Recovery.tla": [], "tla/Lifecycle.tla": [], "tla/Identity.tla": []}
        stale = {"section": "CReturnStale", "at": "333:27-333:41", "text": "UNCHANGED board"}
        line = "no listed span is unreached: 24 cases and 12854 span lines read"
        for name, unreached, present, absent in (
            ("one span", {**empty, "tla/Identity.tla": [stale]},
             "- tla/Identity.tla: unreached span of CReturnStale at 333:27-333:41: `UNCHANGED board`", line),
            ("no span", empty, f"- {line}", "unreached span of"),
            ("a refused log", {**empty, "tla/Lifecycle.tla": "put: tlc.log has no complete coverage report"},
             "- tla/Lifecycle.tla: unreached spans unread: put: tlc.log has no complete coverage report", line),
        ):
            with self.subTest(name):
                (evidence / "report.json").write_text(json.dumps({
                    "credited": True, "cases": {"put": {"distinct": 5255, "seconds": 1.0, "liveness": False}},
                    "unreached": unreached, "unreached_read": {"cases": 24, "span_lines": 12854}}))
                (self.dir / "summary.md").unlink(missing_ok=True)
                result = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "tlc", "pr"], cwd=ROOT, env=self.env,
                                        capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                summary = (self.dir / "summary.md").read_text()
                self.assertIn(present, summary)
                self.assertNotIn(absent, summary)

    def test_a_process_that_leaves_between_two_reads_of_it_is_not_listed(self):
        """`tracked` reads three files of a process under /proc, and a process can leave between two of the reads, as
        the `sleep` of a stub command's loop does ten times a second: the read of its `cmdline` then fails. Such a
        process is not live, and the list goes on without it. The process here is a `sleep` that carries the marker
        and is listed once it has started; its `cmdline` then reads as the file of a process that has left."""
        marked = subprocess.Popen(["sleep", str(10 * HANG)], env=self.env)
        self.addCleanup(marked.wait)
        self.addCleanup(marked.kill)
        limit = time.monotonic() + HANG
        while [pid for pid, _ in tracked(self.marker)] != [marked.pid]:
            self.assertLess(time.monotonic(), limit, "the marked process was never listed")
            time.sleep(0.01)
        read = Path.read_bytes

        def left(path):
            if path == Path(f"/proc/{marked.pid}/cmdline"):
                raise FileNotFoundError(str(path))
            return read(path)

        self.addCleanup(setattr, Path, "read_bytes", read)
        Path.read_bytes = left
        self.assertEqual(tracked(self.marker), [])

    def kill_tracked(self):
        for pid, _ in tracked(self.marker):
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGKILL)

    def await_untracked(self, left=0):
        """Poll until `left` live processes or fewer carry this test's marker, or until HANG seconds have passed. On
        a loaded host a process that was sent TERM or KILL can still show in /proc after the shell that sent it has
        exited, for as long as the host takes to run it once, so the caller judges the processes that remain behind
        this wait and not the time one took to leave."""
        limit = time.monotonic() + HANG
        while len(tracked(self.marker)) > left and time.monotonic() < limit:
            time.sleep(0.01)

    def cancel(self, lane, command, cwd=ROOT):
        """Run `lane`'s step as the runner does, send it the runner's SIGINT once its long command has recorded its
        process ID, and return the processes that carry the step's marker behind the step's end. The step ends at
        143, the stop handler's exit, and a process the handler killed has left once the host has run it: the case
        waits for both, and HANG bounds a step that never ends and a process that never leaves. The runner kills the
        step's shell 10 seconds behind its SIGINT, and a handler that had sent the long command no signal by then
        would leave it running, its KILL behind the 30 seconds of grace never sent. Each long command sets its trap
        ahead of the record of its process ID and records the stop signal it handles, and every recorded command has
        recorded one when the step has ended: a command that left by a KILL alone has not."""
        self.stopped.unlink(missing_ok=True)
        script = self.dir / "step.sh"
        script.write_text(command + "\n")
        step = subprocess.Popen(
            ["bash", "--noprofile", "--norc", "-eo", "pipefail", str(script)],
            cwd=cwd, env={**self.env, "MODULE": "credit_model"}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            start_new_session=True, preexec_fn=default_sigint,
        )
        deadline = time.monotonic() + HANG
        while not (self.pids.exists() and self.pids.read_text().strip()):
            if step.poll() is not None:
                self.fail(f"the {lane} step exited {step.returncode} before its long command started")
            if time.monotonic() > deadline:
                step.kill()
                self.fail(f"the {lane} step never started its long command")
            time.sleep(0.05)
        os.kill(step.pid, signal.SIGINT)
        if not wait_exit(step, HANG):
            step.kill()
            step.wait()
            self.fail(f"the {lane} step had not ended {HANG} seconds behind its stop")
        self.assertEqual(step.returncode, 143, f"the {lane} step ended otherwise than at its stop handler's exit")
        signalled = self.stopped.read_text().split() if self.stopped.exists() else []
        self.assertEqual([pid for pid in self.pids.read_text().split() if pid not in signalled], [],
                         f"the {lane} step's stop sent a long command no signal that the command handles")
        self.await_untracked()
        return tracked(self.marker)

    def fis_root(self, tool):
        """A scratch checkout holding the lane script, the files its fis lane reads and `tool` as the launcher."""
        root = Path(tempfile.mkdtemp(dir=self.dir)) / "root"
        (root / "scripts").mkdir(parents=True)
        for script in ("rust-lane.sh", "hardware-profiles.json", "hardware-lane.py", "reproduce-test.py", "select-tests.py"):
            shutil.copy(ROOT / "scripts" / script, root / "scripts" / script)
        (root / "scripts/tool.sh").write_text(tool)
        return root

    def test_every_lane_step_execs_its_deadline(self):
        self.assertEqual(sorted(self.commands), sorted(LANES))
        for lane, command in self.commands.items():
            with self.subTest(lane=lane):
                self.assertRegex(
                    command,
                    rf"^exec timeout --kill-after=\d+s \d+m bash scripts/rust-lane\.sh {lane}\b",
                )

    def test_software_jobs_use_only_dedicated_build_runner_roles(self):
        jobs = workflow_jobs(WORKFLOW.read_text())
        self.assertEqual(set(jobs), {*LANES, *RUNNERS.values(), "comment-policy", "lane-script", "rust-format", "rust-gate",
                                     "fis-controller"} - HARDWARE_JOBS)
        hardware = workflow_jobs(HARDWARE_WORKFLOW.read_text())
        self.assertEqual(set(hardware), HARDWARE_JOBS)
        jobs |= hardware
        for name, body in jobs.items():
            with self.subTest(job=name):
                if name in AARCH64 or name in DEDICATED:
                    self.assertIn(f"    runs-on: {(AARCH64 | DEDICATED)[name]}\n", body)
                    continue
                if name in HOSTED:
                    self.assertIn("    runs-on: ubuntu-24.04\n", body)
                    self.assertNotIn("self-hosted", body)
                    continue
                self.assertRegex(body, r'(?m)^    runs-on: \[self-hosted, linux, x64, (?:kestrike-ci-heavy|"\$\{\{ .+ \}\}")\]$')
        for name in ("comment-policy", "lane-script", "rust-format", "preflight", *CHECKER_LANES):
            self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", jobs[name])
        controller = jobs["fis-controller"]
        self.assertIn("github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch'", controller)
        self.assertIn("needs: workspace", controller)
        cases = "test --locked -p kestrike-tools --test tools -- --ignored fis_controller::"
        toolchains = controller.index("bash scripts/rust-lane.sh toolchains")
        self.assertGreater(controller.index(cases), toolchains, "the toolchains step runs before the cases")
        self.assertNotIn("--ignored fis_controller::", jobs["lane-script"])
        ignored = sum(path.read_text().count('#[ignore = "a process case of the FIS controller')
                      for path in (ROOT / "crates/kestrike-tools/tests/fis_controller").glob("*.rs"))
        self.assertTrue((ROOT / "crates/kestrike-tools/tests/fis_controller/mod.rs").is_file())
        self.assertGreater(ignored, 0, "the job's filter names the ignored process cases")
        step = re.search(r"(?ms)^      - name: FIS controller process cases\n.*?^        run: \|\n(.*?)(?=^      - |\Z)", controller)
        assert step is not None, "the cases step is a literal block"
        script = textwrap.dedent(step.group(1))
        for result, status, code in (("ok. 0 passed; 0 failed", 0, 1), ("ok. 48 passed; 0 failed", 0, 0),
                                     ("ok. 48 passed; 0 failed", 101, 101)):
            with self.subTest(result=result, status=status), tempfile.TemporaryDirectory() as scratch:
                stub = Path(scratch) / "cargo"
                stub.write_text(f"#!/bin/sh\necho 'test result: {result}; 0 ignored;'\nexit {status}\n")
                stub.chmod(0o700)
                ran = subprocess.run(["bash", "-e", "-c", script], cwd=scratch, capture_output=True, text=True,
                                     env={**os.environ, "PATH": f"{scratch}:{os.environ['PATH']}", "STABLE": "0",
                                          "TMPDIR": scratch})
                self.assertEqual(ran.returncode, code, ran.stderr)
                self.assertEqual(sorted(entry.name for entry in Path(scratch).iterdir()), ["cargo"],
                                 "the step removes its log")
        with tempfile.TemporaryDirectory() as scratch:
            stub = Path(scratch) / "cargo"
            stub.write_text("#!/bin/sh\necho 'test result: ok. 48 passed; 0 failed; 0 ignored;'\n")
            stub.chmod(0o700)
            kept = script.replace("trap 'rm -f \"$log\"' EXIT\n", "")
            self.assertNotEqual(kept, script, "the step traps its log's removal")
            subprocess.run(["bash", "-e", "-c", kept], cwd=scratch, capture_output=True, text=True, check=True,
                           env={**os.environ, "PATH": f"{scratch}:{os.environ['PATH']}", "STABLE": "0",
                                "TMPDIR": scratch})
            self.assertEqual(len(list(Path(scratch).iterdir())), 2, "without the trap the log stays")
        for name, body in jobs.items():
            self.assertNotRegex(body, r"needs:.*fis-controller", f"{name} waits on the controller suite")
        self.assertIn("if: always()", jobs["rust-gate"])
        self.assertIn("python3 scripts/verify-receipts.py gate", jobs["rust-gate"])
        self.assertIn('CARGO_BUILD_JOBS: "4"', WORKFLOW.read_text())
        self.assertIn('RUST_TEST_THREADS: "4"', WORKFLOW.read_text())

    def test_the_hardware_workflow_reads_its_pins_from_the_checked_out_revision(self):
        """The workflow runs from the default branch, so it declares no pins; a step reads agent-checks.yml's env
        block from the checkout into the job environment before the toolchains install."""
        text = HARDWARE_WORKFLOW.read_text()
        self.assertNotRegex(text.partition("\njobs:\n")[0], r"(?m)^env:", "no pin lives in two workflows")
        job = workflow_jobs(text)["hardware"]
        steps = re.findall(r"(?m)^      - (?:name|uses): (.+)$", job)
        self.assertEqual(steps[:3], ["actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
                                     "Pins and workflow shape of the checked-out revision", "Pinned toolchains"])
        self.assertIn('open(".github/workflows/agent-checks.yml")', job)
        self.assertIn('os.environ["GITHUB_ENV"]', job)
        # A revision whose agent-checks.yml still carries the hardware job ran the lane there; this workflow skips it.
        self.assertIn('re.search(r"(?m)^  hardware:$", text) is None', job)
        self.assertEqual(job.count("if: steps.revision.outputs.split == 'true'"), 2, "toolchains and the lane wait on the split")
        self.assertIn("if: always() && steps.revision.outputs.split == 'true'", job)
        # Each machine the manifest's platform rows name has a leg on native hosts of that architecture, and the
        # arm64 leg builds against the host's native SPDK install, the rule docs/agents/ci.md states for AArch64 hosts.
        legs = dict(re.findall(r"(?m)^          - arch: (\w+)\n            spdk: (.*)$", job))
        self.assertEqual(legs, {"x64": '""', "arm64": "/usr/local/lib/pkgconfig"})
        rows = json.loads((ROOT / "scripts/hardware-profiles.json").read_text())["platforms"].values()
        self.assertEqual({{"x86_64": "x64", "aarch64": "arm64"}[row["machine"]] for row in rows}, set(legs))
        self.assertIn("          NATIVE_SPDK: ${{ matrix.spdk }}\n", job)
        override = "print(f\"SPDK_PKG_CONFIG_PATH={os.environ['NATIVE_SPDK']}\", file=environment)"
        self.assertIn('              if os.environ["NATIVE_SPDK"]:\n                  ' + override, job,
                      "only a leg naming a native install replaces the pinned SPDK_PKG_CONFIG_PATH")
        self.assertLess(job.index('print(f"{name}={value}", file=environment)'), job.index(override),
                        "the native SPDK install replaces the pinned SPDK_PKG_CONFIG_PATH")
        self.assertIn("    strategy:\n      fail-fast: false\n", job, "one leg's failure leaves the other leg's cases running")
        self.assertIn("evidence-hardware-${{ matrix.arch }}-${{ github.run_id", job)
        guide = (ROOT / "docs/agents/ci.md").read_text()
        self.assertIn("`[self-hosted, linux, arm64, kestrike-hardware]`", guide)
        self.assertIn("native install under `/usr/local`", guide)

    def test_every_rust_job_installs_toolchains_before_its_lane(self):
        jobs = rust_jobs(WORKFLOW.read_text()) | rust_jobs(HARDWARE_WORKFLOW.read_text())
        self.assertEqual(sorted(jobs), sorted(RUST_LANES))
        for lane, body in jobs.items():
            with self.subTest(lane=lane):
                calls = re.findall(r"scripts/rust-lane\.sh ([\w-]+)", body)
                self.assertEqual(calls[:2], ["toolchains", lane])
                self.assertNotIn("needs.preflight.outputs.target-dir", body)

    def test_the_quint_join_judges_the_evidence_of_every_shard_that_ran(self):
        """A shard that fails a case or passes its deadline still uploads its raw evidence, so the join runs after
        every shard result but a skip, and its judgment of that evidence is the lane's receipt; skipped shards ran
        nothing and leave the lane without one. The join's own artifact holds reports alone, so a refused judgment
        uploads the raw shards it read for the 90 days a failed lane keeps its evidence."""
        jobs = workflow_jobs(WORKFLOW.read_text())
        shard, join = jobs[RUNNERS["quint"]], jobs["quint"]
        self.assertIn("    strategy:\n      fail-fast: false\n", shard, "one shard's failure leaves the other's cases running")
        self.assertIn("      - name: Raw shard evidence\n        if: always() && steps.prepare.outputs.path != ''\n", shard)
        self.assertIn("    if: >-\n      always() && needs.quint-shard.result != 'skipped' &&\n"
                      "      (github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch')\n"
                      "    needs: quint-shard\n", join)
        self.assertEqual(re.findall(r"scripts/rust-lane\.sh ([\w-]+)", join), ["summary"], "the join runs no case")
        self.assertEqual(len(re.findall(r"timeout-minutes: (\d+)", join)), 1, join)
        refused = "      - name: Raw shards of a refused judgment\n        if: failure() && steps.prepare.outputs.path != ''\n"
        self.assertIn(refused, join)
        step = join.split(refused, 1)[1].split("\n      - ", 1)[0]
        # The gate downloads every `evidence-*` artifact as a lane and the join every `quint-shard-*` one as a shard.
        self.assertRegex(step, r"name: >-\n\s+quint-refused-\$\{\{ github\.run_id\s+\}\}-\$\{\{ github\.run_attempt \}\}\n")
        self.assertIn("path: ${{ steps.prepare.outputs.path }}/shards\n", step)
        self.assertIn("retention-days: 90\n", step)

    def test_each_qualified_job_spells_its_own_lane_in_every_step(self):
        """The workflow parsers read jobs line by line, so every job spells its steps without YAML anchors or aliases."""
        text = WORKFLOW.read_text()
        self.assertNotRegex(text, r"(?m)^\s*(?:- )?(?:[\w-]+: )?[*&][\w-]+$")
        self.assertNotIn("github.job", text)
        jobs = workflow_jobs(text)
        for job in ("campaigns", "search", "fuzz-smoke", "search-nightly"):
            with self.subTest(job=job):
                body = jobs[job]
                self.assertEqual(re.findall(r"scripts/rust-lane\.sh ([\w-]+)", body), ["toolchains", job, "summary"])
                self.assertIn(f"run: bash scripts/rust-lane.sh summary {job}\n", body)
                self.assertIn(f"verify-receipts.py credit --job {job} --evidence evidence", body)
                self.assertIn(f"evidence-{job}-${{{{ github.run_id", body)

    def test_only_the_tlc_run_step_receives_the_repository_token(self):
        workflow = WORKFLOW.read_text()
        self.assertEqual(workflow.count("github.token"), 1)
        self.assertNotIn("secrets.", workflow)
        self.assertIn(
            "      - name: TLC profile under the pinned JDK and TLA+ tools\n        env:\n"
            "          GH_TOKEN: ${{ github.token }}\n        run: >-\n", workflow_jobs(workflow)["tlc"],
        )

    def test_the_tlc_run_deadline_ends_five_minutes_before_its_workflow_step(self):
        """The run's limit counts from the lane's start, so the tool check, the identity and the run together end
        five minutes before the workflow step's `timeout`, which leaves that time to the stop and the judgment. The
        step holds the allowance and those five minutes and no more, so a measure, a factor or a step edited alone,
        up or down, fails here."""
        step = int(matched(r"--kill-after=\d+s (\d+)m\s+bash scripts/rust-lane\.sh tlc ",
                           workflow_jobs(WORKFLOW.read_text())["tlc"])[1])
        self.assertEqual(self.tlc_allowance() + 5 * 60, step * 60)

    @staticmethod
    def tlc_allowance():
        """The seconds of the TLC lane's allowance, which the lane counts from its own start: the multiple of the
        lane's declared measure that the lane names once, for the line that sets the run's limit and gives it to
        `deadline`."""
        factor = int(matched(r'\n  allowance=\$\(\((\d+) \* TLC_MEASURED_SECONDS\)\)\n'
                             r'  limit=\$\(\(allowance - began\)\)s\n'
                             r'  deadline "\$limit" "\$\{argv\[@\]\}" > "\$EVIDENCE/tlc\.txt"',
                             (ROOT / "scripts/rust-lane.sh").read_text())[1])
        return factor * measured_run("TLC")[0]

    def assert_names_the_class_of(self, job, said):
        """The comment above a lane's measure names, in a code span, the one runner class the workflow's job of
        that lane runs on."""
        labels = matched(r"(?m)^    runs-on: \[(.*)\]$", workflow_jobs(WORKFLOW.read_text())[job])[1].split(", ")
        classes = [label for label in labels if label.startswith("kestrike-")]
        self.assertEqual(len(classes), 1, labels)
        self.assertIn(f"`{classes[0]}`", said)

    def tlc_lane(self, identity, run, judgment=0):
        """Run the TLC lane's `pr` profile over a cached tool install, with an identity that takes `identity`
        seconds, the shell text `run` in place of the model check and a judgment that takes `judgment` seconds;
        returns the step and the limits the lane gave its timers, in order. The timer stub records a limit as it
        starts, and the lane stops the timer as soon as the run exits, so `run` lasts until the record holds a
        limit. Ahead of the limit the stub records the second its clock reads, in a file whose time when the case
        made it is the case's reading ahead of the lane's start, `tlc_began`."""
        declared = json.loads((ROOT / "verification/tlc/expected.json").read_text())
        entry = self.dir / "home/.cache/kestrike-tlc" / f"{declared['java']['sha256'][:16]}-{declared['jar']['sha256'][:16]}"
        entry.mkdir(parents=True)
        (entry / "tla2tools.jar").write_text("")
        sleep = shutil.which("sleep")
        stubs = {
            "python3": '#!/usr/bin/env bash\ncase "${1:-} ${2:-}" in\n'
                       f'  "scripts/judge-tlc.py identity") exec {sleep} {identity} ;;\n'
                       f'  "scripts/judge-tlc.py judge") exec {sleep} {judgment} ;;\n'
                       f'  tla/check.py\\ *) {run} ;;\n'
                       f'esac\nexec {shutil.which("python3")} "$@"\n',
            "sleep": f'#!/usr/bin/env bash\n{shutil.which("date")} +%s >> "$STUB_TIMER"\n'
                     f'printf "%s\\n" "$1" >> "$STUB_LIMITS"\nexec {sleep} "$@"\n',
        }
        for name, text in stubs.items():
            (self.dir / "bin" / name).write_text(text)
            (self.dir / "bin" / name).chmod(0o755)
        env = dict(self.env, HOME=str(self.dir / "home"), STUB_LIMITS=str(self.dir / "limits"),
                   STUB_TIMER=str(self.dir / "timer"))
        # A file's time is the kernel's reading of the clock at the write, and no reading of the clock behind the
        # write is earlier, the first one of the lane's shell among them.
        (self.dir / "timer").write_text("")
        self.tlc_began = (self.dir / "timer").stat().st_mtime_ns // 10**9
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "tlc", "pr"], cwd=ROOT, env=env, capture_output=True,
                              text=True, timeout=60, check=False)
        self.assertEqual(step.returncode, 0, step.stderr)
        return step, (self.dir / "limits").read_text().split()

    def tlc_seconds(self, step):
        """The whole seconds the TLC lane's four lines state, in the lane's order: the tool check's, the identity's,
        the run's and the lane's since its start. Each is a difference of the shell's `SECONDS`, so on a host of any
        speed the seconds the lane had spent when it set the run's limit are at least the first two together and at
        most the last less the run's."""
        lines = [line for line in step.stdout.splitlines() if " took " in line]
        self.assertEqual([line.split(" ", 1)[0] for line in lines], ["tlctools", "identity", "tlc", "tlc-lane"],
                         step.stdout)
        return [int(matched(r"\A\S+ took (\d+) s(?: |\Z)", line, message=step.stdout).group(1)) for line in lines]

    def tlc_spent(self, step):
        """The most whole seconds the TLC lane of `tlc_lane` can have spent when it set its run's limit, the less of
        two bounds that each hold on a host of any speed. The lane's lines give one: its seconds since its start
        less the run's, which hold what the host took behind the run, the judgment among it. The run's boundary
        gives the other: the seconds from the case's reading ahead of the lane's start to the reading the timer
        stub takes as it starts, which hold the start of the lane's shell and of the timer and nothing behind the
        run. A limit that lacks more than the lane had spent passes only where the host took that much in both
        places."""
        _, _, run, lane = self.tlc_seconds(step)
        return min(lane - run, int((self.dir / "timer").read_text().split()[0]) - self.tlc_began)

    def test_the_tlc_run_deadline_is_what_the_tool_check_and_identity_left(self):
        """The tool check and the identity spend the lane's time before the run, so the run's limit is the lane's
        allowance less that time: an identity that takes two seconds leaves the run at least two seconds less,
        and a slow tool install shortens the run instead of taking the time the stop and the judgment need. The
        limit lacks no more than the lane had spent when it set it, and `tlc_spent` bounds those seconds twice: by
        the lane's own lines, at most its seconds since its start less the run's, and at the run's boundary, at
        most the seconds from the lane's start to the timer's. Neither bound is a count of seconds the host is
        given, so a host that is slow over the lane's work ahead of the run fails no sound lane."""
        sleep = shutil.which("sleep")
        # The run waits until the timer stub has recorded its limit, for up to 500 tries of ten milliseconds.
        step, limits = self.tlc_lane(2, f'for _ in {{1..500}}; do [ ! -s "$STUB_LIMITS" ] || break; {sleep} 0.01; done; exit 0')
        self.assertEqual(len(limits), 1, limits)
        amount, unit = matched(r"^(\d+)([sm])$", limits[0]).groups()
        seconds = int(amount) * {"s": 1, "m": 60}[unit]
        allowance = self.tlc_allowance()
        self.assertLessEqual(seconds, allowance - 2, "the identity's two seconds left the run's limit")
        self.assertGreaterEqual(seconds, allowance - self.tlc_spent(step), (limits, step.stdout))

    def test_the_tlc_run_states_the_seconds_it_took_beside_the_limit_it_ran_under(self):
        """The TLC run is no `step`: its exit status is the judge's to read and its output stays in tlc.txt, so
        nothing of it reached the lane's output, and a job's log held no seconds to judge the run's limit by. Behind
        the run the lane writes the line a step writes, under the name `tlc`. Its seconds are the run's own: a run
        of three seconds behind an identity of four states three or more, and its figure and the identity's
        together are no more than the lane's seconds since its start, the figure of the line `tlc-lane`. Seconds
        counted from the lane's start in the run's place hold the identity's four as well, and with the identity's
        figure they pass the lane's unless the lines behind the run took those four seconds. So the figure is also
        read at the run's boundary, between two records of the lane: it writes `tlc.argv` ahead of its reading for
        the run's start and `tlc.exit` behind the run's line, and its shell starts no process between a record and
        the reading beside it. The figure is no more than the whole seconds between the two files' times and the
        one second that a file's time and a whole figure round by, and seconds counted from the lane's start are
        the identity's four more, whatever the host took behind the run. Neither comparison gives the host a count
        of seconds, so a host that is slow over the run's start and end fails no sound lane.
        Its limit is the one the lane gave the run's timer, what the identity left of the lane's minutes, and the
        line stands behind the identity's."""
        step, limits = self.tlc_lane(4, f"exec {shutil.which('sleep')} 3")
        self.assertEqual(len(limits), 1, limits)
        lines = [line for line in step.stdout.splitlines() if " took " in line]
        _, identity, _, lane = self.tlc_seconds(step)
        seconds, limit = matched(r"\Atlc took (\d+) s of its (\S+) deadline\Z", lines[2], message=step.stdout).groups()
        self.assertEqual(limit, limits[0], "the line names the limit the run's timer was given")
        self.assertGreaterEqual(int(seconds), 3, "the figure holds the run's three seconds")
        self.assertGreaterEqual(identity, 4, "the identity's figure holds its four seconds")
        self.assertLessEqual(int(seconds) + identity, lane, "the figure leaves out the identity's four seconds ahead of the run")
        ahead, behind = ((self.dir / "evidence" / name).stat().st_mtime_ns // 10**9 for name in ("tlc.argv", "tlc.exit"))
        self.assertLessEqual(int(seconds), behind - ahead + 1, "the figure holds the seconds between the lane's two records")

    def test_the_tlc_lane_states_its_seconds_from_its_start_to_the_end_of_its_judgment_beside_its_allowance(self):
        """The lane's declared measure is of the lane's seconds from its start to the end of its judgment, which the
        run's own line leaves the tool check, the identity and the judgment out of: a job's log held no figure to
        compare the measure with. Behind the judgment the lane writes the line `tlc-lane`, its seconds since its
        start beside its allowance. An identity of two seconds, a run of one and a judgment of three state six or
        more, which a line written ahead of the judgment does not, and the allowance is twice the measure whole,
        with nothing taken off for the identity."""
        step, _ = self.tlc_lane(2, f"exec {shutil.which('sleep')} 1", judgment=3)
        lines = [line for line in step.stdout.splitlines() if " took " in line]
        self.assertEqual([line.split(" ", 1)[0] for line in lines], ["tlctools", "identity", "tlc", "tlc-lane"],
                         step.stdout)
        seconds, allowance = matched(r"\Atlc-lane took (\d+) s of its (\d+)s allowance\Z", lines[3],
                                     message=step.stdout).groups()
        self.assertGreaterEqual(int(seconds), 6, "the figure holds the identity, the run and the judgment")
        self.assertEqual(int(allowance), 2 * measured_run("TLC")[0])
        self.assertEqual(int(allowance), self.tlc_allowance())

    def test_the_tlc_allowance_holds_twice_the_longest_scheduled_run_of_the_class_its_job_runs_on(self):
        """The lane script declares the measure the TLC lane's allowance rests on, the seconds of the scheduled
        profile's longest run on the runner class the schedule uses. An allowance at its measure stops the run of an
        ordinary night, and one a tenth above it stops the next night that is a tenth slower, so the allowance holds
        twice the measure, the factor a build step's deadline holds of its build. The allowance is read where it
        acts: behind an identity of two seconds the run's timer is given twice the measure less those seconds and
        what the lane's other work ahead of the run took, no more than `tlc_spent` bounds it by: the lane's seconds
        since its start less the run's, and the seconds from the lane's start to the timer's. The comment above
        the measure names the class the measure is of, and that class is the one the workflow's job runs on, so a
        job moved to another class leaves a comment that names the wrong one."""
        measure, said = measured_run("TLC")
        sleep = shutil.which("sleep")
        step, limits = self.tlc_lane(2, f'for _ in {{1..500}}; do [ ! -s "$STUB_LIMITS" ] || break; {sleep} 0.01; done; exit 0')
        self.assertEqual(len(limits), 1, limits)
        given = int(matched(r"\A(\d+)s\Z", limits[0])[1])
        self.assertLessEqual(given, 2 * measure - 2, "the allowance holds no more than twice the measure")
        self.assertGreaterEqual(given, 2 * measure - self.tlc_spent(step), "the allowance holds twice the measure")
        self.assert_names_the_class_of("tlc", said)

    def test_every_lane_keeps_its_prerequisite_and_run_deadlines(self):
        jobs = workflow_jobs(WORKFLOW.read_text()) | workflow_jobs(HARDWARE_WORKFLOW.read_text())
        for lane in LANES:
            body = jobs[RUNNERS.get(lane, lane)]
            with self.subTest(lane=lane):
                budgets = [int(m) for m in re.findall(r"--kill-after=\d+s (\d+)m", body)]
                # A job's steps beside its lane, each with its own budget, add to the toolchain and lane steps.
                added = sum(body.count(f"scripts/rust-lane.sh {step}\n") for step in ADDED_STEPS.get(lane, ()))
                self.assertEqual(len(budgets), 2 + added, body)
                timeouts = re.findall(r"timeout-minutes: (\d+)", body)
                self.assertEqual(len(timeouts), 1, body)
                self.assertGreaterEqual(int(timeouts[0]) - sum(budgets), MARGIN_MINUTES)

    def test_each_added_step_keeps_its_own_evidence_and_budget(self):
        """A step beside a job's lane writes a strict subdirectory of the job's evidence, so its red `failure.txt`
        and its controls stay out of the lane's receipt inputs; it runs unless the job was cancelled, and its budget
        covers the deadlines its lane function sets."""
        jobs = workflow_jobs(WORKFLOW.read_text())
        lane_script = (ROOT / "scripts/rust-lane.sh").read_text()
        for job, added in ADDED_STEPS.items():
            body = jobs[job]
            self.assertIn("    env:\n      EVIDENCE: ${{ github.workspace }}/evidence\n", body)
            # A comment line ahead of a step ends the previous step's text.
            steps = [re.sub(r"(\n\s*#.*)+$", "", text) for text in body.split("\n      - ")[1:]]
            directories = {}
            for step, constants in added.items():
                with self.subTest(job=job, step=step):
                    found = [text for text in steps if text.endswith(f"bash scripts/rust-lane.sh {step}")]
                    self.assertEqual(len(found), 1, steps)
                    lane = [index for index, text in enumerate(steps) if text.endswith(f"bash scripts/rust-lane.sh {job}")]
                    self.assertEqual(len(lane), 1, steps)
                    self.assertGreater(steps.index(found[0]), lane[0], "the added step runs after the job's lane")
                    upload = [index for index, text in enumerate(steps) if text.startswith("name: Evidence\n")]
                    self.assertEqual(len(upload), 1, steps)
                    self.assertIn("\n          path: evidence\n", steps[upload[0]])
                    self.assertLess(steps.index(found[0]), upload[0], "the job's evidence upload holds the added step's evidence")
                    self.assertIn("\n        if: ${{ !cancelled() }}\n", found[0])
                    self.assertNotIn("continue-on-error", found[0])
                    self.assertRegex(found[0], rf"\n        run: >-\n          exec timeout --kill-after=60s \d+m\n          bash scripts/rust-lane\.sh {step}$")
                    body_of = re.search(rf"\n{step}\(\) {{\n(.*?)\n}}\n", lane_script, re.DOTALL)
                    self.assertIsNotNone(body_of)
                    # The budget check counts `deadline` commands at the start of a line, directly or through `step NAME`.
                    calls = re.findall(r"^\s*(?:step \w+ )?deadline\s+(\S+)", body_of.group(1), re.MULTILINE)
                    used = [re.fullmatch(r'"\$\{(\w+)\}m"', call) for call in calls]
                    self.assertNotIn(None, used, f"each deadline in the step's function names a minute constant: {calls}")
                    used = [match.group(1) for match in used]
                    self.assertEqual(sorted(set(used)), sorted(constants), "the budget covers every deadline the step's function sets")
                    evidence = re.findall(r"\n          EVIDENCE: \$\{\{ github\.workspace \}\}/evidence/([\w-]+)\n", found[0])
                    self.assertEqual(len(evidence), 1, found[0])
                    self.assertNotIn(evidence[0], directories, "each added step writes its own evidence subdirectory")
                    directories[evidence[0]] = step
                    budget = int(re.search(r"--kill-after=\d+s (\d+)m", found[0]).group(1))
                    minutes = {name: int(re.search(rf"^{name}=(\d+)$", lane_script, re.MULTILINE).group(1)) for name in constants}
                    # The step budget reserves at least five minutes beyond the combined deadlines, counting repeated
                    # calls separately.
                    self.assertGreaterEqual(budget - sum(minutes[name] for name in used), 5, (budget, used))

    def test_the_barrier_scan_runs_on_every_event_with_its_evidence(self):
        body = workflow_jobs(WORKFLOW.read_text())["barriers"]
        self.assertEqual(re.findall(r"scripts/rust-lane\.sh ([\w-]+)", body), ["toolchains", "barriers"])
        self.assertIn("needs: [comment-policy, lane-script, rust-format]", body)
        self.assertNotIn("github.event_name == 'schedule'", body)
        self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", body)
        self.assertIn("- name: Evidence\n        if: always()", body)
        self.assertIn("retention-days: ${{ job.status == 'success' && 14 || 90 }}", body)
        self.assertIn("if-no-files-found: error", body)
        self.assertIn("python3 scripts/test-scan-barriers.py", WORKFLOW.read_text())

    AARCH64_CPUINFO = ("processor\t: 0\nBogoMIPS\t: 2100.00\nCPU implementer\t: 0x41\nCPU architecture: 8\n"
                       "CPU variant\t: 0x1\nCPU part\t: 0xd40\nCPU revision\t: 1\n\n"
                       "processor\t: 1\nCPU implementer\t: 0x41\nCPU part\t: 0xd40\n")
    X86_CPUINFO = "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel(R) Xeon(R) Platinum 8375C CPU @ 2.90GHz\n"
    ARTIFACT_PROFILE = {"opt_level": "1", "debuginfo": "line-tables-only", "debug_assertions": True,
                        "overflow_checks": True, "test": True}

    def barriers_lane(self, cpuinfo, demangler="LLVM (http://llvm.org/):\n  LLVM version 22.1.8\n", llvm="22.1.8",
                      named=None, linked=False, aliased=False):
        """Run `rust-lane.sh barriers` from a copy of the lane that reads `cpuinfo` and a pinned SPDK header, under
        stub native pins, an AArch64 `uname -m`, a stub `llvm-cxxfilt-22` reporting `demangler`, the `LLVM` pin
        `llvm`, a build naming one stub test executable whose declared callers pass, and return the step and its
        evidence directory. The stub executable is no ELF file, so the scan refuses it after the lane has written
        its pins and identity. The lane starts in `root`, beside the evidence directory, with `EVIDENCE` set to
        `named`, in which `{run}` stands for the name of the directory that holds both, or else to the evidence
        directory's absolute path; with `linked` the directory is a link to another. With `aliased` both lie one
        level down, in `actual`, and the lane starts in `alias`, a link to `root` beside `actual`, with `PWD`
        naming the link, so the name the shell keeps for its directory and the directory's physical path have
        different parents."""
        run = Path(tempfile.mkdtemp(dir=self.dir))
        home = run / "actual" if aliased else run
        root, evidence = home / "root", home / "evidence"
        (root / "scripts").mkdir(parents=True)
        start = run / "alias" if aliased else root
        if aliased:
            start.symlink_to(root)
        if linked:
            (run / "linked").mkdir()
            evidence.symlink_to(run / "linked")
        (run / "cpuinfo").write_text(cpuinfo)
        (run / "include" / "spdk").mkdir(parents=True)
        (run / "include" / "spdk" / "version.h").write_text("#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n"
                                                         "#define SPDK_VERSION_PATCH 1\n")
        lane = (ROOT / "scripts/rust-lane.sh").read_text()
        self.assertIn("/proc/cpuinfo", lane)
        lane = lane.replace("/proc/cpuinfo", str(run / "cpuinfo"))
        (root / "scripts/rust-lane.sh").write_text(lane)
        (root / "scripts/scan-barriers.py").symlink_to(ROOT / "scripts/scan-barriers.py")
        (root / "verification").symlink_to(ROOT / "verification")
        exe = run / "kestrike-0000000000000001"
        callers = len(json.loads((ROOT / "verification/barriers/expected.json").read_text())["callers"])
        exe.write_text(f"#!/usr/bin/env bash\necho 'test result: ok. {callers} passed; 0 failed; 0 ignored; 0 measured; "
                       "900 filtered out; finished in 0.01s'\n")
        exe.chmod(0o755)
        messages = [
            {"reason": "compiler-artifact", "executable": None, "profile": dict(self.ARTIFACT_PROFILE, test=False),
             "target": {"name": "kestrike", "kind": ["lib"]}},
            {"reason": "compiler-artifact", "executable": str(exe), "profile": self.ARTIFACT_PROFILE,
             "target": {"name": "kestrike", "kind": ["lib"]}},
            {"reason": "build-finished", "success": True},
        ]
        (run / "build.json").write_text("".join(f"{json.dumps(message)}\n" for message in messages))
        stubs = {
            "uname": f'#!/usr/bin/env bash\n[ "$*" != -m ] || {{ echo aarch64; exit 0; }}\nexec {shutil.which("uname")} "$@"\n',
            "pkg-config": f"#!/usr/bin/env bash\ncase \" $* \" in\n  *' --variable=includedir libdpdk '*) echo {shlex.quote(str(run / 'include'))} ;;\n"
                          "  *) echo 25.03.0 ;;\nesac\n",
            "rustc": "#!/usr/bin/env bash\ncase \" $* \" in\n"
                     "  *' --print cfg '*) printf '%s\\n' 'target_arch=\"aarch64\"' 'target_feature=\"neon\"'\n"
                     f"    {STUB_LSE} ;;\n"
                     '  *) echo "rustc ${1#+} (stub)" ;;\nesac\n',
        }
        stubs["llvm-cxxfilt-22"] = f"#!/usr/bin/env bash\n[ \"$*\" != --version ] || {{ printf '%s' {shlex.quote(demangler)}; exit 0; }}\nexec cat\n"
        for name, text in stubs.items():
            (self.dir / "bin" / name).write_text(text)
            (self.dir / "bin" / name).chmod(0o755)
        env = dict(self.env, HOME=str(run / "home"), EVIDENCE=named.format(run=home.name) if named else str(evidence),
                   GITHUB_STEP_SUMMARY=str(run / "summary.md"),
                   STUB_RUN=str(run / "build.json"), GITHUB_RUN_ID="4242", GITHUB_RUN_ATTEMPT="2", GITHUB_JOB="barriers",
                   LLVM=llvm, STUB_ENV_DUMP=str(run / "cargo-env.txt"), CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=-lse",
                   **({"PWD": str(start)} if aliased else {}))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "barriers"], cwd=start, env=env,
                              capture_output=True, text=True, timeout=120, check=False)
        return step, evidence

    def test_the_hardware_step_writes_only_under_the_artifacts_directory_the_roles_accept(self):
        """A role refuses a checkout holding an untracked file outside `--artifacts`; the step's own log and the
        `toolchains.txt` the job's earlier step left are such files, so the job's evidence tree is the artifacts.
        The stand-in role reads the directory by its physical path, as the role does, so a checkout named through
        a link, and `EVIDENCE` with it, leaves no file stray."""
        for start in ("the checkout", "a link to the checkout"):
            with self.subTest(start=start):
                run = Path(tempfile.mkdtemp(dir=self.dir))
                root = run / "root"
                (root / "scripts").mkdir(parents=True)
                shutil.copy(ROOT / "scripts/rust-lane.sh", root / "scripts/rust-lane.sh")
                (root / "scripts/hardware-lane.py").write_text(textwrap.dedent("""\
                    import os, subprocess, sys
                    status = subprocess.run(["git", "status", "--porcelain", "--untracked-files=all"], capture_output=True, text=True)
                    untracked = [line[3:] for line in status.stdout.splitlines() if line.startswith("??")]
                    artifacts = os.path.relpath(os.path.realpath(sys.argv[sys.argv.index("--artifacts") + 1]))
                    stray = [path for path in untracked if not path.startswith(artifacts + "/")]
                    print("stray", stray)
                    sys.exit(1 if stray else 0)
                    """))
                git = ["git", "-c", "user.name=lane", "-c", "user.email=lane@example", "-c", "commit.gpgsign=false"]
                for command in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "lane"]):
                    subprocess.run([*git, *command], cwd=root, check=True, capture_output=True)
                named = root if start == "the checkout" else run / "alias"
                if named != root:
                    named.symlink_to(root)
                evidence = named / "evidence"
                evidence.mkdir()
                (evidence / "toolchains.txt").write_text("installed\n")
                env = dict(self.env, EVIDENCE=str(evidence), GITHUB_STEP_SUMMARY=str(run / "summary.md"))
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "hardware"], cwd=named, env=env,
                                      capture_output=True, text=True, timeout=120, check=False)
                log = evidence / "hardware.txt"
                self.assertEqual(step.returncode, 0,
                                 f"{step.stderr}\n{log}: {log.read_text() if log.exists() else sorted(evidence.rglob('*'))}")
                self.assertIn("stray []", log.read_text(), "every untracked file the job wrote lies under the artifacts")

    def test_the_fis_step_writes_only_under_the_artifacts_directory_the_cases_accept(self):
        """The controller hands its `--artifacts` to every case, which refuses a checkout holding an untracked file
        outside it; the step's own log, `fis-build.txt` and the `toolchains.txt` the job's earlier step left are such
        files, so the job's evidence tree is the artifacts. The stand-in launcher reads the directory by its
        physical path, as a role does, so a checkout named through a link, and `EVIDENCE` with it, leaves no file
        stray."""
        for start in ("the checkout", "a link to the checkout"):
            with self.subTest(start=start):
                root = self.fis_root(textwrap.dedent("""\
                    [ "$1 $2" != "fis-controller --help" ] || exit 0
                    artifacts= previous=
                    for argument; do
                      if [ "$previous" = --artifacts ]; then artifacts=$argument; fi
                      previous=$argument
                    done
                    artifacts=$(realpath --relative-to=. "$artifacts")
                    stray=$(git status --porcelain --untracked-files=all | sed -n 's/^?? //p' | grep -v "^$artifacts/" || true)
                    echo "stray [$stray]"
                    [ -z "$stray" ]
                    """))
                run = root.parent
                git = ["git", "-c", "user.name=lane", "-c", "user.email=lane@example", "-c", "commit.gpgsign=false"]
                for command in (["init", "-q"], ["add", "."], ["commit", "-q", "-m", "lane"]):
                    subprocess.run([*git, *command], cwd=root, check=True, capture_output=True)
                named = root if start == "the checkout" else run / "alias"
                if named != root:
                    named.symlink_to(root)
                evidence = named / "evidence"
                evidence.mkdir()
                (evidence / "toolchains.txt").write_text("installed\n")
                build = self.dir / "run"
                build.write_text("    Finished `test` profile\n")
                env = dict(self.env, EVIDENCE=str(evidence), GITHUB_STEP_SUMMARY=str(run / "summary.md"),
                           HOME=str(self.dir / "home"), KESTRIKE_FIS_OPERATOR=str(self.dir / "operator.json"),
                           STUB_RUN=str(build))
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "fis"], cwd=named, env=env,
                                      capture_output=True, text=True, timeout=120, check=False)
                log = evidence / "fis.txt"
                self.assertEqual(step.returncode, 0,
                                 f"{step.stderr}\n{log}: {log.read_text() if log.exists() else sorted(evidence.rglob('*'))}")
                self.assertIn("stray []", log.read_text(), "every untracked file the job wrote lies under the artifacts")

    def test_the_barrier_identity_names_the_scanned_build_and_binds_its_revision(self):
        step, evidence = self.barriers_lane(self.AARCH64_CPUINFO)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the barrier scan exited 2", (evidence / "failure.txt").read_text(), step.stderr)
        identity = json.loads((evidence / "identity.json").read_text())
        revision = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
        self.assertEqual(identity["profile"], "test")
        self.assertEqual(identity["cargo_profile"], self.ARTIFACT_PROFILE)
        self.assertEqual(identity["lto"], "false")
        self.assertEqual(identity["revision"], revision)
        self.assertEqual(identity["ci"], {"GITHUB_RUN_ID": "4242", "GITHUB_RUN_ATTEMPT": "2", "GITHUB_JOB": "barriers"})
        self.assertEqual(identity["rustflags"], "-C symbol-mangling-version=v0 -C target-feature=+lse")
        # The library-test build, the stub cargo's last call, ran under the flags the identity records, and the
        # encoded variable the caller set, which would replace them, was cleared.
        build_env = env_dump(evidence.parent / "cargo-env.txt")
        self.assertEqual(build_env["RUSTFLAGS"], identity["rustflags"])
        self.assertNotIn("CARGO_ENCODED_RUSTFLAGS", build_env)
        self.assertEqual(identity["target_features"], ["neon", "lse"])
        self.assertEqual(json.loads((evidence / "report.json").read_text())["identity"], identity)
        summary = (evidence.parent / "summary.md").read_text()
        self.assertIn(f"- revision {revision}, run 4242 attempt 2; the scan gates rust-gate and credits no "
                      "obligation record\n", summary)

    def test_a_relative_evidence_with_a_parent_step_reaches_the_judges_writer_folded_and_a_link_stays_refused(self):
        """The writer of `identity.json` and `report.json` refuses a path that holds a `..` step. The lane folds
        the leading step of `../evidence` against its starting directory, so both files are written beside `root`,
        and it folds each of two leading steps that a doubled slash parts, which names the same directory by way
        of the one above; the fold leaves a link at the directory's own name in place, and the writer refuses it.
        The step is folded where the kernel takes it, from the starting directory's physical path: a lane started
        in a link to the checkout, which its shell keeps as the directory's name, writes beside the checkout and
        makes no directory beside the link."""
        for named in ("../evidence", "..//../{run}/evidence"):
            with self.subTest(named=named):
                step, evidence = self.barriers_lane(self.AARCH64_CPUINFO, named=named)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn("the barrier scan exited 2", (evidence / "failure.txt").read_text(), step.stderr)
                self.assertEqual(json.loads((evidence / "report.json").read_text())["identity"],
                                 json.loads((evidence / "identity.json").read_text()))
        with self.subTest(start="a link to the checkout"):
            step, evidence = self.barriers_lane(self.AARCH64_CPUINFO, named="../evidence", aliased=True)
            beside_link = evidence.parent.parent
            self.assertEqual(step.returncode, 1, step.stderr)
            self.assertEqual(env_dump(beside_link / "cargo-env.txt")["PWD"], str(beside_link / "alias"),
                             "the lane's shell names its starting directory by the link")
            self.assertFalse((beside_link / "evidence").exists(),
                             "the lane took the parent of the link's name for the parent of its starting directory")
            self.assertIn("the barrier scan exited 2", (evidence / "failure.txt").read_text(), step.stderr)
            self.assertEqual(json.loads((evidence / "report.json").read_text())["identity"],
                             json.loads((evidence / "identity.json").read_text()))
        for named in (None, "../evidence"):
            with self.subTest(named=named):
                step, evidence = self.barriers_lane(self.AARCH64_CPUINFO, named=named, linked=True)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn("the build identity was refused", (evidence / "failure.txt").read_text(), step.stderr)
                self.assertIn("a symbolic link", (evidence / "identity.txt").read_text())
                self.assertEqual(sorted(path.name for path in evidence.glob("*.json")), ["build.json"])

    def test_the_barrier_scan_requires_the_pinned_demangler_before_building(self):
        version = "LLVM (http://llvm.org/):\n  LLVM version 22.1.8\n"
        for demangler, llvm, message in ((version, "99.0.0", "llvm-cxxfilt-99 is missing from PATH; provision LLVM 99.0.0 on the runner"),
                                         ("LLVM (http://llvm.org/):\n  LLVM version 22.1.7\n", "22.1.8", "the runner requires LLVM 22.1.8"),
                                         ("", "22.1.8", "the runner requires LLVM 22.1.8")):
            with self.subTest(demangler=demangler, llvm=llvm):
                step, evidence = self.barriers_lane(self.AARCH64_CPUINFO, demangler=demangler, llvm=llvm)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn(message, (evidence / "failure.txt").read_text())
                self.assertFalse((evidence / "build.json").exists())
        step, evidence = self.barriers_lane(self.AARCH64_CPUINFO)
        self.assertIn("the barrier scan exited 2", (evidence / "failure.txt").read_text(), step.stderr)
        report = json.loads((evidence / "report.json").read_text())
        self.assertEqual(report["demangler"]["command"], [str(self.dir / "bin" / "llvm-cxxfilt-22")])
        self.assertEqual(report["demangler"]["version"], ["LLVM (http://llvm.org/):", "  LLVM version 22.1.8"])

    def test_the_lane_pins_name_the_aarch64_core_and_keep_the_x86_cache_key(self):
        import hashlib

        for cpuinfo, cpu in ((self.AARCH64_CPUINFO, "implementer 0x41 part 0xd40"),
                             (self.X86_CPUINFO, "Intel(R) Xeon(R) Platinum 8375C CPU @ 2.90GHz")):
            with self.subTest(cpu=cpu):
                step, evidence = self.barriers_lane(cpuinfo)
                self.assertTrue((evidence / "pins.txt").exists(), step.stderr)
                pins = (evidence / "pins.txt").read_text()
                self.assertIn(f"; CPU {cpu}\n", pins)
                self.assertIn(f"- target cache {hashlib.sha256(f'{cpu} 1.99.0'.encode()).hexdigest()[:16]}\n", pins)
        step, evidence = self.barriers_lane("processor\t: 0\n")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("names no CPU model", (evidence / "failure.txt").read_text())
        self.assertFalse((evidence / "pins.txt").exists())

    def tag_compare_lane(self, lane, machine, objdump="LLVM (http://llvm.org/):\n  LLVM version 22.1.8\n"):
        """Run `rust-lane.sh LANE` for a tag comparison inspection lane under a `uname -m` reporting `machine`, stub
        native pins, stub `llvm-cxxfilt-22` and `llvm-objdump-22` (the latter reporting `objdump`), and a release
        build naming one stub test executable whose caller passes; return the step and its evidence directory. The
        stub executable is no ELF file, so the inspection refuses it after the lane has written its pins and
        identity."""
        run = Path(tempfile.mkdtemp(dir=self.dir))
        root, evidence = run / "root", run / "evidence"
        (root / "scripts").mkdir(parents=True)
        (run / "include" / "spdk").mkdir(parents=True)
        (run / "include" / "spdk" / "version.h").write_text("#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n"
                                                         "#define SPDK_VERSION_PATCH 1\n")
        (run / "cpuinfo").write_text(self.AARCH64_CPUINFO if machine == "aarch64" else self.X86_CPUINFO)
        (root / "scripts/rust-lane.sh").write_text((ROOT / "scripts/rust-lane.sh").read_text().replace("/proc/cpuinfo", str(run / "cpuinfo")))
        for script in ("scan-tag-compare.py", "scan-barriers.py", "judge-rc11.py"):
            (root / "scripts" / script).symlink_to(ROOT / "scripts" / script)
        (root / "verification").symlink_to(ROOT / "verification")
        exe = run / "kestrike-0000000000000002"
        exe.write_text("#!/usr/bin/env bash\necho 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; "
                       "900 filtered out; finished in 0.01s'\n")
        exe.chmod(0o755)
        profile = {"opt_level": "3", "debuginfo": 0, "debug_assertions": False, "overflow_checks": False, "test": True}
        messages = [{"reason": "compiler-artifact", "executable": str(exe), "profile": profile,
                     "target": {"name": "kestrike", "kind": ["lib"]}},
                    {"reason": "build-finished", "success": True}]
        (run / "build.json").write_text("".join(f"{json.dumps(message)}\n" for message in messages))
        version = "LLVM (http://llvm.org/):\n  LLVM version 22.1.8\n"
        stubs = {
            "uname": f'#!/usr/bin/env bash\n[ "$*" != -m ] || {{ echo {machine}; exit 0; }}\nexec {shutil.which("uname")} "$@"\n',
            "pkg-config": f"#!/usr/bin/env bash\ncase \" $* \" in\n  *' --variable=includedir libdpdk '*) echo {shlex.quote(str(run / 'include'))} ;;\n"
                          "  *) echo 25.03.0 ;;\nesac\n",
            "rustc": "#!/usr/bin/env bash\ncase \" $* \" in\n"
                     "  *' --print cfg '*) printf '%s\\n' 'target_feature=\"neon\"' 'target_feature=\"aes\"'\n"
                     f"    {STUB_LSE} ;;\n"
                     '  *) echo "rustc ${1#+} (stub)" ;;\nesac\n',
            "llvm-cxxfilt-22": f"#!/usr/bin/env bash\n[ \"$*\" != --version ] || {{ printf '%s' {shlex.quote(version)}; exit 0; }}\nexec cat\n",
            "llvm-objdump-22": f"#!/usr/bin/env bash\n[ \"$*\" != --version ] || {{ printf '%s' {shlex.quote(objdump)}; exit 0; }}\nexit 3\n",
        }
        for name, text in stubs.items():
            (self.dir / "bin" / name).write_text(text)
            (self.dir / "bin" / name).chmod(0o755)
        env = dict(self.env, HOME=str(run / "home"), EVIDENCE=str(evidence), GITHUB_STEP_SUMMARY=str(run / "summary.md"),
                   STUB_RUN=str(run / "build.json"), GITHUB_RUN_ID="4243", GITHUB_RUN_ATTEMPT="1", GITHUB_JOB=lane,
                   LLVM="22.1.8", STUB_ENV_DUMP=str(run / "cargo-env.txt"), CARGO_ENCODED_RUSTFLAGS="-Ctarget-feature=-lse",
                   CARGO_PROFILE_RELEASE_CODEGEN_UNITS="1")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", lane], cwd=root, env=env,
                              capture_output=True, text=True, timeout=120, check=False)
        return step, evidence, exe

    def test_the_tag_compare_lane_binds_the_release_build_and_refuses_another_host_or_objdump(self):
        step, evidence, exe = self.tag_compare_lane("tag-compare-aarch64", "aarch64")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the inspection exited 2 before writing report.json", (evidence / "failure.txt").read_text())
        identity = json.loads((evidence / "identity.json").read_text())
        self.assertEqual((identity["profile"], identity["lto"], identity["rustflags"], identity["target_features"]),
                         ("release", "false", "-C symbol-mangling-version=v0 -C target-feature=+lse", ["neon", "aes", "lse"]))
        build_env = env_dump(evidence.parent / "cargo-env.txt")
        self.assertEqual(build_env["RUSTFLAGS"], identity["rustflags"])
        self.assertNotIn("CARGO_ENCODED_RUSTFLAGS", build_env)
        self.assertEqual(identity["sha256"], hashlib.sha256(exe.read_bytes()).hexdigest())
        self.assertIn("CARGO_PROFILE_RELEASE_LTO", identity["profile_env"])
        # The lane builds the library test target at its own unit count, whatever the step's environment names,
        # and the identity records the count the build ran under.
        self.assertEqual(build_env["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"], "16")
        self.assertEqual((identity["codegen_units"], identity["profile_env"]["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"]),
                         ("16", "16"))
        self.assertIn("- objdump LLVM (http://llvm.org/):   LLVM version 22.1.8", (evidence / "pins.txt").read_text())
        step, evidence, _ = self.tag_compare_lane("tag-compare-x86-64", "x86_64")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the inspection exited 2 before writing report.json", (evidence / "failure.txt").read_text())
        identity = json.loads((evidence / "identity.json").read_text())
        self.assertEqual((identity["rustflags"], identity["target_features"]), ("-C symbol-mangling-version=v0", ["neon", "aes"]), step.stderr)
        build_env = env_dump(evidence.parent / "cargo-env.txt")
        self.assertEqual(build_env["RUSTFLAGS"], "-C symbol-mangling-version=v0")
        self.assertNotIn("CARGO_ENCODED_RUSTFLAGS", build_env)
        for lane, machine, objdump, message in (
                ("tag-compare-x86-64", "aarch64", None, "tag-compare-x86-64 inspects x86-64 code; this host is aarch64"),
                ("tag-compare-aarch64", "x86_64", None, "tag-compare-aarch64 inspects aarch64 code; this host is x86_64"),
                ("tag-compare-aarch64", "aarch64", "LLVM version 15.0.7\n", "the runner requires LLVM 22.1.8")):
            with self.subTest(lane=lane, machine=machine):
                step, evidence, _ = self.tag_compare_lane(lane, machine, *([objdump] if objdump else []))
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn(message, (evidence / "failure.txt").read_text())
                self.assertFalse((evidence / "build.json").exists())

    TSAN_CONTROL = "storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter"
    TSAN_POSITIVE = "storage::gate::tests::contending_takers_and_waiters_never_overlap_and_see_each_other"
    TSAN_LIST = (f"storage::gate::tests::gate_is_exclusive_and_reopens_on_release: test\n{TSAN_POSITIVE}: test\n{TSAN_CONTROL}: test\n"
                 "index::bucket::tests::a_bucket_holds_its_chains: test\n"
                 "net::client::route_tests::a_route_reaches_its_peer: test\n\n5 tests, 0 benchmarks\n")
    TSAN_PASSED = (f"test {TSAN_POSITIVE} ... ok\ntest index::bucket::tests::a_bucket_holds_its_chains ... ok\n"
                   "test net::client::route_tests::a_route_reaches_its_peer ... ok\n")
    TSAN_RESULT = "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 6100 filtered out; finished in 9.10s\n"
    # Report texts a control's process may write, by kind, trimmed from the aarch64 runtime's report: the racing
    # access's frames, then the creation stacks, which name the workload for any race between its threads.
    TSAN_CREATED = ("  Thread T3 (tid=4246, running) created by main thread at:\n"
                    "    #1 std::thread::scoped::Scope::spawn::<kestrike::storage::gate::tests::contend<…>::{closure#0}::{closure#0}> "
                    "scoped.rs:179\n")
    TSAN_RACE_FRAMES = ("WARNING: ThreadSanitizer: data race (pid=4243)\n  Read of size 8 at 0xffff953eb0e0 by thread T3:\n"
                        "    #0 {closure#0}<kestrike::storage::gate::WeakGate<core::sync::atomic::Atomic<u32>, true>> "
                        "/src/crates/kestrike/src/storage/gate.rs:355:34 (kestrike+0x40715b0)\n"
                        "    #1 std::sys::backtrace::__rust_begin_short_backtrace::<kestrike::storage::gate::tests::contend<…>::{closure#0}> "
                        "backtrace.rs:166:18\n" + TSAN_CREATED)
    TSAN_RACE_SUMMARY = "SUMMARY: ThreadSanitizer: data race /src/crates/kestrike/src/storage/gate.rs:355:34 in {closure#0}<…WeakGate…>\n"
    # A tuple is one report file per process, in order.
    TSAN_REPORTS = {
        "race": "==================\n" + TSAN_RACE_FRAMES + TSAN_RACE_SUMMARY + "==================\n",
        "other-frame": ("WARNING: ThreadSanitizer: data race (pid=4243)\n  Write of size 8 at 0x7b0400000010 by thread T2:\n"
                        "    #0 std::sync::poison::mutex::Mutex::lock /rust/library/std/src/sync/poison/mutex.rs:400:9\n" + TSAN_CREATED +
                        "SUMMARY: ThreadSanitizer: data race /rust/library/std/src/sync/poison/mutex.rs:400:9 in Mutex::lock\n"),
        "other-kind": ("WARNING: ThreadSanitizer: lock-order-inversion (potential deadlock) (pid=4243)\n"
                       "    #0 {closure#0} /src/crates/kestrike/src/storage/gate.rs:355:34\n" + TSAN_CREATED +
                       "SUMMARY: ThreadSanitizer: lock-order-inversion (potential deadlock) /src/crates/kestrike/src/storage/gate.rs:355:34 "
                       "in {closure#0}<\u2026WeakGate\u2026>\n"),
        "no-workload": TSAN_RACE_FRAMES.replace("storage::gate::tests::contend", "storage::gate::tests::other") + TSAN_RACE_SUMMARY,
        "split": (TSAN_RACE_FRAMES, "WARNING: ThreadSanitizer: data race (pid=4244)\n" + TSAN_RACE_SUMMARY),
    }

    def tsan_lane(self, machine="aarch64", symbolizer="usable", listing=None, list_exit=0, run=None, run_exit=0, run_report=False,
                  report="race", report_to="file", control_exit=66, cut=None, stale=None, relative=False, linked=False,
                  evidence_name="evidence"):
        """Run `rust-lane.sh tsan` under a `uname -m` reporting `machine`, stub native pins and a stub cargo that
        works in the package directory, as Cargo runs tests, whose listing prints `listing` and exits `list_exit`,
        and whose run prints `run` (with `@EXE@` naming the stub test executable) and exits `run_exit`, writing a
        report under the run's log_path when `run_report`. The run names a stub test executable whose control run
        writes the `TSAN_REPORTS` texts `report` (none for None) to its log_path files, or to stderr when
        `report_to` is `stderr`, then exits `control_exit`. `cut` (`build`, `run` or `control`) sets that phase's
        deadline to one second, which starts counting once the phase has written its report and begun to sleep
        past it. `stale` maps evidence-relative paths to files placed before the step. `symbolizer` is `usable`,
        `broken` (its `--version` fails) or `absent` (PATH holds no llvm-symbolizer). The evidence directory is
        `evidence_name` beside the checkout, passed relative to the lane's working directory when `relative`, and
        reached through a directory symlink when `linked`. HOME holds a space. The ambient environment asks Cargo
        for a colored, quiet and verbose display. The stub cargo fails as Cargo does when a call keeps both quiet and
        verbose, and otherwise applies the settings a call keeps to the run's `Running` status line as Cargo does:
        colored wraps the word in escapes, quiet drops the line, and verbose replaces the line with the backquoted
        command line, which holds the skipped control's ID. Return the step, its evidence directory and the cargo and
        executable call logs."""
        run_dir = Path(tempfile.mkdtemp(dir=self.dir))
        if linked:
            (run_dir.parent / f"{run_dir.name}-link").symlink_to(run_dir)
            run_dir = run_dir.parent / f"{run_dir.name}-link"
        root, evidence = run_dir / "root", run_dir / evidence_name
        (root / "scripts").mkdir(parents=True)
        (run_dir / "include" / "spdk").mkdir(parents=True)
        (run_dir / "include" / "spdk" / "version.h").write_text("#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n"
                                                             "#define SPDK_VERSION_PATCH 1\n")
        (run_dir / "cpuinfo").write_text(self.AARCH64_CPUINFO)
        lane = (ROOT / "scripts/rust-lane.sh").read_text().replace("/proc/cpuinfo", str(run_dir / "cpuinfo"))
        phase = {"build": "TSAN_BUILD_MINUTES", "run": "TSAN_RUN_MINUTES", "control": "TSAN_CONTROL_MINUTES"}.get(cut)
        if phase:
            self.assertIn(f'deadline "${{{phase}}}m"', lane)
            lane = lane.replace(f'deadline "${{{phase}}}m"', "deadline 1")
        (root / "scripts/rust-lane.sh").write_text(lane)
        for name, text in (stale or {}).items():
            (evidence / name).parent.mkdir(parents=True, exist_ok=True)
            (evidence / name).write_text(text, encoding="utf-8")
        calls, executions = run_dir / "cargo-calls", run_dir / "exe-calls"
        exe = run_dir / "kestrike-0000000000000003"
        texts = () if report is None else self.TSAN_REPORTS[report]
        texts = (texts,) if isinstance(texts, str) else texts
        # The one-second deadline starts after the cut phase touches `ready`, so any report writes finish before the
        # countdown.
        ready = shlex.quote(str(run_dir / "ready"))
        lines = ["#!/usr/bin/env bash", f'echo "$0 $* | $TSAN_OPTIONS" >> {shlex.quote(str(executions))}']
        for index, text in enumerate(texts):
            target = f'"${{TSAN_OPTIONS##*log_path=}}.{4243 + index}"' if report_to == "file" else "/dev/stderr"
            lines.append(f"printf '%s' {shlex.quote(text)} > {target}")
        lines += [f'[ {int(cut == "control")} = 0 ] || {{ touch {ready}; sleep 5; }}', f"exit {control_exit}"]
        exe.write_text("\n".join(lines) + "\n", encoding="utf-8")
        exe.chmod(0o755)
        self.assertTrue(exe.read_bytes().startswith(b"#!/usr/bin/env bash\n"))
        if run is None:
            run = f"     Running unittests src/lib.rs (@EXE@)\n\nrunning 3 tests\n{self.TSAN_PASSED}\n{self.TSAN_RESULT}\n"
        (run_dir / "list.txt").write_text(self.TSAN_LIST if listing is None else listing)
        run = run.replace("@EXE@", str(exe))
        status = re.compile(r"^( *Running)( .*\n)", re.MULTILINE)
        (run_dir / "run.txt").write_text(run)
        (run_dir / "run-colored.txt").write_text(status.sub("\x1b[1m\x1b[92m\\1\x1b[0m\\2", run))
        (run_dir / "run-quiet.txt").write_text(status.sub("", run))
        command = f"\\1 `\\2 'storage::' 'index::' 'net::client::route' --skip '{self.TSAN_CONTROL}'`\n"
        (run_dir / "run-verbose.txt").write_text(re.sub(r"^( *Running) unittests src/lib\.rs \((.*)\)\n", command, run,
                                                        flags=re.MULTILINE))
        cargo = textwrap.dedent(f"""\
            #!/usr/bin/env bash
            echo "$* | RUSTFLAGS=$RUSTFLAGS | TSAN_OPTIONS=$TSAN_OPTIONS | encoded=${{CARGO_ENCODED_RUSTFLAGS-unset}} | opt=$CARGO_PROFILE_DEV_OPT_LEVEL | debug=${{CARGO_PROFILE_DEV_DEBUG-unset}} | color=${{CARGO_TERM_COLOR-unset}} | quiet=${{CARGO_TERM_QUIET-unset}} | verbose=${{CARGO_TERM_VERBOSE-unset}} | target=$CARGO_TARGET_DIR" >> {shlex.quote(str(calls))}
            shown=run.txt
            [ "${{CARGO_TERM_COLOR-}}" != always ] || shown=run-colored.txt
            [ "${{CARGO_TERM_VERBOSE-}}" != true ] || shown=run-verbose.txt
            [ "${{CARGO_TERM_QUIET-}}" != true ] || shown=run-quiet.txt
            [ "${{CARGO_TERM_QUIET-}}${{CARGO_TERM_VERBOSE-}}" != truetrue ] || {{ echo 'error: cannot set both `term.verbose` and `term.quiet`' >&2; exit 101; }}
            mkdir -p crates/kestrike && cd crates/kestrike
            case " $* " in
              *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
              *" --list "*)
                [ {int(cut == "build")} = 0 ] || {{ touch {ready}; sleep 5; }}
                cat {shlex.quote(str(run_dir / 'list.txt'))}; exit {list_exit} ;;
              *" --skip "*)
                [ {int(run_report)} = 0 ] || printf 'WARNING: ThreadSanitizer: data race\\n' > "${{TSAN_OPTIONS##*log_path=}}.4242"
                [ {int(cut == "run")} = 0 ] || {{ touch {ready}; sleep 5; }}
                cat {shlex.quote(str(run_dir))}/"$shown"; exit {run_exit} ;;
            esac
            echo "unexpected cargo $*" >&2; exit 97
            """)
        sleep = shutil.which("sleep")
        stubs = {
            "cargo": cargo,
            "uname": f'#!/usr/bin/env bash\n[ "$*" != -m ] || {{ echo {machine}; exit 0; }}\nexec {shutil.which("uname")} "$@"\n',
            "pkg-config": f"#!/usr/bin/env bash\ncase \" $* \" in\n  *' --variable=includedir libdpdk '*) echo {shlex.quote(str(run_dir / 'include'))} ;;\n"
                          "  *) echo 25.03.0 ;;\nesac\n",
            "sleep": (f'#!/usr/bin/env bash\n[ "$*" != 1 ] || for _ in $(seq 600); do [ ! -e {ready} ] || break; {sleep} 0.05; done\n'
                      f'exec {sleep} "$@"\n'),
        }
        bin_dir = run_dir / "bin"
        bin_dir.mkdir()
        for name, body in stubs.items():
            (bin_dir / name).write_text(body)
            (bin_dir / name).chmod(0o755)
        if symbolizer != "absent":
            self.symbolizer_stub(usable=symbolizer == "usable", directory=bin_dir)
        env = {name: value for name, value in self.env.items() if name not in {"CARGO_PROFILE_DEV_DEBUG", "CARGO_PROFILE_DEV_OPT_LEVEL"}}
        env.update(PATH=f"{bin_dir}:{self.tsan_system()}", HOME=str(run_dir / "home dir"),
                   EVIDENCE=f"../{evidence_name}" if relative else str(evidence),
                   GITHUB_STEP_SUMMARY=str(run_dir / "summary.md"), CARGO_ENCODED_RUSTFLAGS="--cfg ambient",
                   CARGO_TERM_COLOR="always", CARGO_TERM_QUIET="true", CARGO_TERM_VERBOSE="true")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "tsan"], cwd=root, env=env,
                              capture_output=True, text=True, timeout=120, check=False)
        read = lambda path: path.read_text() if path.exists() else ""
        return step, evidence, read(calls), read(executions)

    def tsan_system(self):
        """A directory linking every command on this test's PATH except llvm-symbolizer, first entry per name, so a
        host llvm-symbolizer stays off the tsan fixture's PATH; built once per test."""
        system = self.dir / "tsan-system"
        if not system.exists():
            system.mkdir()
            for directory in self.env["PATH"].split(os.pathsep):
                if not os.path.isdir(directory):
                    continue
                for entry in os.scandir(directory):
                    if entry.name != "llvm-symbolizer" and not os.path.lexists(system / entry.name):
                        (system / entry.name).symlink_to(entry.path)
        return system

    def test_the_tsan_step_runs_the_selection_then_requires_the_control_to_race(self):
        step, evidence, calls, executions = self.tsan_lane()
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        build = "+nightly-2026-07-27 test --locked -Zbuild-std --target aarch64-unknown-linux-gnu -p kestrike --lib --"
        self.assertIn(f"{build} --list | RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse |", calls)
        self.assertIn(f"{build} storage:: index:: net::client::route --skip {self.TSAN_CONTROL} |", calls)
        self.assertIn("TSAN_OPTIONS=halt_on_error=0 allocator_may_return_null=1 log_path=" + str(evidence / "tsan-run/report"), calls)
        # An ambient encoded flag variable would replace RUSTFLAGS; the build runs without it, at the lanes' profile,
        # in a target cache of its own.
        # The step needs Cargo's `Running` line visible, uncolored and in its concise form to extract the executable path.
        self.assertEqual(len(re.findall(r"\| encoded=unset \| opt=1 \| debug=line-tables-only \| color=never \| quiet=false "
                                        r"\| verbose=false \| target=[^|\n]+-tsan\n", calls)), 2, calls)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        target = re.search(r"\| target=([^|\n]+-tsan)\n", calls).group(1)
        self.assertIn(" ", target, "HOME holds a space, so the replay must quote the target directory")
        replay = [shlex.split(line) for line in (evidence / "replay.txt").read_text().splitlines()]
        self.assertEqual(replay, [
            ["env", "-u", "CARGO_ENCODED_RUSTFLAGS", "CARGO_PROFILE_DEV_OPT_LEVEL=1", "CARGO_PROFILE_DEV_DEBUG=line-tables-only",
             "CARGO_TERM_COLOR=never", "CARGO_TERM_QUIET=false", "CARGO_TERM_VERBOSE=false",
             f"CARGO_TARGET_DIR={target}", f"SPDK_PKG_CONFIG_PATH={self.env['SPDK_PKG_CONFIG_PATH']}",
             "RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse",
             f"TSAN_OPTIONS=halt_on_error=0 allocator_may_return_null=1 log_path={evidence / 'tsan-run/report'}",
             "cargo", "+nightly-2026-07-27", "test", "--locked", "-Zbuild-std", "--target", "aarch64-unknown-linux-gnu", "-p", "kestrike",
             "--lib", "--", "storage::", "index::", "net::client::route", "--skip", self.TSAN_CONTROL],
            ["env", f"TSAN_OPTIONS=halt_on_error=1 allocator_may_return_null=1 log_path={evidence / 'tsan-control/report'}",
             str(evidence.parent / "kestrike-0000000000000003"), "--exact", self.TSAN_CONTROL]])
        # The control runs alone, by exact ID, in the executable the run named, halting on its first report.
        self.assertEqual(executions.count("\n"), 1, executions)
        self.assertRegex(executions, rf"kestrike-0000000000000003 --exact {re.escape(self.TSAN_CONTROL)} \| halt_on_error=1 "
                                     rf"allocator_may_return_null=1 log_path={re.escape(str(evidence / 'tsan-control/report'))}\n")
        self.assertEqual((evidence / "controls.txt").read_text(), f"{self.TSAN_CONTROL}\t66\tfound\n")
        self.assertIn("RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse; TSAN_OPTIONS=halt_on_error=0", (evidence / "pins.txt").read_text())
        self.assertIn(f"- llvm-symbolizer {evidence.parent / 'bin/llvm-symbolizer'}; LLVM (http://llvm.org/): LLVM version 22.1.8\n",
                      (evidence / "pins.txt").read_text())
        summary = (evidence.parent / "summary.md").read_text()
        for filter, listed in (("storage::", 3), ("index::", 1), ("net::client::route", 1)):
            self.assertIn(f"- ThreadSanitizer filter {filter} lists {listed} tests by prefix\n", summary)
        for filter, passed in (("storage::", 1), ("index::", 1), ("net::client::route", 1)):
            self.assertIn(f"- ThreadSanitizer filter {filter} passed {passed} tests\n", summary)
        self.assertIn("- this step credits no obligation record; a clean run judges only the schedules that ran and is no evidence "
                      "about reordering on a weakly ordered CPU\n", summary)
        self.assertFalse((evidence / "failure.txt").exists())

    def test_the_tsan_step_clears_earlier_reports_and_records_before_it_runs(self):
        """Reports and records an earlier invocation left in the evidence directory neither fail a clean run nor
        stand in for this run's control or verdict."""
        with self.subTest(case="a selection report and a failure record"):
            step, evidence, _, _ = self.tsan_lane(stale={"tsan-run/report.1": self.TSAN_REPORTS["race"], "failure.txt": "old\n"})
            self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
            self.assertFalse((evidence / "failure.txt").exists())
        with self.subTest(case="a control report"):
            step, evidence, _, _ = self.tsan_lane(report=None, stale={"tsan-control/report.1": self.TSAN_REPORTS["race"]})
            self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
            self.assertIn("exited 66 with its report absent", (evidence / "failure.txt").read_text())
        with self.subTest(case="a passing control record and exit record"):
            step, evidence, _, _ = self.tsan_lane(list_exit=101, stale={"controls.txt": f"{self.TSAN_CONTROL}\t66\tfound\n",
                                                                        "exit.txt": "0\n"})
            self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
            self.assertIn("list failed", (evidence / "failure.txt").read_text())
            self.assertFalse((evidence / "controls.txt").exists())
            self.assertFalse((evidence / "exit.txt").exists())

    def test_the_tsan_step_reads_reports_at_the_evidence_path_cargo_s_test_processes_write(self):
        """The stub cargo runs the tests from the package directory, as Cargo does. A relative EVIDENCE still
        collects the run's reports, a symlinked one keeps its spelling, and a path TSAN_OPTIONS cannot carry in
        log_path is refused before any build."""
        with self.subTest(case="relative"):
            step, evidence, _, _ = self.tsan_lane(relative=True)
            self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        with self.subTest(case="relative with a run report"):
            step, evidence, _, executions = self.tsan_lane(relative=True, run_report=True)
            self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
            self.assertIn("the sanitized run wrote reports report.4242", (evidence / "failure.txt").read_text())
            self.assertEqual(executions, "")
        with self.subTest(case="linked"):
            step, evidence, calls, executions = self.tsan_lane(linked=True)
            self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
            self.assertIn(f"log_path={evidence / 'tsan-run/report'} |", calls)
            self.assertIn(f"log_path={evidence / 'tsan-control/report'}\n", executions)
        for name, options in (("a space", {"evidence_name": "evi dence"}), ("a colon", {"evidence_name": "evi:dence"}),
                              ("a comma in a relative path's ancestor", {"evidence_name": "a,b/evidence", "relative": True})):
            with self.subTest(case=name):
                step, evidence, calls, executions = self.tsan_lane(**options)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertIn("holds a character TSAN_OPTIONS cannot carry in log_path", (evidence / "failure.txt").read_text())
                self.assertEqual((calls, executions), ("", ""))

    def test_the_tsan_constants_name_the_gate_workload_and_its_miri_roles(self):
        """The lane's control, positive test and frame name functions of the gate's tests, and the control and
        positive test hold the Miri lane's control and test roles, so a rename the lane misses fails here."""
        lane = (ROOT / "scripts/rust-lane.sh").read_text()
        constants = {name: re.search(rf"^{name}=(\S+)$", lane, re.MULTILINE).group(1)
                     for name in ("TSAN_CONTROL", "TSAN_POSITIVE", "TSAN_FRAME")}
        self.assertEqual((constants["TSAN_CONTROL"], constants["TSAN_POSITIVE"]), (self.TSAN_CONTROL, self.TSAN_POSITIVE))
        gate = (ROOT / "crates/kestrike/src/storage/gate.rs").read_text()
        for name, value in constants.items():
            with self.subTest(constant=name):
                self.assertTrue(value.startswith("storage::gate::tests::"), value)
                self.assertRegex(gate, rf"\n    fn {re.escape(value.rsplit('::', 1)[1])}\b[<(]")
        select = load("select_tests", ROOT / "scripts/select-tests.py")
        miri = select.load_inventory(select.INVENTORY)["miri"]
        self.assertIn(constants["TSAN_CONTROL"], [control["test"] for control in miri["controls"]])
        self.assertIn(constants["TSAN_POSITIVE"], miri["tests"])

    NO_CREDIT = "- this step credits no obligation record;"
    TSAN_RECORDS = ("pins", "pkg-config", "replay", "list", "run", "exit", "control", "controls", "failure")

    def test_the_tsan_step_refuses_another_host_or_a_missing_symbolizer_before_building(self):
        stale = {f"{name}.txt": "old\n" for name in self.TSAN_RECORDS}
        stale.update({"tsan-run/report.1": "old\n", "tsan-control/report.1": "old\n"})
        for machine, symbolizer, message in (("x86_64", "usable", "the ThreadSanitizer run needs a native AArch64 host, not x86_64"),
                                             ("aarch64", "absent", "llvm-symbolizer is missing from PATH"),
                                             ("aarch64", "broken", "llvm-symbolizer --version failed")):
            with self.subTest(machine=machine, symbolizer=symbolizer):
                step, evidence, calls, executions = self.tsan_lane(machine=machine, symbolizer=symbolizer, stale=stale)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn(message, (evidence / "failure.txt").read_text())
                self.assertEqual((calls, executions), ("", ""))
                summary = (evidence.parent / "summary.md").read_text()
                self.assertIn(self.NO_CREDIT, summary)
                self.assertIn(f"- red: {message}", summary)
                # The TSAN step clears stale reports and records before writing failure.txt for a refused invocation.
                self.assertEqual(sorted(path.name for path in evidence.iterdir()), ["failure.txt"])

    def test_the_tsan_step_fails_each_unclean_run_before_the_control(self):
        absent = str(self.dir / "absent")
        clean = lambda body, exe=absent: f"     Running unittests src/lib.rs ({exe})\n\nrunning 3 tests\n{body}\n"
        cases = (
            ("a failed listing", dict(list_exit=101), "list failed"),
            ("a cut build", dict(cut="build"), "list failed"),
            ("an empty filter", dict(listing=self.TSAN_LIST.replace("index::bucket", "storage::index::bucket")),
             "no listed test starts with the filter index::"),
            ("a listing without the control", dict(listing=self.TSAN_LIST.replace(f"{self.TSAN_CONTROL}: test\n", "")),
             "compiled without cfg(kestrike_tsan)"),
            ("a report beside exit 0", dict(run_report=True), "the sanitized run wrote reports report.4242"),
            ("a failed test", dict(run_exit=101, run=clean(self.TSAN_PASSED + "test storage::x ... FAILED\n\ntest result: FAILED. 3 passed; 1 failed;")),
             "the sanitized run exited 101"),
            ("a cut run", dict(cut="run"), "the sanitized run reached its"),
            ("a cut run after a report", dict(cut="run", run_report=True),
             "deadline after writing reports report.4242; see run.txt and tsan-run/"),
            ("a 0 passed summary", dict(run=clean("test result: ok. 0 passed; 0 failed; 0 ignored;")), "reported no passing test result"),
            ("no positive gate line", dict(run=clean(self.TSAN_PASSED.replace(f"test {self.TSAN_POSITIVE} ... ok\n", "") + self.TSAN_RESULT)),
             f"no passing line for {self.TSAN_POSITIVE}"),
            ("a run that executed the control", dict(run=clean(self.TSAN_PASSED + f"test {self.TSAN_CONTROL} ... ok\n" + self.TSAN_RESULT)),
             f"the sanitized run executed {self.TSAN_CONTROL}"),
            ("a filter whose tests were all ignored",
             dict(run=clean(self.TSAN_PASSED.replace("index::bucket::tests::a_bucket_holds_its_chains ... ok",
                                                     "index::bucket::tests::a_bucket_holds_its_chains ... ignored\n"
                                                     "test storage::index::bucket::tests::a_nested_bucket ... ok") + self.TSAN_RESULT)),
             "passed no test that starts with the filter index::"),
            ("an executable that does not exist", dict(run=clean(self.TSAN_PASSED + self.TSAN_RESULT)),
             "names no one library-test executable"),
            ("two executables", dict(run=clean(self.TSAN_PASSED + self.TSAN_RESULT, exe="@EXE@") + "     Running unittests src/lib.rs (@EXE@)\n"),
             "names no one library-test executable"),
        )
        for name, options, message in cases:
            with self.subTest(case=name):
                step, evidence, _, executions = self.tsan_lane(**options)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertIn(message, (evidence / "failure.txt").read_text())
                self.assertEqual(executions, "", "the control ran after a refused run")
                self.assertIn(self.NO_CREDIT, (evidence.parent / "summary.md").read_text())
                if options.get("cut"):
                    self.assertEqual((evidence / "exit.txt").read_text(), "124\n")

    def test_the_tsan_step_fails_each_control_without_its_race_report(self):
        """The control must exit nonzero inside its deadline and write one report file holding a data race summarized
        in storage/gate.rs and a frame of the gate's contention workload; each condition fails the step on its own."""
        for name, options, record in (
                ("a race report beside exit 0", dict(control_exit=0), "0\tfound"),
                ("a race report and a cut control", dict(cut="control"), "124\tfound"),
                ("no report", dict(report=None, control_exit=101), "101\tabsent"),
                ("a race summarized outside gate.rs", dict(report="other-frame"), "66\tabsent"),
                ("a gate.rs race outside the workload", dict(report="no-workload"), "66\tabsent"),
                ("the summary and the frame in two files", dict(report="split"), "66\tabsent"),
                ("another report kind in the workload", dict(report="other-kind"), "66\tabsent"),
                ("the race on stderr alone", dict(report_to="stderr"), "66\tabsent")):
            with self.subTest(case=name):
                step, evidence, _, _ = self.tsan_lane(**options)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertEqual((evidence / "controls.txt").read_text(), f"{self.TSAN_CONTROL}\t{record}\n")
                code, found = record.split("\t")
                self.assertIn(f"exited {code} with its report {found}", (evidence / "failure.txt").read_text())
                self.assertIn(self.NO_CREDIT, (evidence.parent / "summary.md").read_text())
                control = shlex.split((evidence / "replay.txt").read_text().splitlines()[-1])
                self.assertEqual(control[2:], [str(evidence.parent / "kestrike-0000000000000003"), "--exact", self.TSAN_CONTROL])
                self.assertTrue(control[1].startswith("TSAN_OPTIONS=halt_on_error=1 "), control)
                if code == "124":
                    self.assertEqual((evidence / "exit.txt").read_text(), "124\n")

    LITMUS = (("storage::litmus_tests::a_parked_credit_keeps_its_record_flagged_against_a_scan", "credit"),
              ("storage::litmus_tests::a_pinned_reader_is_seen_by_a_pass_that_starts_past_the_bump", "grace"),
              ("storage::litmus_tests::a_departed_failure_is_seen_with_its_terminal", "fill"))

    def litmus_output(self, lines=None):
        """A run's output: one `ok` test per loop, each printing `lines[name]` (by default a clean line)."""
        lines = lines or {}
        body = "".join(f"test {test} ... {lines.get(name, f'litmus: {name} ran 10000000 rounds; aarch64 forbidden=0 control=1500')}\nok\n"
                       for test, name in self.LITMUS)
        return f"\nrunning 3 tests\n{body}\ntest result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 6168 filtered out\n"

    def litmus_lane(self, machine="aarch64", run=None, run_exit=0, build_exit=0, cut=None, locale=None):
        """Run `rust-lane.sh litmus` under a `uname -m` reporting `machine`, stub native pins and a stub cargo whose
        build exits `build_exit` and whose run prints `run` and exits `run_exit`; `cut` (`build` or `run`) sets
        that phase's deadline to one second and makes it sleep past it. `run` may be bytes. `locale` holds the only
        locale variables the lane's environment carries, by default `LC_ALL=C.UTF-8`; ambient flag and profile
        variables conflict with the lane's own. Return the step, its evidence directory and the cargo call log."""
        run_dir = Path(tempfile.mkdtemp(dir=self.dir))
        root, evidence = run_dir / "root", run_dir / "evidence"
        (root / "scripts").mkdir(parents=True)
        (run_dir / "include" / "spdk").mkdir(parents=True)
        (run_dir / "include" / "spdk" / "version.h").write_text("#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n"
                                                             "#define SPDK_VERSION_PATCH 1\n")
        (run_dir / "cpuinfo").write_text(self.AARCH64_CPUINFO)
        lane = (ROOT / "scripts/rust-lane.sh").read_text().replace("/proc/cpuinfo", str(run_dir / "cpuinfo"))
        if cut:
            phase = {"build": "LITMUS_BUILD_MINUTES", "run": "LITMUS_RUN_MINUTES"}[cut]
            self.assertIn(f'deadline "${{{phase}}}m"', lane)
            lane = lane.replace(f'deadline "${{{phase}}}m"', "deadline 1")
        (root / "scripts/rust-lane.sh").write_text(lane)
        run = self.litmus_output() if run is None else run
        (run_dir / "run.txt").write_bytes(run if isinstance(run, bytes) else run.encode())
        calls = run_dir / "cargo-calls"
        stubs = {
            "cargo": textwrap.dedent(f"""\
                #!/usr/bin/env bash
                echo "$* | RUSTFLAGS=${{RUSTFLAGS-unset}} | encoded=${{CARGO_ENCODED_RUSTFLAGS-unset}} | opt=$CARGO_PROFILE_DEV_OPT_LEVEL | debug=$CARGO_PROFILE_DEV_DEBUG | target=$CARGO_TARGET_DIR" >> {shlex.quote(str(calls))}
                case " $* " in
                  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;
                  *" --no-run "*)
                    [ {int(cut == "build")} = 0 ] || sleep 5
                    echo "built"; exit {build_exit} ;;
                  *" --nocapture "*)
                    [ {int(cut == "run")} = 0 ] || sleep 5
                    cat {shlex.quote(str(run_dir / 'run.txt'))}; exit {run_exit} ;;
                esac
                echo "unexpected cargo $*" >&2; exit 97
                """),
            "uname": f'#!/usr/bin/env bash\n[ "$*" != -m ] || {{ echo {machine}; exit 0; }}\nexec {shutil.which("uname")} "$@"\n',
            "pkg-config": f"#!/usr/bin/env bash\ncase \" $* \" in\n  *' --variable=includedir libdpdk '*) echo {shlex.quote(str(run_dir / 'include'))} ;;\n"
                          "  *) echo 25.03.0 ;;\nesac\n",
        }
        bin_dir = run_dir / "bin"
        bin_dir.mkdir()
        for name, body in stubs.items():
            (bin_dir / name).write_text(body)
            (bin_dir / name).chmod(0o755)
        ambient = {name: value for name, value in self.env.items() if name != "LANG" and not name.startswith("LC_")}
        env = dict(ambient, **({"LC_ALL": "C.UTF-8"} if locale is None else locale),
                   PATH=f"{bin_dir}:{self.env['PATH']}", HOME=str(run_dir / "home dir"), EVIDENCE=str(evidence),
                   GITHUB_STEP_SUMMARY=str(run_dir / "summary.md"), RUSTFLAGS="--cfg ambient", CARGO_ENCODED_RUSTFLAGS="--cfg ambient",
                   CARGO_PROFILE_DEV_OPT_LEVEL="3", CARGO_PROFILE_DEV_DEBUG="full")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "litmus"], cwd=root, env=env,
                              capture_output=True, text=True, errors="replace", timeout=120, check=False)
        return step, evidence, calls.read_text() if calls.exists() else ""

    def test_the_litmus_step_runs_each_loop_by_exact_id_and_reports_its_line(self):
        step, evidence, calls = self.litmus_lane()
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        ids = " ".join(test for test, _ in self.LITMUS)
        # The ambient flag and profile variables conflict with the lane's; each Cargo call runs without the flag
        # variables, at the lane's profile, in the target cache pins selected.
        flags = r"RUSTFLAGS=unset \| encoded=unset \| opt=1 \| debug=line-tables-only \| target=([^|\n]+)"
        build = matched(rf"^\+1\.99\.0 test --locked -p kestrike --lib --no-run \| {flags}$", calls, re.MULTILINE)
        arguments = ["+1.99.0", "test", "--locked", "-p", "kestrike", "--lib", "--", "--ignored", "--nocapture", "--test-threads=1",
                     "--exact", *(test for test, _ in self.LITMUS)]
        run = matched(rf"^{re.escape(' '.join(arguments))} \| {flags}$", calls, re.MULTILINE)
        self.assertLess(build.start(), run.start())
        self.assertEqual(build.group(1), run.group(1))
        self.assertIn(" ", run.group(1), "HOME holds a space, so the replay must quote the target directory")
        replay = [shlex.split(line) for line in (evidence / "replay.txt").read_text().splitlines()]
        self.assertEqual(replay, [[
            "env", "-u", "RUSTFLAGS", "-u", "CARGO_ENCODED_RUSTFLAGS", "CARGO_PROFILE_DEV_OPT_LEVEL=1",
            "CARGO_PROFILE_DEV_DEBUG=line-tables-only", f"CARGO_TARGET_DIR={run.group(1)}",
            f"SPDK_PKG_CONFIG_PATH={self.env['SPDK_PKG_CONFIG_PATH']}", "cargo", *arguments]])
        self.assertIn("- rustc 1.99.0 (stub)", (evidence / "pins.txt").read_text())
        summary = (evidence.parent / "summary.md").read_text()
        self.assertIn("- this step credits no obligation record; zero forbidden outcomes is a finite sample for one build on one CPU\n",
                      summary)
        for _, name in self.LITMUS:
            self.assertIn(f"- litmus: {name} ran 10000000 rounds; aarch64 forbidden=0 control=1500\n", summary)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")

    def test_the_litmus_step_refuses_another_host_before_building(self):
        for machine in ("x86_64", "arm64"):
            with self.subTest(machine=machine):
                step, evidence, calls = self.litmus_lane(machine=machine)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn(f"the litmus loops need a native AArch64 host, not {machine}", (evidence / "failure.txt").read_text())
                self.assertEqual(calls, "")
                self.assertEqual((evidence.parent / "summary.md").read_text(),
                                 "- this step credits no obligation record; zero forbidden outcomes is a finite sample for one build on one CPU\n"
                                 f"- red: the litmus loops need a native AArch64 host, not {machine}\n")

    def test_the_litmus_step_fails_each_line_it_does_not_accept(self):
        clean = "litmus: grace ran 10000000 rounds; aarch64 forbidden=0 control=1500"
        for name, options, message in (
                ("a missing line", dict(run=self.litmus_output({"grace": ""})), "the grace loop printed 0 lines"),
                ("a repeated line", dict(run=self.litmus_output({"grace": f"{clean}\n{clean}"})), "the grace loop printed 2 lines"),
                ("another round count", dict(run=self.litmus_output({"grace": clean.replace("10000000", "1000000")})),
                 "the grace loop did not report aarch64, 10000000 rounds"),
                ("a line without aarch64", dict(run=self.litmus_output({"grace": clean.replace("aarch64", "x86_64")})),
                 "the grace loop did not report aarch64"),
                ("forbidden=1", dict(run=self.litmus_output({"grace": clean.replace("forbidden=0", "forbidden=1")}), run_exit=101),
                 "the grace loop did not report aarch64, 10000000 rounds, forbidden=0"),
                ("control=0", dict(run=self.litmus_output({"grace": clean.replace("control=1500", "control=0")})),
                 "and a positive control"),
                ("text after the control", dict(run=self.litmus_output({"grace": clean + "x"})), "and a positive control"),
                ("a failed run with clean lines", dict(run_exit=101), "the litmus loops exited 101"),
                ("a cut run", dict(cut="run"), "reached their 5-minute deadline"),
                ("a failed build", dict(build_exit=101), "build failed"),
                ("a cut build", dict(cut="build"), "build failed")):
            with self.subTest(case=name):
                step, evidence, _ = self.litmus_lane(**options)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertIn(message, (evidence / "failure.txt").read_text())
                if options.get("cut"):
                    self.assertEqual((evidence / "exit.txt").read_text(), "124\n")

    def test_the_litmus_step_judges_each_line_by_bytes_in_any_locale(self):
        """Under a UTF-8 locale, a byte that is not UTF-8 after a valid control would end grep's match early and
        leave a clean-looking line; the lane judges bytes, so the line keeps the byte and fails. grep takes its
        locale from the lane's environment, where `LC_ALL` selects UTF-8 or `LANG` alone does."""
        clean = "litmus: grace ran 10000000 rounds; aarch64 forbidden=0 control=1500"
        run = self.litmus_output({"grace": "GRACE"}).encode().replace(b"GRACE", clean.encode() + b"\xff0")
        for locale in ({"LC_ALL": "C.UTF-8"}, {"LANG": "C.UTF-8"}):
            with self.subTest(locale=locale):
                step, evidence, _ = self.litmus_lane(run=run, locale=locale)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertIn(b"the grace loop did not report aarch64, 10000000 rounds, forbidden=0 and a positive control",
                              (evidence / "failure.txt").read_bytes())

    def test_the_litmus_step_fails_a_run_that_holds_a_nul_byte(self):
        """GNU grep treats output that holds a NUL byte as binary and can suppress its matching lines, which would
        hide a loop's second line past the NUL; the lane fails such a run whatever its lines say. The filler places
        the NUL beyond the first block grep reads, after it has printed the first line."""
        second = "litmus: fill ran 10000000 rounds; aarch64 forbidden=0 control=0"
        run = (self.litmus_output() + ("p" * 63 + "\n") * 4096).encode() + b"\0\n" + second.encode() + b"\n"
        step, evidence, _ = self.litmus_lane(run=run)
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertIn("the litmus run wrote a NUL byte", (evidence / "failure.txt").read_text())

    def test_the_litmus_ids_are_exactly_the_registered_native_loops(self):
        """Every registered native loop runs in the lane, and the lane runs no unregistered test, so a renamed or
        added loop fails here rather than at the next live run."""
        lane = (ROOT / "scripts/rust-lane.sh").read_text()
        block = re.search(r"^LITMUS_TESTS=\(\n(.*?)\n\)$", lane, re.MULTILINE | re.DOTALL)
        self.assertIsNotNone(block)
        entries = dict(line.strip().strip('"').split() for line in block.group(1).splitlines())
        ids = set(entries)
        rows = json.loads((ROOT / "scripts/test-registry.json").read_text())["rows"]
        cause = "native litmus loop; the litmus lane runs it on aarch64"
        # A row joins by its module or by the lane's cause, so a loop with other cause text and a foreign row with
        # this cause both fail.
        litmus = [row for row in rows if row["id"].startswith("storage::litmus_tests::") or row["cause"] == cause]
        for cfg in ("ordinary", "miri"):
            registered = {row["id"] for row in litmus if row["cfg"] == cfg and row["target"] == "kestrike"}
            self.assertEqual(registered, ids, cfg)
        self.assertEqual({(row["target"], row["class"], row["cause"]) for row in litmus}, {("kestrike", "search-bound", cause)})
        self.assertEqual(entries, dict(self.LITMUS))

    def test_the_loops_print_the_line_the_lane_parses(self):
        """Each loop's report renders, at the lane's round count, the clean line the stub cases show the lane
        accepts, and names the kernel the lane pairs with that loop's test ID."""
        lane = (ROOT / "scripts/rust-lane.sh").read_text()
        entries = dict(line.strip().strip('"').split()
                       for line in matched(r"^LITMUS_TESTS=\(\n(.*?)\n\)$", lane, re.MULTILINE | re.DOTALL).group(1).splitlines())
        source = (ROOT / "crates/kestrike/src/storage/litmus_tests.rs").read_text()
        rounds = int(matched(r"^const ROUNDS: u64 = ([\d_]+);$", source, re.MULTILINE).group(1).replace("_", ""))
        self.assertEqual(rounds, int(matched(r"^LITMUS_ROUNDS=(\d+)$", lane, re.MULTILINE).group(1)))
        template = matched(r'println!\(\s*"(litmus: [^"]*)",\s*std::env::consts::ARCH\s*\)', source).group(1)
        for test, name in self.LITMUS:
            with self.subTest(name=name):
                line = template.replace("{}", "aarch64", 1).format(name=name, ROUNDS=rounds, forbidden=0, control=1500)
                self.assertIn(f"test {test} ... {line}\n", self.litmus_output())
        reports = dict(re.findall(r'^fn (\w+)\(\) \{\s*report\(\s*"(\w+)",', source, re.MULTILINE))
        self.assertEqual({f"storage::litmus_tests::{test}": name for test, name in reports.items()}, entries)

    PLANT_STORE = {
        "r01-caught": {"id": "r01-caught", "files": ["crates/a/src/serve.rs"], "proof": "a::serve_tests::one",
                       "expected": ["upload"], "miss_cause": {"cause": "workload", "evidence": "no run reaches the line"}},
        "r02-missed": {"id": "r02-missed", "files": ["crates/a/src/serve.rs", "crates/a/src/owner.rs"],
                       "proof": "a::owner::tests::two", "expected": [],
                       "miss_cause": {"cause": "environment", "evidence": "no profile runs the file"}},
    }
    PLANT_RUNNER_STUB = textwrap.dedent("""\
        import argparse, json, os, sys, time
        from pathlib import Path
        plan = json.loads(Path(os.environ["STUB_PLAN"]).read_text())
        Path(os.environ["STUB_ARGV"]).write_text(json.dumps([sys.argv[1:], os.environ.get("RUSTUP_TOOLCHAIN")]))
        parser = argparse.ArgumentParser()
        for name in ("--campaign", "--workers", "--work"):
            parser.add_argument(name)
        parser.add_argument("--plant", action="append", default=[])
        args = parser.parse_args()
        if plan["rebuilt"] is not None:
            (Path(os.environ["CARGO_TARGET_DIR"]) / "debug/campaign").write_text(plan["rebuilt"])
        Path(os.environ["STUB_ARGV"]).with_name("campaign-ran").write_text(Path(args.campaign).read_text())
        time.sleep(plan["sleep"])
        if plan["score"] is not None:
            Path("target/plants").mkdir(parents=True, exist_ok=True)
            Path("target/plants/score.json").write_text(json.dumps(plan["score"]))
            print(plan["score"]["sentence"])
        sys.exit(plan["exit"])
        """)

    def plants_root(self, store=None):
        """A Git checkout that holds the lane, a plant store of `store`'s records and one commit, and that commit:
        the files a plant store's run and the lane's selection rule read. The rule takes a proof's file from the
        module walk of `scripts/verify-receipts.py`, so the checkout holds that script, the lexer and the
        inventory it loads, and a library of `kestrike` that declares the module of each proof of PLANT_STORE:
        one in a file of its own, one inline in its module's file."""
        run_dir = Path(tempfile.mkdtemp(dir=self.dir))
        root = run_dir / "root"
        (root / "scripts").mkdir(parents=True)
        (run_dir / "cpuinfo").write_text(self.AARCH64_CPUINFO)
        lane = (ROOT / "scripts/rust-lane.sh").read_text().replace("/proc/cpuinfo", str(run_dir / "cpuinfo"))
        (root / "scripts/rust-lane.sh").write_text(lane)
        for name in ("verify-receipts.py", "judge-rc11.py", "test-inventory.json"):
            shutil.copy(ROOT / "scripts" / name, root / "scripts" / name)
        for path, text in (("lib.rs", "mod a;\n"), ("a/mod.rs", "mod serve_tests;\nmod owner;\n"),
                           ("a/serve_tests.rs", "#[test]\nfn one() {}\n"),
                           ("a/owner.rs", "#[cfg(test)]\nmod tests {\n    #[test]\n    fn two() {}\n}\n")):
            (root / "crates/kestrike/src" / path).parent.mkdir(parents=True, exist_ok=True)
            (root / "crates/kestrike/src" / path).write_text(text)
        for name, record in (self.PLANT_STORE if store is None else store).items():
            (root / "verification/plants" / name).mkdir(parents=True)
            (root / "verification/plants" / name / "plant.json").write_text(json.dumps(record))
            (root / "verification/plants" / name / "plant.patch").write_text("changed\n")
        self.plants_git(root, "init", "--quiet", "--initial-branch=base")
        return root, self.plants_commit(root, "the store")

    def plants_git(self, root, *args):
        env = {name: value for name, value in self.env.items() if not name.startswith("GIT_")}
        done = subprocess.run(["git", "-c", "user.name=lane", "-c", "user.email=lane@invalid", "-c", "commit.gpgsign=false",
                               *args], cwd=root, env=env, capture_output=True, text=True, timeout=60, check=False)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout.strip()

    def plants_commit(self, root, message):
        self.plants_git(root, "add", "--all")
        self.plants_git(root, "commit", "--quiet", "--allow-empty", "-m", message)
        return self.plants_git(root, "rev-parse", "HEAD")

    def plants_score(self, head, store=None, selected=None):
        """The score a run of the runner over `selected`, by default the whole of `store`, writes at `head` when
        the first plant is caught and each other is missed with the cause its record declares."""
        store = self.PLANT_STORE if store is None else store
        names = sorted(store) if selected is None else list(selected)
        records = [dict(id=name, proof_exits={"head": 0, "plant": 1},
                        **(dict(result="caught", reason="a confirmed violation in upload") if number == 0 else
                           dict(result="missed", reason="no expected profile; no sweep ran",
                                miss_cause=store[name]["miss_cause"])))
                   for number, name in enumerate(names)]
        return {"commit": head, "sentence": f"1 of {len(names)} plants at commit {head}", "plants": records,
                "settings": {"campaign_sha256": "ab" * 32, "plants": selected}}

    def plants_lane(self, root, score, code=0, ids=(), cut=False, build_exit=0, sleep=0, again=None, rebuilt=None,
                    stop=None, **settings):
        """Run `rust-lane.sh plants ID...` in `root` with a runner that writes `score` as the checkout's score,
        or none for None, and exits `code`, behind a Cargo whose build of `campaign` exits `build_exit`; `settings`
        join the lane's environment, and one that is None leaves its variable unset. With `cut`, the runner's deadline is one second. `again` names the
        directory of an earlier run, whose evidence this run then writes into. The runner writes the text of the
        `campaign` it was handed into `campaign-ran` beside its arguments; with `rebuilt`, it first writes that
        text over `debug/campaign` of the lane's target cache, as a second lane's build there does. `stop` names
        a signal the lane gets once its runner has read the `campaign` it was handed. Return the
        step, its evidence directory, the runner's arguments with the toolchain it ran under, or None where it
        did not start, and the Cargo calls."""
        run_dir = Path(tempfile.mkdtemp(dir=self.dir)) if again is None else again
        evidence, argv, calls = run_dir / "evidence", run_dir / "argv.json", run_dir / "cargo-calls"
        lane = (root / "scripts/rust-lane.sh").read_text()
        if cut:
            self.assertIn('deadline "${PLANTS_RUN_MINUTES}m"', lane)
            lane = lane.replace('deadline "${PLANTS_RUN_MINUTES}m"', "deadline 1")
        (root / "scripts/rust-lane.sh").write_text(lane)
        # The lane starts the runner through the launcher, so the stand-in is a launcher that takes the tool's
        # name and hands the runner's stand-in the arguments behind it.
        (root / "scripts/tool.sh").write_text('#!/usr/bin/env bash\n[ "$1" = plant-runner ] || exit 64\nshift\n'
                                              f'exec python3 {shlex.quote(str(run_dir / "plant-runner.py"))} "$@"\n')
        (run_dir / "plant-runner.py").write_text(self.PLANT_RUNNER_STUB)
        (run_dir / "plan.json").write_text(json.dumps({"score": score, "exit": code, "sleep": sleep, "rebuilt": rebuilt}))
        bin_dir = run_dir / "bin"
        bin_dir.mkdir(exist_ok=True)
        (bin_dir / "cargo").write_text(textwrap.dedent(f"""\
            #!/usr/bin/env bash
            echo "$* | target=$CARGO_TARGET_DIR" >> {shlex.quote(str(calls))}
            mkdir -p "$CARGO_TARGET_DIR/debug"
            printf '#!/bin/sh\\n' > "$CARGO_TARGET_DIR/debug/campaign"
            exit {build_exit}
            """))
        (bin_dir / "nproc").write_text("#!/usr/bin/env bash\necho 64\n")
        for stub in bin_dir.iterdir():
            stub.chmod(0o755)
        ambient = {name: value for name, value in self.env.items()
                   if not name.startswith(("GIT_", "PLANTS_")) and name != "RUSTUP_TOOLCHAIN"}
        env = dict(ambient, PATH=f"{bin_dir}:{self.env['PATH']}", HOME=str(run_dir / "home"), EVIDENCE=str(evidence),
                   GITHUB_STEP_SUMMARY=str(run_dir / "summary.md"), STUB_PLAN=str(run_dir / "plan.json"),
                   STUB_ARGV=str(argv))
        env.update(settings)
        env = {name: value for name, value in env.items() if value is not None}
        command = ["bash", "scripts/rust-lane.sh", "plants", *ids]
        if stop is None:
            step = subprocess.run(command, cwd=root, env=env,
                                  capture_output=True, text=True, errors="replace", timeout=120, check=False)
        else:
            lane = subprocess.Popen(command, cwd=root, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                    text=True, errors="replace", start_new_session=True)
            limit = time.monotonic() + HANG
            while not (run_dir / "campaign-ran").exists() and lane.poll() is None and time.monotonic() < limit:
                time.sleep(0.01)
            lane.send_signal(stop)
            try:
                output = lane.communicate(timeout=120)
            finally:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(lane.pid, signal.SIGKILL)
            step = subprocess.CompletedProcess(command, lane.returncode, *output)
        return (step, evidence, json.loads(argv.read_text()) if argv.exists() else None,
                calls.read_text() if calls.exists() else "")

    def test_the_plants_lane_runs_the_store_with_the_head_s_campaign_and_credits_its_score(self):
        """The lane builds `campaign` under the pinned stable in its own target cache, hands the runner that
        binary, one worker a processor up to 28, and the store whole, and credits the score the runner wrote at
        the checkout's HEAD: the evidence holds that score and the runner's exit, and the summary one line a
        plant."""
        root, head = self.plants_root()
        score = self.plants_score(head)
        step, evidence, (argv, toolchain), calls = self.plants_lane(root, score)
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        build = matched(r"^\+1\.99\.0 build --locked -p campaign-supervisor --bin campaign \| target=(.+-plants)$", calls, re.MULTILINE)
        self.assertTrue(build.group(1).startswith(str(evidence.parent / "home" / ".cache" / "kestrike-target")), calls)
        self.assertEqual((argv[0], Path(argv[1]).name, argv[2:]), ("--campaign", "campaign", ["--workers", "28"]))
        self.assertEqual((evidence.parent / "campaign-ran").read_text(), Path(build.group(1), "debug/campaign").read_text())
        self.assertEqual(toolchain, "1.99.0")
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        self.assertEqual(json.loads((evidence / "score.json").read_text()), score)
        self.assertEqual((evidence / "runner.txt").read_text(), f"1 of 2 plants at commit {head}\n")
        self.assertIn("- plant runner: 28 workers, deadline 210 minutes\n", (evidence / "pins.txt").read_text())
        self.assertFalse((evidence / "failure.txt").exists())
        self.assertEqual((evidence.parent / "summary.md").read_text(), "".join(f"{line}\n" for line in (
            "- this lane credits no obligation record; a miss is one sample of one archive's seeds, and its cause is the store's own",
            "### Plants: credited, 1 of 2 caught, 1 missed with their declared cause (runner exit 0)",
            f"- 1 of 2 plants at commit {head}; selected: the whole store; 28 workers; campaign sha256 {'ab' * 32}",
            "- `r01-caught`: caught (a confirmed violation in upload); proof exits {'head': 0, 'plant': 1}",
            "- `r02-missed`: missed (no expected profile; no sweep ran); proof exits {'head': 0, 'plant': 1}; "
            "declared cause `environment`")))

    def test_the_plants_lane_hands_the_runner_a_copy_of_the_campaign_it_built_in_a_directory_of_the_run_s_own(self):
        """The target cache is one a user and a host for every plants lane, so a second lane's build replaces
        `debug/campaign` there while the first lane's runner is at work. The lane hands its runner a copy of the
        binary it built, in a directory it makes for the run: under RUNNER_TEMP, under TMPDIR where no
        RUNNER_TEMP is set, and under `/tmp` where neither is. A build that replaces the cache's binary behind
        the copy leaves the runner the text this lane built, and the lane removes the directory behind the runner,
        whether the run is credited, red or stopped at the runner's deadline."""
        for name, place, code, cut in (("a credited run under RUNNER_TEMP", "RUNNER_TEMP", 0, False),
                                       ("a red run under TMPDIR", "TMPDIR", 3, False),
                                       ("a run stopped at its deadline under /tmp", None, 0, True)):
            with self.subTest(case=name):
                root, head = self.plants_root()
                run_dir = Path(tempfile.mkdtemp(dir=self.dir))
                places = dict(RUNNER_TEMP=None, TMPDIR=None)
                if place is not None:
                    (run_dir / place).mkdir()
                    places[place] = str(run_dir / place)
                step, evidence, (argv, _), calls = self.plants_lane(
                    root, self.plants_score(head), code=code, cut=cut, sleep=5 if cut else 0, again=run_dir,
                    rebuilt="another head's build\n", **places)
                self.assertEqual(step.returncode, 1 if code or cut else 0, step.stdout + step.stderr)
                cache = Path(matched(r" \| target=(.+-plants)$", calls, re.MULTILINE).group(1))
                self.assertEqual((run_dir / "campaign-ran").read_text(), "#!/bin/sh\n")
                self.assertEqual((cache / "debug/campaign").read_text(), "another head's build\n")
                handed = Path(argv[1])
                self.assertEqual((argv[0], handed.name), ("--campaign", "campaign"))
                self.assertEqual(handed.parent.parent, Path("/tmp") if place is None else run_dir / place)
                self.assertRegex(handed.parent.name, r"^plants\.\w{6}$")
                self.assertFalse(handed.parent.exists())

    def test_the_plants_lane_leaves_no_copy_of_the_campaign_behind_a_stop(self):
        """A stop of the lane ends it in its stop handler, at 143, and never reaches the line behind the runner. A
        lane that gets TERM while its runner is at work on the copy it was handed leaves the interrupted exit
        record and no directory of the run: the copy is gone with it."""
        root, head = self.plants_root()
        run_dir = Path(tempfile.mkdtemp(dir=self.dir))
        (run_dir / "tmp").mkdir()
        step, evidence, (argv, _), _ = self.plants_lane(
            root, self.plants_score(head), sleep=HANG, again=run_dir, stop=signal.SIGTERM, RUNNER_TEMP=None,
            TMPDIR=str(run_dir / "tmp"))
        self.assertEqual(step.returncode, 143, step.stdout + step.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "143\n")
        self.assertEqual((run_dir / "campaign-ran").read_text(), "#!/bin/sh\n")
        handed = Path(argv[1])
        self.assertEqual(handed.parent.parent, run_dir / "tmp")
        self.assertFalse(handed.parent.exists())

    def test_the_plants_lane_leaves_no_directory_of_the_run_behind_a_copy_that_fails(self):
        """A `cp` that fails behind `mktemp`, as on a temporary place that is full, ends the lane ahead of its
        runner. The lane removes the run's directory first, so the part of the binary that `cp` wrote goes with
        it, and the lane's failure names the copy."""
        root, head = self.plants_root()
        run_dir = Path(tempfile.mkdtemp(dir=self.dir))
        (run_dir / "tmp").mkdir()
        (run_dir / "full").mkdir()
        (run_dir / "full" / "cp").write_text("#!/bin/sh\nprintf 'a part' > \"$2\"\nexit 1\n")
        (run_dir / "full" / "cp").chmod(0o755)
        step, evidence, argv, _ = self.plants_lane(
            root, self.plants_score(head), again=run_dir, RUNNER_TEMP=None, TMPDIR=str(run_dir / "tmp"),
            PATH=f"{run_dir / 'full'}:{run_dir / 'bin'}:{self.env['PATH']}")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertIsNone(argv)
        self.assertEqual(list((run_dir / "tmp").glob("plants.*")), [])
        self.assertRegex((evidence / "failure.txt").read_text(),
                         rf"^the copy of `campaign` into {re.escape(str(run_dir / 'tmp'))}/plants\.\w{{6}} failed\n$")

    def test_the_plants_lane_passes_its_settings_and_the_named_plants_to_the_runner(self):
        """PLANTS_WORKERS replaces the lane's worker count, PLANTS_WORK names the runner's work directory, and
        each plant named to the lane is selected by `--plant=ID`; the lane then credits a score of those plants
        alone, and refuses the whole store's score for them."""
        root, head = self.plants_root()
        ids = ("r02-missed",)
        step, evidence, (argv, _), _ = self.plants_lane(root, self.plants_score(head, selected=ids), ids=ids,
                                                        PLANTS_WORKERS="5", PLANTS_WORK="/work/run")
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertEqual(argv[2:], ["--workers", "5", "--work", "/work/run", "--plant=r02-missed"])
        self.assertIn("; selected: r02-missed; 5 workers; ", (evidence.parent / "summary.md").read_text())
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head), ids=ids)
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "failure.txt").read_text(), "the plant score is not credited: the score holds the "
                         "plants r01-caught, r02-missed, and the run selected r02-missed\n")

    def test_the_plants_lane_takes_a_plant_named_twice_as_one_selected_plant(self):
        """The runner writes one record a plant, however often `--plant` names it, so the lane reads its
        selection as a set: a run that names one plant twice is credited on the score of that one plant, and its
        summary names the plant once. A plant named twice stands for no other: the same selection refuses the
        whole store's score, and a selection of two plants with one doubled refuses the score of one."""
        root, head = self.plants_root()
        twice = ("r02-missed", "r02-missed")
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head, selected=twice[:1]), ids=twice)
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertIn("; selected: r02-missed; 28 workers; ", (evidence.parent / "summary.md").read_text())
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head), ids=twice)
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "failure.txt").read_text(), "the plant score is not credited: the score holds the "
                         "plants r01-caught, r02-missed, and the run selected r02-missed\n")
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head, selected=twice[:1]), ids=("r01-caught", *twice))
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "failure.txt").read_text(), "the plant score is not credited: the score holds the "
                         "plants r02-missed, and the run selected r01-caught, r02-missed\n")

    def test_the_plants_lane_selects_a_plant_whose_name_opens_with_a_dash(self):
        """A plant's name that opens with `-` reaches the runner as the value of `--plant`, in one word with the
        option, so the runner's parser reads it as no option of its own."""
        odd = "-odd"
        store = dict(self.PLANT_STORE, **{odd: dict(self.PLANT_STORE["r02-missed"], id=odd)})
        root, head = self.plants_root(store)
        step, evidence, (argv, _), _ = self.plants_lane(root, self.plants_score(head, store, selected=(odd,)), ids=(odd,))
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertEqual(argv[4:], ["--plant=-odd"])
        self.assertIn("; selected: -odd; 28 workers; ", (evidence.parent / "summary.md").read_text())

    def test_the_plants_lane_credits_a_score_where_its_evidence_is_the_score_s_directory(self):
        """Where `EVIDENCE` names the checkout's `target/plants`, here through a link, the score the runner
        wrote is the evidence's score already: the lane copies nothing onto itself and credits the run."""
        root, head = self.plants_root()
        run_dir = Path(tempfile.mkdtemp(dir=self.dir))
        (root / "target/plants").mkdir(parents=True)
        (run_dir / "evidence").symlink_to(root / "target/plants")
        score = self.plants_score(head)
        step, evidence, _, _ = self.plants_lane(root, score, again=run_dir)
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertEqual(json.loads((root / "target/plants/score.json").read_text()), score)
        self.assertFalse((evidence / "failure.txt").exists())

    def test_the_plants_lane_is_red_on_each_score_it_does_not_credit(self):
        """Each clause of the lane's judgment refuses a score that breaks it alone: the commit, the set of
        plants, a proof's two exits, a miss's cause against the store's record, a result that is neither a catch
        nor a miss, and the runner's exit."""
        bare = dict(self.PLANT_STORE, **{"r02-missed": dict(self.PLANT_STORE["r02-missed"], miss_cause=None)})

        def plant(number, **members):
            def change(score):
                score["plants"][number].update(members)
            return change

        for name, store, change, code, reason in (
                ("another commit", None, lambda score: score.update(commit="0" * 40), 0,
                 "the score names the commit {zero}, and the checkout's HEAD is {head}"),
                ("a plant the score lacks", None, lambda score: score["plants"].pop(), 0,
                 "the score holds the plants r01-caught, and the run selected r01-caught, r02-missed"),
                ("no plant", None, lambda score: score["plants"].clear(), 0,
                 "the score holds the plants none, and the run selected r01-caught, r02-missed"),
                ("a proof that passes on its plant", None, plant(1, proof_exits={"head": 0, "plant": 0}), 0,
                 "r02-missed: the proof's exits are {{'head': 0, 'plant': 0}}, not 0 on the head and 1 on the plant"),
                ("a miss with another cause than its record's", None,
                 plant(1, miss_cause={"cause": "workload", "evidence": "no profile runs the file"}), 0,
                 "r02-missed: the miss carries the cause {{'cause': 'workload', 'evidence': 'no profile runs the file'}}, "
                 "and the plant's record declares {{'cause': 'environment', 'evidence': 'no profile runs the file'}}"),
                ("a miss whose record declares no cause", bare, lambda score: None, 0,
                 "r02-missed: the miss carries the cause None, and the plant's record declares None"),
                ("a plant with no verdict", None, plant(0, result="no verdict", reason="the sweep exited 2"), 0,
                 "r01-caught: no verdict (the sweep exited 2)"),
                ("a runner that exits 3", None, lambda score: None, 3, "the plant runner exited 3"),
                ("a runner that exits 1", None, lambda score: None, 1, "the plant runner exited 1")):
            with self.subTest(case=name):
                root, head = self.plants_root(store)
                score = self.plants_score(head, store)
                change(score)
                step, evidence, _, _ = self.plants_lane(root, score, code=code)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertEqual((evidence / "failure.txt").read_text(),
                                 f"the plant score is not credited: {reason.format(zero='0' * 40, head=head)}\n")
                self.assertEqual((evidence / "exit.txt").read_text(), f"{code}\n")
                self.assertIn(f"### Plants: red (runner exit {code})\n", (evidence.parent / "summary.md").read_text())

    def test_the_plants_lane_is_red_on_a_score_its_judge_cannot_read(self):
        """A score that lacks a member the judgment reads, or holds another kind there, credits nothing: the
        lane is red and says that its judge read no score it could judge, though the runner exited 0."""
        root, head = self.plants_root()
        whole = self.plants_score(head)
        for name, score in (("no plant list", {name: value for name, value in whole.items() if name != "plants"}),
                            ("a plant without its proof's exits",
                             dict(whole, plants=[{"id": "r01-caught", "result": "caught", "reason": "a violation"},
                                                 whole["plants"][1]])),
                            ("a plant list that holds no record", dict(whole, plants="none"))):
            with self.subTest(case=name):
                step, evidence, _, _ = self.plants_lane(root, score)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertEqual((evidence / "failure.txt").read_text(), "the plant score is not credited: the judge read "
                                 "no score it could judge; see score.json\n")
                self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
                self.assertNotIn("### Plants", (evidence.parent / "summary.md").read_text())

    def test_the_plants_lane_judges_no_score_of_an_earlier_run(self):
        """A run whose runner writes no score is red on the runner's exit, whatever score an earlier run left in
        the checkout and in the evidence: the lane removes both before the runner starts."""
        for code in (0, 2, 4):
            with self.subTest(code=code):
                root, head = self.plants_root()
                earlier = self.plants_score(head)
                step, evidence, _, _ = self.plants_lane(root, earlier)
                self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
                self.assertTrue((root / "target/plants/score.json").exists())
                step, evidence, _, _ = self.plants_lane(root, None, code=code, again=evidence.parent)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertEqual((evidence / "failure.txt").read_text(),
                                 f"the plant runner exited {code} and wrote no score; see runner-err.txt\n")
                self.assertFalse((evidence / "score.json").exists())
                self.assertFalse((root / "target/plants/score.json").exists())

    def test_the_plants_lane_keeps_no_evidence_of_an_earlier_run_beside_a_build_that_fails(self):
        """A run whose `campaign` does not build, in the evidence directory of an earlier credited run, leaves
        none of that run's score, exit and runner output beside its failure: the lane removes them ahead of the
        build."""
        root, head = self.plants_root()
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head))
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        for name in ("score.json", "exit.txt", "runner.txt", "runner-err.txt"):
            self.assertTrue((evidence / name).exists(), name)
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head), build_exit=101, again=evidence.parent)
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "failure.txt").read_text(), "campaign failed; see campaign.txt in the evidence\n")
        self.assertEqual(sorted(path.name for path in evidence.iterdir()), ["campaign.txt", "failure.txt", "pins.txt"])
        self.assertFalse((root / "target/plants/score.json").exists())

    def test_the_plants_lane_keeps_no_summary_of_an_earlier_run_where_the_summary_is_the_evidence_s_own(self):
        """With no GITHUB_STEP_SUMMARY, as in a run by hand, the summary is `summary.md` of the evidence
        directory, and a run that fails there stands under no heading of an earlier credited run: the lane
        removes that summary ahead of its first line. A summary a job names keeps its earlier lines."""
        root, head = self.plants_root()
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head), GITHUB_STEP_SUMMARY=None)
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertIn("### Plants: credited, ", (evidence / "summary.md").read_text())
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head), build_exit=101, again=evidence.parent,
                                                GITHUB_STEP_SUMMARY=None)
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "summary.md").read_text(), "".join(f"{line}\n" for line in (
            "- this lane credits no obligation record; a miss is one sample of one archive's seeds, and its cause is the store's own",
            "- red: campaign failed; see campaign.txt in the evidence")))
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head))
        named = (evidence.parent / "summary.md").read_text()
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head), again=evidence.parent)
        self.assertEqual((evidence.parent / "summary.md").read_text(), named + named)

    def test_the_plants_lane_fails_at_the_runner_s_deadline_and_on_a_campaign_that_does_not_build(self):
        """A runner still at work at its deadline is stopped and the lane is red with exit 124 on record, though
        the runner would have written a score the lane credits; a `campaign` that does not build fails the lane
        before the runner starts."""
        root, head = self.plants_root()
        step, evidence, _, _ = self.plants_lane(root, self.plants_score(head), cut=True, sleep=5)
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "124\n")
        self.assertEqual((evidence / "failure.txt").read_text(),
                         "the plant runner reached its 210-minute deadline; see runner-err.txt\n")
        root, head = self.plants_root()
        step, evidence, argv, _ = self.plants_lane(root, self.plants_score(head), build_exit=101)
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "failure.txt").read_text(), "campaign failed; see campaign.txt in the evidence\n")
        self.assertIsNone(argv)

    def test_the_plants_lane_removes_no_score_behind_a_linked_score_directory(self):
        """A `target` or `target/plants` of the checkout that is a link fails the lane before it removes a score
        and before the build and the runner start: the score behind the link stays as it was, also where
        `EVIDENCE` names the checkout's `target/plants`, whose score is then the evidence's own."""
        for link in ("target/plants", "target"):
            for evidence_is in ("a directory of its own", "the score's directory"):
                with self.subTest(link=link, evidence=evidence_is):
                    root, head = self.plants_root()
                    outside = Path(tempfile.mkdtemp(dir=self.dir))
                    kept = outside / "plants" / "score.json" if link == "target" else outside / "score.json"
                    kept.parent.mkdir(parents=True, exist_ok=True)
                    kept.write_text("kept\n")
                    (root / link).parent.mkdir(parents=True, exist_ok=True)
                    (root / link).symlink_to(outside)
                    named = {} if evidence_is == "a directory of its own" else dict(EVIDENCE=str(root / "target/plants"))
                    step, evidence, argv, calls = self.plants_lane(root, self.plants_score(head), **named)
                    self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                    self.assertEqual((Path(named.get("EVIDENCE", evidence)) / "failure.txt").read_text(),
                                     f"{link} is a link; the score's directory must be a directory of the checkout\n")
                    self.assertEqual(kept.read_text() if kept.exists() else None, "kept\n")
                    self.assertIsNone(argv)
                    self.assertEqual(calls, "")

    def test_the_plants_lane_keeps_no_evidence_of_an_earlier_run_beside_a_link_it_refuses(self):
        """A run that fails at a linked `target` or `target/plants`, in the evidence directory of an earlier
        credited run, leaves none of that run's files beside its failure: the lane removes an earlier run's
        evidence ahead of the link guard, and the score behind the link stays as it was."""
        for link in ("target/plants", "target"):
            with self.subTest(link=link):
                root, head = self.plants_root()
                step, evidence, _, _ = self.plants_lane(root, self.plants_score(head))
                self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
                self.assertEqual(sorted(path.name for path in evidence.iterdir()),
                                 ["campaign.txt", "exit.txt", "pins.txt", "runner-err.txt", "runner.txt", "score.json"])
                outside = Path(tempfile.mkdtemp(dir=self.dir))
                kept = outside / "plants" / "score.json" if link == "target" else outside / "score.json"
                kept.parent.mkdir(parents=True, exist_ok=True)
                kept.write_text("kept\n")
                shutil.rmtree(root / link)
                (root / link).symlink_to(outside)
                (evidence.parent / "argv.json").unlink()
                step, evidence, argv, _ = self.plants_lane(root, self.plants_score(head), again=evidence.parent)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertEqual(sorted(path.name for path in evidence.iterdir()), ["failure.txt"])
                self.assertEqual((evidence / "failure.txt").read_text(),
                                 f"{link} is a link; the score's directory must be a directory of the checkout\n")
                self.assertEqual(kept.read_text() if kept.exists() else None, "kept\n")
                self.assertIsNone(argv)

    def plants_due(self, root, *base):
        """Run `rust-lane.sh plants-due BASE...` in `root` with no `STABLE` in the environment: the selection
        rule reads Git and the store alone and runs where no toolchain is pinned."""
        env = {name: value for name, value in self.env.items() if not name.startswith("GIT_") and name != "STABLE"}
        return subprocess.run(["bash", "scripts/rust-lane.sh", "plants-due", *base], cwd=root,
                              env=dict(env, EVIDENCE=str(root.parent / "evidence")),
                              capture_output=True, text=True, timeout=60, check=False)

    def test_the_plants_lane_is_due_for_the_plants_a_change_reaches(self):
        """`plants-due BASE` reads the change from BASE's merge base with HEAD: a file of the runner or of its
        self-tests, the lock at the checkout's top and no lock below it, or a file the checkout holds in the store
        outside a plant's directory, makes the whole store due,
        and so does a file removed from a plant's directory that the checkout still holds without its record;
        a file of a plant's directory, one its record names or the file that holds its proof makes that plant due,
        under the name it had as under the name it has; a removed plant's files and every other path make nothing
        due. The last line is the lane command that covers the change."""
        runner = ("crates/kestrike-tools/src/plants/proof.rs", "crates/kestrike-tools/src/plants_tests.rs",
                  "crates/kestrike-tools/src/tools/plant_runner/mod.rs",
                  "crates/kestrike-tools/tests/plant_runner/proofs.rs", "scripts/reproduce-test.py",
                  "scripts/select-tests.py")
        not_due = ("not due: {base}...HEAD changes no plant, no file a plant names, no file of the runner or its "
                   "self-tests, and not Cargo.lock")
        whole, named = "run: bash scripts/rust-lane.sh plants", "run: bash scripts/rust-lane.sh plants {}"
        for name, paths, removed, lines in (
                ("the runner, the scripts it loads and its self-tests", runner, (),
                 [*(f"due, the whole store: {path}" for path in runner), whole]),
                ("the lock the runner puts into each tree it builds in", ("Cargo.lock",), (),
                 ["due, the whole store: Cargo.lock", whole]),
                ("a plant's own file", ("verification/plants/r02-missed/plant.patch",), (),
                 ["due, plant r02-missed: verification/plants/r02-missed/plant.patch", named.format("r02-missed")]),
                ("a file one plant names", ("crates/a/src/owner.rs",), (),
                 ["due, plant r02-missed: crates/a/src/owner.rs", named.format("r02-missed")]),
                ("a file two plants name, beside a plant's own", ("crates/a/src/serve.rs", "verification/plants/r01-caught/note"), (),
                 ["due, plant r01-caught: crates/a/src/serve.rs, verification/plants/r01-caught/note",
                  "due, plant r02-missed: crates/a/src/serve.rs", named.format("r01-caught r02-missed")]),
                ("a file of the store outside every plant", ("verification/plants/README.md",), (),
                 ["due, the whole store: verification/plants/README.md", whole]),
                ("the whole store beside a plant", ("crates/kestrike-tools/src/plants/run.rs", "crates/a/src/owner.rs"), (),
                 ["due, the whole store: crates/kestrike-tools/src/plants/run.rs",
                  "due, plant r02-missed: crates/a/src/owner.rs", whole]),
                ("a file of the tools crate beside the runner's directories",
                 ("crates/kestrike-tools/src/plants.rs", "crates/kestrike-tools/src/red_green/record.rs",
                  "crates/kestrike-tools/src/tools/plant_runner.rs", "crates/kestrike-tools/src/text.rs"), (),
                 [not_due.format(base="base")]),
                ("a proof's own test file", ("crates/kestrike/src/a/serve_tests.rs",), (),
                 ["due, plant r01-caught: crates/kestrike/src/a/serve_tests.rs", named.format("r01-caught")]),
                ("a proof inline in its module's file", ("crates/kestrike/src/a/owner.rs",), (),
                 ["due, plant r02-missed: crates/kestrike/src/a/owner.rs", named.format("r02-missed")]),
                ("the file that declares the modules of two proofs and holds neither",
                 ("crates/kestrike/src/a/mod.rs",), (), [not_due.format(base="base")]),
                ("a file beside a proof's module that is no file of its path", ("crates/kestrike/src/a/owner_tests.rs",), (),
                 [not_due.format(base="base")]),
                ("a plant's record that is no JSON", ("verification/plants/r02-missed/plant.json",), (),
                 ["due, the whole store: verification/plants/r02-missed/plant.json", whole]),
                ("a removed plant", (), ("verification/plants/r02-missed",), [not_due.format(base="base")]),
                ("a plant's record removed beside its patch", (), ("verification/plants/r02-missed/plant.json",),
                 ["due, the whole store: verification/plants/r02-missed/plant.json", whole]),
                ("a plant's file moved out of the store", ("docs/plant.patch",), ("verification/plants/r02-missed/plant.patch",),
                 ["due, plant r02-missed: verification/plants/r02-missed/plant.patch", named.format("r02-missed")]),
                ("a file no plant names", ("crates/a/src/other.rs", "scripts/hit-gate.py", "docs/notes/r01-caught/note.md",
                                           "crates/a/Cargo.lock"), (),
                 [not_due.format(base="base")])):
            with self.subTest(case=name):
                root, _ = self.plants_root()
                self.plants_git(root, "checkout", "--quiet", "-b", "change")
                for path in paths:
                    (root / path).parent.mkdir(parents=True, exist_ok=True)
                    with (root / path).open("a") as changed:
                        changed.write("changed\n")
                for path in removed:
                    shutil.rmtree(root / path) if (root / path).is_dir() else (root / path).unlink()
                self.plants_commit(root, "the change")
                step = self.plants_due(root, "base")
                self.assertEqual((step.returncode, step.stdout.splitlines()), (0, lines), step.stderr)

    def test_plants_due_takes_the_whole_store_for_a_changed_path_of_fewer_than_four_parts_under_it(self):
        """A plant's files lie four parts deep, as `verification/plants/ID/plant.json`, so a changed path of fewer
        parts under the store is the store's own or one directly under it and belongs to no plant. It makes the
        whole store due, held by the checkout or removed: the store replaced by a file, whose removed plants
        make nothing due beside it, a file removed from directly under the store, and a file there that a plant's
        directory replaces, whose own files make that plant due beside the store."""
        store, whole = "verification/plants", "run: bash scripts/rust-lane.sh plants"
        record = json.dumps(dict(self.PLANT_STORE["r02-missed"], id="r03-new"))
        for name, held, removed, written, lines in (
                ("the store replaced by a file", {}, store, {store: "no directory\n"},
                 [f"due, the whole store: {store}", whole]),
                ("a file removed from directly under the store", {f"{store}/README.md": "the store\n"},
                 f"{store}/README.md", {}, [f"due, the whole store: {store}/README.md", whole]),
                ("a file directly under the store that a plant's directory replaces", {f"{store}/r03-new": "a note\n"},
                 f"{store}/r03-new", {f"{store}/r03-new/plant.json": record, f"{store}/r03-new/plant.patch": "changed\n"},
                 [f"due, the whole store: {store}/r03-new",
                  f"due, plant r03-new: {store}/r03-new/plant.json, {store}/r03-new/plant.patch", whole])):
            with self.subTest(case=name):
                root, _ = self.plants_root()
                for path, text in held.items():
                    (root / path).write_text(text)
                self.plants_commit(root, "the base holds the path")
                self.plants_git(root, "checkout", "--quiet", "-b", "change")
                shutil.rmtree(root / removed) if (root / removed).is_dir() else (root / removed).unlink()
                for path, text in written.items():
                    (root / path).parent.mkdir(parents=True, exist_ok=True)
                    (root / path).write_text(text)
                self.plants_commit(root, "the change")
                step = self.plants_due(root, "base")
                self.assertEqual((step.returncode, step.stdout.splitlines()), (0, lines), step.stderr)

    def test_plants_due_reads_the_change_from_the_merge_base_and_takes_origin_main_by_default(self):
        """A change that BASE made behind the branch point is no change of HEAD's, the base without an argument
        is `origin/main`, and a base that names no commit is refused with exit 2 and no verdict."""
        root, _ = self.plants_root()
        self.plants_git(root, "checkout", "--quiet", "-b", "change")
        (root / "crates/a/src").mkdir(parents=True)
        (root / "crates/a/src/owner.rs").write_text("changed\n")
        self.plants_commit(root, "the change")
        self.plants_git(root, "checkout", "--quiet", "base")
        (root / "crates/kestrike-tools/src/plants").mkdir(parents=True)
        (root / "crates/kestrike-tools/src/plants/run.rs").write_text("changed\n")
        self.plants_commit(root, "the base moves on")
        self.plants_git(root, "checkout", "--quiet", "change")
        due = ["due, plant r02-missed: crates/a/src/owner.rs", "run: bash scripts/rust-lane.sh plants r02-missed"]
        step = self.plants_due(root, "base")
        self.assertEqual((step.returncode, step.stdout.splitlines()), (0, due), step.stderr)
        self.plants_git(root, "update-ref", "refs/remotes/origin/main", "change")
        step = self.plants_due(root)
        self.assertEqual((step.returncode, step.stdout), (0, "not due: origin/main...HEAD changes no plant, no file a plant "
                                                          "names, no file of the runner or its self-tests, and not Cargo.lock\n"),
                         step.stderr)
        step = self.plants_due(root, "absent")
        self.assertEqual((step.returncode, step.stdout, step.stderr), (2, "", "plants-due: absent names no commit\n"))

    def test_plants_due_follows_a_path_attribute_to_the_file_that_holds_a_proof(self):
        """The rule walks a proof's modules as the compiler does, through each declaration: a `#[path]` names the
        next module's file, under the name Git gives it where the value holds a `..` step and in either order
        with another attribute; a module below a `#[path]` file lies beside it or behind a `#[path]` of its own;
        a module without one lies in `<name>.rs` or `<name>/mod.rs`. A change to the file that holds the test
        makes the plant due, and a change to a file that only declares the next module does not."""
        base = self.PLANT_STORE["r02-missed"]
        store = dict(self.PLANT_STORE, **{name: dict(base, id=name, files=[f"crates/a/src/{name}.rs"], proof=proof)
                                          for name, proof in (("p-path", "a::tenure::tests::two"),
                                                              ("p-up", "a::rollout::tests::rules::three"),
                                                              ("p-twice", "a::checkpoint::tests::saturation::four"),
                                                              ("p-mod", "a::deep::tests::five"))})
        root, _ = self.plants_root(store)
        source = root / "crates/kestrike/src/a"
        for path, text in (
                ("mod.rs", "mod serve_tests;\nmod owner;\nmod tenure;\nmod rollout;\nmod checkpoint;\nmod deep;\n"),
                ("tenure.rs", '#[cfg(test)]\n#[path = "tenure_tests.rs"]\npub(crate) mod tests;\n'),
                ("tenure_tests.rs", "#[test]\nfn two() {}\n"),
                ("rollout/mod.rs", '#[cfg(test)]\n#[path = "../rollout_tests/mod.rs"]\npub(crate) mod tests;\n'),
                ("rollout_tests/mod.rs", "mod rules;\n"),
                ("rollout_tests/rules.rs", "#[test]\nfn three() {}\n"),
                ("checkpoint.rs", '#[path = "checkpoint_tests.rs"]\n#[cfg(test)]\nmod tests;\n'),
                ("checkpoint_tests.rs", '#[path = "saturation_tests.rs"]\nmod saturation;\n'),
                ("saturation_tests.rs", "#[test]\nfn four() {}\n"),
                ("deep/mod.rs", "#[cfg(test)]\nmod tests {\n    #[test]\n    fn five() {}\n}\n")):
            (source / path).parent.mkdir(parents=True, exist_ok=True)
            (source / path).write_text(text)
        self.plants_commit(root, "the proofs")
        not_due = ["not due: base...HEAD changes no plant, no file a plant names, no file of the runner or its "
                   "self-tests, and not Cargo.lock"]
        for number, (path, plant) in enumerate((
                ("tenure.rs", None), ("tenure_tests.rs", "p-path"),
                ("rollout/mod.rs", None), ("rollout_tests/mod.rs", None), ("rollout_tests/rules.rs", "p-up"),
                ("checkpoint.rs", None), ("checkpoint_tests.rs", None), ("saturation_tests.rs", "p-twice"),
                ("deep/mod.rs", "p-mod"))):
            with self.subTest(path=path):
                self.plants_git(root, "checkout", "--quiet", "-b", f"change-{number}", "base")
                with (source / path).open("a") as changed:
                    changed.write("// changed\n")
                self.plants_commit(root, "the change")
                step = self.plants_due(root, "base")
                lines = not_due if plant is None else [
                    f"due, plant {plant}: crates/kestrike/src/a/{path}", f"run: bash scripts/rust-lane.sh plants {plant}"]
                self.assertEqual((step.returncode, step.stdout.splitlines()), (0, lines), step.stderr)

    def test_plants_due_takes_a_removed_proof_file_as_the_merge_base_held_it(self):
        """A change that removes the file a proof stood in makes its plant due, with the module's declaration
        removed too or left: the rule walks the proof's modules in the merge base's tree where the change
        removes a file of the library."""
        source = "crates/kestrike/src/a"
        due = [f"due, plant r01-caught: {source}/serve_tests.rs", "run: bash scripts/rust-lane.sh plants r01-caught"]
        for name, write in (("with its declaration", {"mod.rs": "mod owner;\n"}), ("beside its declaration", {})):
            with self.subTest(case=name):
                root, _ = self.plants_root()
                self.plants_git(root, "checkout", "--quiet", "-b", "change")
                for path, text in write.items():
                    (root / source / path).write_text(text)
                (root / source / "serve_tests.rs").unlink()
                self.plants_commit(root, "the change")
                step = self.plants_due(root, "base")
                self.assertEqual((step.returncode, step.stdout.splitlines()), (0, due), step.stderr)

    def test_plants_due_selects_a_plant_whose_proof_a_changed_declaration_moves_or_cuts_off(self):
        """A change that leaves a proof's file as it is and removes the declaration of its module, or points the
        declaration at another file, makes the plant due: the file the proof stands in differs between the merge
        base and the checkout."""
        source = "crates/kestrike/src/a"
        for name, declarations, now in (
                ("the declaration removed", "mod owner;\n", "none"),
                ("the declaration pointed at another file", '#[path = "owner.rs"]\nmod serve_tests;\nmod owner;\n',
                 f"{source}/owner.rs")):
            with self.subTest(case=name):
                root, _ = self.plants_root()
                self.plants_git(root, "checkout", "--quiet", "-b", "change")
                (root / source / "mod.rs").write_text(declarations)
                self.plants_commit(root, "the change")
                step = self.plants_due(root, "base")
                self.assertEqual((step.returncode, step.stdout.splitlines()), (0, [
                    f"due, plant r01-caught: the proof's file was {source}/serve_tests.rs and is {now}",
                    "run: bash scripts/rust-lane.sh plants r01-caught"]), step.stderr)

    def test_plants_due_quotes_each_plant_s_name_for_the_shell(self):
        """A plant's name that holds a space or a shell's own character stands quoted in the lane command the
        rule prints, so the command as printed selects that plant and runs nothing else."""
        odd = "r 13;touch x"
        store = dict(self.PLANT_STORE, **{odd: dict(self.PLANT_STORE["r02-missed"], id=odd, files=["crates/a/src/odd.rs"])})
        root, _ = self.plants_root(store)
        self.plants_git(root, "checkout", "--quiet", "-b", "change")
        for path in ("crates/a/src/odd.rs", "crates/a/src/owner.rs"):
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text("changed\n")
        self.plants_commit(root, "the change")
        step = self.plants_due(root, "base")
        self.assertEqual((step.returncode, step.stdout.splitlines()), (0, [
            f"due, plant {odd}: crates/a/src/odd.rs", "due, plant r02-missed: crates/a/src/owner.rs",
            "run: bash scripts/rust-lane.sh plants 'r 13;touch x' r02-missed"]), step.stderr)

    def test_the_workflow_s_plants_job_keeps_the_runner_s_logs_of_a_failed_run(self):
        """The runner's work directory lies in the runner's temporary directory, which is emptied when the job
        ends, and the runner's reasons name logs there. A failed run uploads those logs, under a name the gate's
        `evidence-*` download does not match: each `.out` and `.err` file where the runner writes one and the
        proofs' artifact directories, and no archive, sweep root, worktree or target directory."""
        job = workflow_jobs(WORKFLOW.read_text())["plants"]
        step = job.split("      - name: Plant runner logs\n", 1)[1].split("\n      - name: ", 1)[0]
        self.assertTrue(step.startswith("        if: failure()\n        uses: actions/upload-artifact@"), step)
        self.assertIn("          name: >-\n            plants-work-${{ github.run_id\n            }}-${{ github.run_attempt }}\n", step)
        self.assertIn("          if-no-files-found: ignore\n", step)
        work = "${{ runner.temp }}/plants-${{ github.run_id }}-${{ github.run_attempt }}"
        self.assertIn(f"          PLANTS_WORK: {work}\n", job)
        patterns = matched(r"(?m)^          path: \|\n((?:            .+\n)+)", step + "\n").group(1)
        patterns = [line.strip() for line in patterns.splitlines()]
        self.assertTrue(all(pattern.startswith(work + "/") for pattern in patterns), patterns)
        logs = ("proof/head-lib.out", "proof/head-lib.err", "proof/plant-r01.err", "proof/git.err",
                "proof/artifacts/head-lib/1-1-local/artifact.json", "proof/artifacts/plant-r01/1-1-local/attempt-1.err",
                "plants/r01/archive.err", "plants/r01/git.err", "plants/r01/sweep-1.out", "plants/r01/status-1.err",
                "plants/r01/confirm.err", "plants/r01/seeds/cluster/3-17/run.out", "plants/r01/seeds/cluster/3-17/run.err",
                "base/archive.err", "base/git.err")
        other = ("proof/target/debug/deps/kestrike", "proof/tree/Cargo.lock", "proof/scripts/reproduce-test.py",
                 "plants/r01/archive/image", "plants/r01/root/runs/1.err", "plants/r01/tree/crates/a.out",
                 "plants/r01/plant.patch", "plants/r01/seeds/cluster/3-17/manifest",
                 "plants/r01/seeds/cluster/3-17/artifacts/run.err", "base/archive/image", "base/tree/a.err")
        with tempfile.TemporaryDirectory() as place:
            for name in logs + other:
                (Path(place) / name).parent.mkdir(parents=True, exist_ok=True)
                (Path(place) / name).write_text("")
            kept = set()
            for pattern in patterns:
                for found in Path(place).glob(pattern[len(work) + 1:].rstrip("/")):
                    kept.update(path for path in ([found] if found.is_file() else found.rglob("*")) if path.is_file())
            self.assertEqual(sorted(str(path.relative_to(place)) for path in kept), sorted(logs))

    def test_the_usage_names_the_plants_lane_and_its_selection_rule(self):
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "unknown"], cwd=ROOT, env=self.env, capture_output=True, text=True, check=False)
        self.assertEqual(step.returncode, 2)
        self.assertIn("|barriers|plants [ID...]|plants-due [BASE]|tag-compare-x86-64|", step.stderr)

    def isa_lane(self, lane, cpuinfo, machine):
        """Run `rust-lane.sh LANE` for an architecture qualification lane from a copy of the lane that reads
        `cpuinfo`, under a `uname -m` reporting `machine`; `qualified` is stubbed to record that the host check
        passed, so the step's result is the host check's alone."""
        run = Path(tempfile.mkdtemp(dir=self.dir))
        root, evidence = run / "root", run / "evidence"
        (root / "scripts").mkdir(parents=True)
        (run / "cpuinfo").write_text(cpuinfo)
        lane_script = (ROOT / "scripts/rust-lane.sh").read_text().replace("/proc/cpuinfo", str(run / "cpuinfo"))
        lane_script = lane_script.replace('\ncase "${1:-}" in\n', '\nqualified() { echo "qualified $1" > "$EVIDENCE/qualified.txt"; }\ncase "${1:-}" in\n', 1)
        (root / "scripts/rust-lane.sh").write_text(lane_script)
        (root / "scripts/test-inventory.json").symlink_to(ROOT / "scripts/test-inventory.json")
        uname = self.dir / "bin" / "uname"
        uname.write_text(f'#!/usr/bin/env bash\n[ "$*" != -m ] || {{ echo {machine}; exit 0; }}\nexec {shutil.which("uname")} "$@"\n')
        uname.chmod(0o755)
        env = dict(self.env, EVIDENCE=str(evidence), GITHUB_STEP_SUMMARY=str(run / "summary.md"))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", lane], cwd=root, env=env,
                              capture_output=True, text=True, timeout=60, check=False)
        return step, evidence

    def test_an_isa_lane_refuses_another_architecture_or_a_missing_feature_before_building(self):
        """The lane runs its rows only on a host of its architecture whose every processor record reports every
        declared feature; any other host fails the lane, naming the missing features, so no row credits."""
        x86 = "flags\t\t: fpu sse4_2 pclmulqdq avx512f avx512bw vpclmulqdq\n"
        arm = "Features\t: fp asimd aes pmull sha1 sha2 sha3 crc32 atomics\n"
        cases = (
            ("isa-x86-64", f"processor\t: 0\n{x86}\nprocessor\t: 1\n{x86}", "x86_64", None),
            ("isa-aarch64", f"processor\t: 0\n{arm}", "aarch64", None),
            ("isa-x86-64", f"processor\t: 0\n{x86}", "aarch64", "isa-x86-64 qualifies x86_64 kernels; this host is aarch64"),
            ("isa-x86-64", f"processor\t: 0\n{x86.replace(' avx512bw', '')}", "x86_64", "lacks the isa-x86-64 features avx512bw;"),
            ("isa-x86-64", f"processor\t: 0\n{x86}\nprocessor\t: 1\n{x86.replace(' vpclmulqdq', '')}", "x86_64",
             "lacks the isa-x86-64 features vpclmulqdq;"),
            ("isa-aarch64", f"processor\t: 0\n{arm.replace(' sha1 sha2', '')}", "aarch64", "lacks the isa-aarch64 features sha1 sha2;"),
            ("isa-aarch64", f"processor\t: 0\n{arm.replace(' sha3', '')}", "aarch64", "lacks the isa-aarch64 features sha3;"),
            ("isa-aarch64", f"processor\t: 0\n{arm}\nprocessor\t: 1\n{arm.replace(' atomics', '')}", "aarch64",
             "lacks the isa-aarch64 features atomics;"),
            ("isa-aarch64", "processor\t: 0\n", "aarch64", "lacks the isa-aarch64 features asimd crc32 aes pmull sha1 sha2 sha3 atomics;"),
        )
        for lane, cpuinfo, machine, refusal in cases:
            with self.subTest(lane=lane, machine=machine, refusal=refusal):
                step, evidence = self.isa_lane(lane, cpuinfo, machine)
                if refusal is None:
                    self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
                    self.assertEqual((evidence / "qualified.txt").read_text(), f"qualified {lane}\n")
                else:
                    self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                    self.assertIn(refusal, (evidence / "failure.txt").read_text())
                    self.assertFalse((evidence / "qualified.txt").exists())

    def test_the_gate_aggregates_this_attempts_lane_evidence(self):
        gate = workflow_jobs(WORKFLOW.read_text())["rust-gate"]
        steps = gate.split("\n      - ")
        names = [step.split("\n", 1)[0] for step in steps[1:]]
        self.assertEqual(names, ["name: Fork pull requests run no lanes", "uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
                                 "name: Every selected Rust lane succeeded", "name: This attempt's lane evidence",
                                 "name: Every selected lane credited its declared domain",
                                 "name: The Verus trust inventory matches its sources"])
        guard = ("always() && (github.event_name != 'pull_request' ||\n"
                 "          github.event.pull_request.head.repo.full_name == github.repository)")
        self.assertTrue(all(guard in step for step in [steps[2], *steps[4:]]), steps)
        self.assertIn("evidence-*-${{ github.run_id }}-${{ github.run_attempt }}", gate)
        self.assertIn("uses: actions/download-artifact@37930b1c2abaa49bbe596cd826c3c89aef350131", gate)
        self.assertIn('--run-attempt "$GITHUB_RUN_ATTEMPT"', gate)

    def test_the_aggregate_requires_exactly_the_lanes_and_profiles_the_workflow_selects(self):
        verify = load("verify_receipts", ROOT / "scripts/verify-receipts.py")
        select = verify.load_select_tests()
        inventory = select.load_inventory(select.INVENTORY)
        text = WORKFLOW.read_text()
        for event in sorted(verify.EVENT_HEAVY):
            with self.subTest(event=event):
                self.assertEqual(set(verify.lane_domains(event, inventory)), gate_lanes(text, event, inventory["loom"]))

    def test_rc11_requires_the_provisioned_checker_and_complete_receipt(self):
        workflow = WORKFLOW.read_text()
        jobs = workflow_jobs(workflow)
        body = jobs["rc11"]
        self.assertEqual(re.findall(r"scripts/rust-lane\.sh ([\w-]+)", body), ["herdtools", "rc11", "summary"])
        self.assertEqual(re.findall(r"--kill-after=(\d+)s (\d+)m", body), [("60", "25"), ("60", "15")])
        self.assertIn("timeout-minutes: 50", body)
        self.assertIn('HERDTOOLS7: "7.58"', workflow)
        self.assertIn(
            "if: >-\n      github.event_name != 'pull_request' ||\n"
            "      github.event.pull_request.head.repo.full_name == github.repository", body,
        )
        self.assertRegex(body, r"- name: Summary\n        if: always\(\)\n        run: bash scripts/rust-lane\.sh summary rc11")
        self.assertIn(
            "- name: Obligation receipt and credit\n        if: always()\n        run: >-\n"
            "          python3 scripts/verify-receipts.py credit --job rc11\n"
            "          --receipt evidence/receipt.json --evidence evidence", body,
        )
        self.assertIn("- name: Evidence\n        if: always()", body)
        self.assertIn("if-no-files-found: error", body)
        self.assertNotIn("continue-on-error", body)
        needs = re.search(r"needs: \[([^\]]+)\]", jobs["rust-gate"])
        if needs is None:
            self.fail("rust-gate names no needs")
        self.assertIn("rc11", needs.group(1).split(", "))
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        checker = script.split("herdtools() {", 1)[1].split("\nfuzz() {", 1)[0]
        self.assertNotRegex(checker, r"\b(?:sudo|apt-get|opam|eval)\b")
        self.assertIn('deadline 1m "${argv[@]}"', checker)
        expected = json.loads((ROOT / "verification/rc11/expected.json").read_text())
        self.assertEqual(expected["herd7"], "7.58")
        self.assertGreaterEqual(len(expected["tests"]), 23)
        self.assertEqual(sorted(expected["tests"]), sorted(path.stem for path in (ROOT / "verification/rc11/litmus").glob("*.litmus")))

    def checker_prerequisite(self, version, exit_code=0, lane="herdtools"):
        stub = self.dir / "checker-bin"
        stub.mkdir(exist_ok=True)
        tools = {name: shutil.which(name) for name in ("bash", "mkdir", "sha256sum")}
        for name, found in tools.items():
            if found is None:
                self.fail(f"{name} is not on PATH")
            if not (stub / name).exists():
                (stub / name).symlink_to(found)
        installs = self.dir / "installs"
        for name in ("sudo", "apt-get", "opam"):
            path = stub / name
            path.write_text('#!/usr/bin/env bash\necho "${0##*/}" >> "$STUB_INSTALLS"\nexit 91\n')
            path.chmod(0o755)
        herd = stub / "herd7"
        herd.unlink(missing_ok=True)
        if version is not None:
            herd.write_text(f"#!/usr/bin/env bash\nprintf '%s\\n' {shlex.quote(version)}\nexit {exit_code}\n")
            herd.chmod(0o755)
        result = subprocess.run(
            [str(stub / "bash"), "scripts/rust-lane.sh", lane], cwd=ROOT, capture_output=True, text=True, timeout=60,
            env=dict(self.env, PATH=str(stub), STUB_INSTALLS=str(installs)),
        )
        self.assertFalse(installs.exists(), "a job tried to provision its checker")
        return result

    def test_provisioned_herdtools_is_verified_without_installing_anything(self):
        result = self.checker_prerequisite("7.58, Rev: provisioned")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse((self.dir / "evidence" / "failure.txt").exists())

    def test_missing_herdtools_fails_both_prerequisite_and_lane_without_installing(self):
        for lane in ("herdtools", "rc11"):
            with self.subTest(lane=lane):
                result = self.checker_prerequisite(None, lane=lane)
                self.assertEqual(result.returncode, 1, result.stderr)
                failure = (self.dir / "evidence" / "failure.txt").read_text()
                self.assertIn("herd7 is missing from PATH; provision herdtools7 7.58 on the runner", failure)

    def test_wrong_or_unusable_herdtools_fails_without_installing(self):
        for version, code in (("7.57, Rev: old", 0), ("7.59, Rev: new", 0), ("7x58, Rev: malformed", 0),
                              ("7.580, Rev: wrong", 0), ("", 0), ("7.58, Rev: broken", 1)):
            for lane in ("herdtools", "rc11"):
                with self.subTest(version=version, code=code, lane=lane):
                    result = self.checker_prerequisite(version, code, lane)
                    self.assertEqual(result.returncode, 1, result.stderr)
                    failure = (self.dir / "evidence" / "failure.txt").read_text()
                    self.assertIn("herdtools7 7.58", failure)
                    self.assertIn("herd7 -version failed" if code else "herd7 reports", failure)

    def test_unguarded_command_failure_writes_evidence(self):
        stub = self.dir / "bin" / "python3"
        stub.write_text("#!/usr/bin/env bash\necho 'inventory unreadable' >&2\nexit 1\n")
        stub.chmod(0o755)
        step = subprocess.run(
            ["bash", "scripts/rust-lane.sh", "summary", "fuzz"],
            cwd=ROOT, env=self.env, capture_output=True, text=True,
        )
        self.assertEqual(step.returncode, 1, step.stderr)
        failure = self.dir / "evidence" / "failure.txt"
        self.assertTrue(failure.exists(), step.stderr)
        self.assertIn("failed at line", failure.read_text())
        self.assertIn("- red: ", (self.dir / "summary.md").read_text())

    def test_cancelled_fis_step_leaves_no_process(self):
        """`timeout` forwards the runner's signal to its process group, so the controller receives it directly
        and runs its own handler; the lane's trap then records the interruption once the controller exits."""
        root = self.fis_root(
            '#!/usr/bin/env bash\n'
            '[ "$1 $2" != "fis-controller --help" ] || exit 0\n'
            'trap \'echo "$$" >> "$STUB_PIDS.stopped"; sleep 1; exit 130\' INT TERM\necho "$$" >> "$STUB_PIDS"\n'
            'while :; do sleep 0.1; done\n'
        )
        run = self.dir / "run"
        run.write_text("    Finished `test` profile\n")
        self.env.update(HOME=str(self.dir / "home"), KESTRIKE_FIS_OPERATOR=str(self.dir / "operator.json"),
                        STUB_RUN=str(run))
        self.assertEqual(self.cancel("fis", self.commands["fis"], cwd=root), [])
        self.assertEqual((self.dir / "evidence" / "exit.txt").read_text(), "143\n")
        self.assertIn("### FIS: interrupted", (self.dir / "summary.md").read_text(),
                      "the episodes the campaign reported reach the summary")

    def test_the_fis_lane_builds_the_library_tests_before_its_campaign(self):
        """The controller's readiness deadline starts when it spawns the lane, so the lane's own build must find
        the `fis` target directory warm: the step builds the `kestrike` library tests first, under the same
        toolchain and target directory, and the campaign runs only after that build succeeded."""
        root = self.fis_root(
            '#!/usr/bin/env bash\n'
            'if [ "$1 $2" = "fis-controller --help" ]; then\n'
            '  { printf "help behind:\\n"; cat "$STUB_ENV" 2>/dev/null; } > "$STUB_HELP"\n'
            '  exit "${STUB_TOOL_EXIT:-0}"\n'
            'fi\n'
            'cp "$STUB_ENV" "$STUB_AT_CAMPAIGN" 2>/dev/null || : > "$STUB_AT_CAMPAIGN"\n'
            'printf "%s\\n" "$* target=$CARGO_TARGET_DIR toolchain=$RUSTUP_TOOLCHAIN" >> "$STUB_AT_CAMPAIGN"\n'
            'exit "${STUB_CAMPAIGN_EXIT:-0}"\n'
        )
        run = self.dir / "run"
        run.write_text("    Finished `test` profile\n")
        env = dict(self.env, HOME=str(self.dir / "home"), KESTRIKE_FIS_OPERATOR=str(self.dir / "operator.json"),
                   STUB_ENV=str(self.dir / "cargo-calls"), STUB_ENV_DUMP=str(self.dir / "cargo-env"),
                   STUB_AT_CAMPAIGN=str(self.dir / "at-campaign"), STUB_HELP=str(self.dir / "help"),
                   STUB_RUN=str(run))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "fis"], cwd=root, env=env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        at_campaign = (self.dir / "at-campaign").read_text().splitlines()
        self.assertIn("encoded unset +1.99.0 test --locked -p kestrike --lib --no-run", at_campaign,
                      "the library tests were built before the campaign started")
        self.assertIn("encoded unset +1.99.0 test --locked -p kestrike --lib --no-run",
                      (self.dir / "help").read_text().splitlines(), "the tool's build follows the library tests'")
        campaign = next(line for line in at_campaign if line.startswith("fis-controller campaign"))
        cargo_env = env_dump(self.dir / "cargo-env")
        self.assertTrue(cargo_env["CARGO_TARGET_DIR"].endswith("-fis"), cargo_env["CARGO_TARGET_DIR"])
        self.assertIn(f"target={cargo_env['CARGO_TARGET_DIR']} toolchain=1.99.0", campaign,
                      "the campaign's lane builds in the same target directory under the same toolchain")
        for failed, value, reason in (
            ("STUB_EXIT", "101", "the kestrike library tests did not build before the campaign; see fis-build.txt"),
            ("STUB_TOOL_EXIT", "127", "the fis-controller tool did not build before the campaign; see fis-build.txt"),
            ("STUB_CAMPAIGN_EXIT", "127", "the fis-controller tool did not build for the campaign; see fis.txt"),
        ):
            with self.subTest(failed=failed):
                failing = dict(env, **{failed: value})
                if failed == "STUB_EXIT":
                    del failing["STUB_RUN"]
                (self.dir / "at-campaign").unlink(missing_ok=True)
                (self.dir / "evidence" / "failure.txt").unlink(missing_ok=True)
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "fis"], cwd=root, env=failing, capture_output=True,
                                      text=True)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertEqual((self.dir / "at-campaign").exists(), failed == "STUB_CAMPAIGN_EXIT",
                                 "a campaign ran only behind both builds")
                self.assertIn(reason, (self.dir / "evidence" / "failure.txt").read_text())

    def test_a_fis_host_without_an_operator_contract_is_red(self):
        """Only a registration provisioned with the contract carries the FIS job's label, so a host without one is
        misprovisioned and the step fails rather than pass with no evidence."""
        env = dict(self.env, HOME=str(self.dir / "home"))
        env.pop("KESTRIKE_FIS_OPERATOR", None)
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "fis"], cwd=ROOT, env=env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("no operator contract", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertIn("### FIS: unrun", (self.dir / "summary.md").read_text())

    def test_a_fis_host_naming_no_platform_row_is_red_before_the_build(self):
        """Each case the campaign spawns runs the hardware lane under the host's platform row, so a host naming no row
        of the manifest fails before the build instead of failing every episode after it."""
        for row in (None, "no-such-row"):
            with self.subTest(row=row):
                env = dict(self.env, HOME=str(self.dir / "home"), KESTRIKE_FIS_OPERATOR=str(self.dir / "operator.json"))
                env.pop("KESTRIKE_HARDWARE_PLATFORM", None)
                if row is not None:
                    env["KESTRIKE_HARDWARE_PLATFORM"] = row
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "fis"], cwd=ROOT, env=env, capture_output=True,
                                      text=True)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn("cannot run the hardware lane: no platform row",
                              (self.dir / "evidence" / "failure.txt").read_text())
                self.assertFalse((self.dir / "evidence" / "fis-build.txt").exists(), "the refusal precedes the build")

    def test_the_fis_campaign_budget_is_what_the_build_left_of_the_step(self):
        """The workflow step's `timeout` covers the build and the campaign together: the lane hands the controller
        the step's seconds less the build's elapsed time and two minutes for the summary, so a cold build
        shrinks the campaign's budget instead of letting the step's timeout interrupt a live fault. The budget
        lacks no more than the lane's seconds over the build, and two readings the case observes bound those: its
        own ahead of the lane's start, the time of a file it makes, and the one the campaign's stand-in takes as
        it starts. The lane counts the build between the two, so the bound is no count of seconds the host is
        given, and a host that is slow over the build or over the lane's lines around it fails no sound lane."""
        step_seconds = int(matched(r"^FIS_STEP_SECONDS=(\d+)$", (ROOT / "scripts/rust-lane.sh").read_text(), re.M)[1])
        job = workflow_jobs(HARDWARE_WORKFLOW.read_text())["fis"]
        kill_after, minutes = map(int, matched(r"--kill-after=(\d+)s (\d+)m\s+bash scripts/rust-lane\.sh fis", job).groups())
        self.assertEqual(step_seconds, minutes * 60, "the lane's constant is the workflow step's budget")
        self.assertLessEqual(minutes + kill_after / 60, int(matched(r"timeout-minutes: (\d+)", job)[1]))
        grace = int(matched(r"^FIS_KILL_GRACE_SECONDS=(\d+)$", (ROOT / "scripts/rust-lane.sh").read_text(), re.M)[1])
        self.assertEqual(kill_after, grace, "the lane hands the controller the step's grace, so it admits only "
                                            "contracts whose cleanup fits it")
        toolchains_kill, toolchains = map(int, matched(r"--kill-after=(\d+)s (\d+)m\s+bash scripts/rust-lane\.sh toolchains", job).groups())
        self.assertGreaterEqual(int(matched(r"timeout-minutes: (\d+)", job)[1]),
                                toolchains + toolchains_kill / 60 + minutes + kill_after / 60 + MARGIN_MINUTES)
        root = self.fis_root('#!/usr/bin/env bash\n[ "$1 $2" != "fis-controller --help" ] || { sleep 2; exit 0; }\n'
                             'printf "%s\\n" "$*" >> "$STUB_AT_CAMPAIGN"\n'
                             f'[ "${{2:-}}" != campaign ] || {shutil.which("date")} +%s > "$STUB_AT_CAMPAIGN.second"\n')
        run = self.dir / "run"
        run.write_text("    Finished `test` profile\n")
        (self.dir / "bin" / "cargo").write_text("#!/usr/bin/env bash\nsleep 2\n" + STUB_CARGO.split("\n", 1)[1])
        env = dict(self.env, HOME=str(self.dir / "home"), KESTRIKE_FIS_OPERATOR=str(self.dir / "operator.json"),
                   STUB_AT_CAMPAIGN=str(self.dir / "at-campaign"), STUB_RUN=str(run))
        # A file's time is the kernel's reading of the clock at the write, and no reading of the clock behind the
        # write is earlier, the first one of the lane's shell among them.
        (self.dir / "at-campaign").write_text("")
        began = (self.dir / "at-campaign").stat().st_mtime_ns // 10**9
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "fis"], cwd=root, env=env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        campaign = (self.dir / "at-campaign").read_text()
        budget = int(matched(r"--budget-seconds (\d+)", campaign)[1])
        self.assertLessEqual(budget, step_seconds - 120 - 4, "both builds' two seconds each left the budget")
        spent = int((self.dir / "at-campaign.second").read_text()) - began
        self.assertGreaterEqual(budget, step_seconds - 120 - spent, campaign)
        self.assertIn(f"--kill-grace-seconds {grace}", campaign, "the campaign received the step's grace")

    def test_the_workspace_summary_names_the_executed_witnesses(self):
        evidence = self.dir / "evidence"
        evidence.mkdir()
        report = {
            "baseline": "0123456789abcdef0123456789abcdef01234567", "verdict": "credited", "reason": None,
            "targets": {"kestrike": {
                "executed": 1696, "observed_ignored": 15,
                "witnesses": {"controls": ["net::put_tests::one", "net::upload_tests::two"],
                              "runnable_modules": {"net::put_tests": 36, "oracle": 249},
                              "executed_modules": {"net::put_tests": 36, "oracle": 249}},
            }},
        }
        (evidence / "report.json").write_text(json.dumps(report))
        step = subprocess.run(
            ["bash", "scripts/rust-lane.sh", "summary", "workspace"],
            cwd=ROOT, env=self.env, capture_output=True, text=True,
        )
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        self.assertIn("### Workspace suite: selection credited", summary)
        self.assertIn(
            "- 1696 executed; ignored per crate: 0 campaign-monitor, 0 campaign-supervisor, "
            "0 sim-host, 15 kestrike, 0 kestrike-aws, 0 kestrike-reconciler, 0 kestrike-tools, 0 kept-threads, "
            "0 source-anchors, 0 spdk-sys",
            summary,
        )
        revision = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
        self.assertIn(f"- revision {revision}; census baseline 0123456789abcdef0123456789abcdef01234567", summary)
        self.assertIn(
            "- kestrike witnesses: 2 required controls "
            "executed; tests executed per required module: net::put_tests 36, oracle 249",
            summary,
        )
        del report["targets"]["kestrike"]["witnesses"]["executed_modules"]
        report.update(verdict="execution mismatch", reason="kestrike executed 2 of 3 runnable tests")
        (evidence / "report.json").write_text(json.dumps(report))
        # A refused judgment exits nonzero under the ERR trap, so a real lane leaves failure.txt beside every
        # refused report; the heading keeps the judgment's verdict.
        (evidence / "failure.txt").write_text("rust-lane.sh failed at line 246: python3 scripts/select-tests.py run\n")
        (self.dir / "summary.md").unlink()
        step = subprocess.run(
            ["bash", "scripts/rust-lane.sh", "summary", "workspace"],
            cwd=ROOT, env=self.env, capture_output=True, text=True,
        )
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        self.assertIn("### Workspace suite: selection execution mismatch", summary)
        self.assertIn(f"- revision {revision}; census baseline 0123456789abcdef0123456789abcdef01234567", summary)
        self.assertIn("- reason: kestrike executed 2 of 3 runnable tests", summary)
        self.assertNotIn("rust-lane.sh failed at line", summary)
        self.assertNotIn("witnesses", summary)
        (evidence / "report.json").unlink()
        (evidence / "failure.txt").unlink()
        (self.dir / "summary.md").unlink()
        step = subprocess.run(
            ["bash", "scripts/rust-lane.sh", "summary", "workspace"],
            cwd=ROOT, env=self.env, capture_output=True, text=True,
        )
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        self.assertIn(f"### Workspace suite: red\n- revision {revision}\n- listing not reached", summary)

    def test_the_loom_summary_names_the_registry_ignores(self):
        """The summary reads the declared inventory, whose Loom ignores come from the registry, so a committed
        Loom entry carries no `ignored` key of its own."""
        evidence = self.dir / "evidence"
        evidence.mkdir()
        report = {"baseline": "0123456789abcdef0123456789abcdef01234567", "verdict": "credited", "reason": None,
                  "targets": {"credit_model": {"listed": 8, "executed": 8, "observed_ignored": 0}}}
        (evidence / "report.json").write_text(json.dumps(report))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "loom", "credit_model"],
                              cwd=ROOT, env=self.env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        select = load("select_tests", ROOT / "scripts/select-tests.py")
        fences = select.load_inventory(select.INVENTORY)["loom"]["credit_model"]["ignored"]
        self.assertIn("### Loom credit_model: selection credited", summary)
        self.assertIn("- 8 listed, 8 executed, 0 ignored", summary)
        self.assertIn(f"- excluded fence controls: {', '.join(fences) if fences else 'none'}", summary)

    def test_the_loom_summary_reads_inline_models_without_sibling_bounds(self):
        fixture = self.dir / "checkout"
        for name in ("scripts/rust-lane.sh", "scripts/select-tests.py", "scripts/test-inventory.json",
                     "scripts/test-registry.json", "verification/obligations.json"):
            destination = fixture / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, destination)
        source = fixture / "crates/kestrike/src/storage/readiness.rs"
        source.parent.mkdir(parents=True)
        source.write_text("mod authority_model {\n    loom::model(|| {});\n}\n"
                          "mod other_model {\n    loom::model(|| {});\n}\n")
        evidence = self.dir / "evidence"
        evidence.mkdir()
        (evidence / "report.json").write_text(json.dumps({
            "baseline": "0123456789abcdef0123456789abcdef01234567", "verdict": "credited", "reason": None,
            "targets": {"authority_model": {"listed": 2, "executed": 2, "observed_ignored": 0}},
        }))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "loom", "authority_model"],
                              cwd=fixture, env=self.env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        self.assertIn("### Loom authority_model: selection credited", summary)
        self.assertIn("preemption bounds: unbounded (loom::model) at 1 sites", summary)
        self.assertIn("- 2 listed, 2 executed, 0 ignored", summary)
        self.assertFalse((evidence / "failure.txt").exists())

    def test_the_genmc_summary_names_the_records_its_receipt_credits(self):
        evidence = self.dir / "evidence"
        evidence.mkdir()
        (evidence / "report.json").write_text(json.dumps({"credited": True, "cases": {}}))
        for profile, credited in (("scheduled", "the pr and scheduled records"), ("pr", "the pr records only")):
            with self.subTest(profile=profile):
                step = subprocess.run(
                    ["bash", "scripts/rust-lane.sh", "summary", "genmc", profile],
                    cwd=ROOT, env=self.env, capture_output=True, text=True,
                )
                self.assertEqual(step.returncode, 0, step.stderr)
                summary = (self.dir / "summary.md").read_text()
                self.assertIn(f"### GenMC {profile} profile: credited", summary)
                self.assertIn(f"; this receipt credits {credited}\n", summary)
                (self.dir / "summary.md").unlink()

    def test_the_miri_summary_states_its_detectors_and_limits(self):
        evidence = self.dir / "evidence"
        evidence.mkdir()
        selected = len(json.loads((ROOT / "scripts/test-inventory.json").read_text())["miri"]["tests"])
        report = {"baseline": "0123456789abcdef0123456789abcdef01234567", "verdict": "credited", "reason": None,
                  "targets": {"kestrike": {"executed": selected, "interpreter_ignored": 46}}}
        (evidence / "report.json").write_text(json.dumps(report))
        (evidence / "pins.txt").write_text("- miri 0.1.0 (stub); MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance\n")
        control = "storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter"
        (evidence / "controls.txt").write_text(f"{control}\t1\tfound\n")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "miri"], cwd=ROOT, env=self.env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        for line in (
            "### Miri ownership corpus: selection credited",
            f"- {selected} of {selected} selected IDs executed at seed 0 on one test thread; 46 interpreter ignores reconciled",
            f"- control `{control}`: exit 1, diagnostic found",
            "with isolation enabled; no detector is disabled",
            "- limit: one sampled schedule at seed 0; weak-memory emulation bounds store buffers and is incomplete",
            "- limit: integer-to-pointer casts are accepted without warning across the run",
            "- miri 0.1.0 (stub); MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance",
        ):
            self.assertIn(line, summary)
        # A control that failed after the judged corpus was credited leaves failure.txt beside the credited
        # report; the heading follows the failure, and the control's row shows how it ran.
        (evidence / "controls.txt").write_text(f"{control}\t124\tfound\n")
        (evidence / "failure.txt").write_text(f"the Miri control {control} exited 124 without the diagnostic 'Data race detected'; see control-1.txt\n")
        (self.dir / "summary.md").unlink()
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "miri"], cwd=ROOT, env=self.env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        self.assertIn("### Miri ownership corpus: red", summary)
        self.assertIn(f"- reason: the Miri control {control} exited 124 without the diagnostic", summary)
        self.assertIn(f"- control `{control}`: exit 124, diagnostic found", summary)
        self.assertNotIn("credited", summary.split("\n")[0])

    def test_the_fuzz_summary_names_the_revision_on_both_verdicts(self):
        evidence = self.dir / "evidence"
        evidence.mkdir()
        revision = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True).stdout.strip()
        campaign = {"seeds": 4, "runs": 400, "seconds": 120, "executed": 400, "pass": 390, "failure": 0,
                    "nonseed_pass": 11}
        parsers = {name: {"seeds": 9, "runs": 9000, "seconds": 60, "executed": 9000, "pass": 8000, "failure": 0,
                          "nonseed_pass": 7900} for name in ("record", "wire")}
        frame = {"seeds": 22, "runs": 1000, "seconds": 61}
        for verdict, record, line in (
                ("passed", {**frame, "campaign": campaign, "parsers": parsers}, "- cargo-fuzz 0.13.2, sanitizer address, 22 seed files"),
                ("passed", {**frame, "campaign": campaign, "parsers": parsers},
                 "- campaign: instrumented worker, 4 seeds each passed, wrong-byte control audited before its abort, "
                 "400 runs in 120 s, none failed, 11 generated passes"),
                ("passed", {**frame, "campaign": campaign, "parsers": parsers},
                 "- wire: instrumented worker, 9 seeds each passed, 9000 runs in 60 s, none failed, 7900 generated "
                 "passes; the real path against its literal reference"),
                ("red", frame, "- reason: the run did not finish"),
                ("passed", {**frame, "campaign": campaign, "parsers": parsers},
                 "- record: instrumented worker, 9 seeds each passed, 9000 runs in 60 s, none failed, 7900 generated "
                 "passes; the real path against its literal reference"),
                ("red", {**frame, "campaign": campaign}, "- reason: the run did not finish"),
                ("red", {**frame, "runs": 23, "campaign": campaign, "parsers": parsers}, "- reason: the run did not finish"),
                ("red", {**frame, "campaign": campaign, "parsers": {"record": parsers["record"]}},
                 "- reason: the run did not finish"),
                ("red", {**frame, "campaign": campaign, "parsers": parsers}, "- reason: the fuzz run exited 1")):
            with self.subTest(verdict=verdict, line=line):
                (evidence / "fuzz.json").write_text(json.dumps(record))
                if line == "- reason: the fuzz run exited 1":
                    (evidence / "failure.txt").write_text("the fuzz run exited 1\n")
                (self.dir / "summary.md").unlink(missing_ok=True)
                step = subprocess.run(
                    ["bash", "scripts/rust-lane.sh", "summary", "fuzz"],
                    cwd=ROOT, env=self.env, capture_output=True, text=True,
                )
                self.assertEqual(step.returncode, 0, step.stderr)
                summary = (self.dir / "summary.md").read_text()
                self.assertIn(f"### Frame, campaign and parser fuzz: {verdict}\n- revision {revision}\n", summary)
                self.assertIn(line, summary)

    def test_pin_discovery_failure_writes_evidence(self):
        stub = self.dir / "bin" / "pkg-config"
        for diagnostic in ("Package libdpdk was not found", ""):
            with self.subTest(diagnostic=diagnostic):
                stub.write_text(f"#!/usr/bin/env bash\necho {shlex.quote(diagnostic)} >&2\nexit 1\n")
                stub.chmod(0o755)
                step = subprocess.run(
                    ["bash", "scripts/rust-lane.sh", "preflight"],
                    cwd=ROOT, env=self.env, capture_output=True, text=True,
                )
                self.assertEqual(step.returncode, 1, step.stderr)
                failure = self.dir / "evidence" / "failure.txt"
                self.assertTrue(failure.exists(), step.stderr)
                self.assertIn(f"DPDK metadata unavailable in {self.env['SPDK_PKG_CONFIG_PATH']}", failure.read_text())
                self.assertIn(diagnostic, failure.read_text())
                self.assertIn("- red: ", (self.dir / "summary.md").read_text())

    HEADER_DIGEST = "2" * 64

    def install_sh_crate(self, crate):
        """A scratch crate holding a copy of install.sh, a stub header-digest.sh that prints HEADER_DIGEST for any
        install, and an empty installs directory, so `install.sh record` runs against this test's records."""
        (crate / "native").mkdir(parents=True)
        shutil.copy(ROOT / "crates/spdk-sys/native/install.sh", crate / "native/install.sh")
        (crate / "native/header-digest.sh").write_text(f"#!/usr/bin/env bash\necho {self.HEADER_DIGEST}\n")
        (crate / "native/header-digest.sh").chmod(0o755)
        (crate / "src/generated/installs").mkdir(parents=True)

    def native_install(self, march, archives=("libspdk_nvme.a", "librte_eal.a"), sanitizer=False, flags_first="-I{root}",
                       instrumented=None):
        """A stub install under this test's directory whose pkg-config flags open with `flags_first` (its include root by
        default) and name `-march=march`, with `archives` of one compiled object; `sanitizer` makes its DPDK link
        metadata name -lasan, as an --enable-asan install's does, and compiles the object under -fsanitize=address
        unless `instrumented` is False."""
        install = self.dir / "install"
        root = f"{install}/include"
        first = flags_first.format(root=root)
        asan = " -lasan" if sanitizer else ""
        (install / "include" / "spdk").mkdir(parents=True)
        (install / "lib").mkdir()
        (install / "include" / "spdk" / "version.h").write_text(
            "#define SPDK_VERSION_MAJOR 25\n#define SPDK_VERSION_MINOR 5\n#define SPDK_VERSION_PATCH 1\n")
        (install / "include" / "spdk" / "config.h").write_text(f"#define SPDK_CONFIG_ARCH {march}\n#undef SPDK_CONFIG_ASAN\n")
        (install / "include" / "rte_build_config.h").write_text(f"#define RTE_MACHINE {march}\n")
        # An instrumented object also names thousands of undefined symbols that sort after __asan_init, so the
        # lane's nm output runs past the pipe buffer once the match has printed, as a real archive's does.
        flags = ["-fsanitize=address"] if (sanitizer if instrumented is None else instrumented) else []
        externs = "".join(f"extern int zz_{i}(void);\n" for i in range(8000)) if flags else ""
        calls = "int many(void) { int s = 0;\n" + "".join(f"s += zz_{i}();\n" for i in range(8000)) + "return s; }\n" if flags else ""
        (install / "x.c").write_text(f"int x;\nint f(int *p) {{ return p[1]; }}\n{externs}{calls}")
        subprocess.run(["cc", *flags, "-c", str(install / "x.c"), "-o", str(install / "x.o")], check=True)
        for name in archives:
            subprocess.run(["ar", "rcs", str(install / "lib" / name), str(install / "x.o")], check=True)
        stub = self.dir / "bin" / "pkg-config"
        stub.write_text("#!/usr/bin/env bash\n"
                        '[ "$PKG_CONFIG_LIBDIR" = "$SPDK_PKG_CONFIG_PATH" ] || exit 1\n'
                        "case \" $* \" in\n"
                        "  *' --variable=includedir spdk_nvme '*) ;;\n"
                        f"  *' --variable=includedir libdpdk '*) echo {root} ;;\n"
                        f"  *' --variable=libdir '*) echo {install / 'lib'} ;;\n"
                        f"  *' --cflags '*) echo '{first} -include rte_config.h -march={march} -mrtm ' ;;\n"
                        f"  *' --static --libs libdpdk '*) echo '-L{install}/lib -Wl,--whole-archive -l:librte_eal.a -Wl,--no-whole-archive{asan} -lm' ;;\n"
                        "  *) echo 25.03.0 ;;\nesac\n")
        stub.chmod(0o755)

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_preflight_records_the_selected_install_and_refuses_an_unrecorded_one(self):
        self.native_install("x86-64-v2")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "preflight"], cwd=ROOT,
                              env=dict(self.env, STUB_EXIT="0"), capture_output=True, text=True, timeout=120)
        native = (self.dir / "evidence" / "native.txt").read_text()
        # The stub sits under this test's directory, so its selection is the relocated portable install's.
        self.assertIn("record crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2 with generated "
                      "crates/spdk-sys/src/generated/outputs/", native, step.stderr)
        output = matched(r"generated (crates/spdk-sys/src/generated/outputs/[0-9a-f]{16}) for", native).group(1)
        self.assertTrue((ROOT / output / "bindings.rs").exists(), output)
        self.assertRegex(native, r"- install compilers (GCC|clang)")
        self.assertIn("#define SPDK_CONFIG_ARCH x86-64-v2;#define RTE_MACHINE x86-64-v2", native)
        listing = (self.dir / "evidence" / "native-archives.txt").read_text()
        archive = (self.dir / "install" / "lib" / "libspdk_nvme.a").read_bytes()
        self.assertIn(f"{hashlib.sha256(archive).hexdigest()}  libspdk_nvme.a\n", listing)
        self.assertIn(f"- install archives 2 with sha256 {hashlib.sha256(listing.encode()).hexdigest()} ", native)
        self.assertIn("is evidence for x86_64 alone", native)
        self.assertIn("renamed, shared or static duplicates are outside its evidence", native)
        self.assertIn(native.splitlines()[0], (self.dir / "summary.md").read_text())
        shutil.rmtree(self.dir / "install")
        shutil.rmtree(self.dir / "evidence")
        for march, sanitizer, selected in [("x86-64-v3", False, None), ("x86-64-v3", True, None),
                                           ("x86-64-v2", True, "x86_64-unknown-linux-gnu-x86-64-v2-asan"),
                                           ("native", True, "x86_64-unknown-linux-gnu-native-asan"),
                                           ("native", False, "x86_64-unknown-linux-gnu-native")]:
            with self.subTest(march=march, sanitizer=sanitizer):
                shutil.rmtree(self.dir / "install", ignore_errors=True)
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                self.native_install(march, sanitizer=sanitizer)
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "preflight"], cwd=ROOT,
                                      env=dict(self.env, STUB_EXIT="0"), capture_output=True, text=True, timeout=120)
                if selected is None:
                    self.assertEqual(step.returncode, 1, step.stderr)
                    self.assertIn("0 install records name", (self.dir / "evidence" / "failure.txt").read_text())
                else:
                    native = (self.dir / "evidence" / "native.txt").read_text()
                    self.assertIn(f"record crates/spdk-sys/src/generated/installs/{selected} with", native, step.stderr)
        shutil.rmtree(self.dir / "install", ignore_errors=True)
        shutil.rmtree(self.dir / "evidence", ignore_errors=True)
        self.native_install("x86-64-v2", flags_first="-include")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "preflight"], cwd=ROOT,
                              env=dict(self.env, STUB_EXIT="0"), capture_output=True, text=True, timeout=120)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("flags open with -include, not its include root", (self.dir / "evidence" / "failure.txt").read_text())

    def build_inputs(self, install):
        """Write `install`'s build-inputs.txt with every configure option and make variable install.sh names."""
        script = (ROOT / "crates/spdk-sys/native/install.sh").read_text()
        configure = matched(r"CONFIGURE=\((.*?)\)\n", script, re.S).group(1).split()
        variables = matched(r'MAKE_VARIABLES=\((\S+)\s+"(DPDK_DRIVERS=[^"]*)"\)', script).groups()
        (install / "share/spdk-sys").mkdir(parents=True, exist_ok=True)
        (install / "share/spdk-sys/build-inputs.txt").write_text(
            "".join(f"configure {option}\n" for option in configure) + "".join(f"make {variable}\n" for variable in variables))

    def lineage_preflight(self, lineage, patch=False):
        """Run preflight from a copy of the lane whose one install record names the stub install's flags on this
        machine, followed by `lineage`, with one patch in the copy's patch set when `patch`, and return the step,
        the record and the evidence directory."""
        root = self.dir / "root"
        shutil.rmtree(root, ignore_errors=True)
        shutil.rmtree(self.dir / "evidence", ignore_errors=True)
        (root / "scripts").mkdir(parents=True)
        shutil.copy(ROOT / "scripts/rust-lane.sh", root / "scripts/rust-lane.sh")
        (root / "scripts/test-inventory.json").symlink_to(ROOT / "scripts/test-inventory.json")
        native = root / "crates/spdk-sys/native"
        native.mkdir(parents=True)
        (native / "install.sh").symlink_to(ROOT / "crates/spdk-sys/native/install.sh")
        if patch:
            (native / "patches").mkdir()
            (native / "patches" / "0001-fix.patch").write_text("--- a\n+++ b\n")
        generated = root / "crates/spdk-sys/src/generated"
        (generated / "outputs" / "o").mkdir(parents=True)
        (generated / "installs").mkdir()
        record = generated / "installs" / "stub"
        target = f"{platform.machine()}-unknown-linux-gnu"
        record.write_text(f"Target: {target}. Flags: -I/elsewhere/include -include rte_config.h -march=stub -mrtm -Inative\n"
                          f"Header digest: {'1' * 64}\nOutput: o\n{lineage}")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "preflight"], cwd=root, env=dict(self.env, STUB_EXIT="0"),
                              capture_output=True, text=True, timeout=120)
        return step, record, self.dir / "evidence"

    def test_preflight_binds_the_record_lineage_and_refuses_one_the_install_does_not_measure(self):
        self.native_install("stub")
        self.build_inputs(self.dir / "install")
        # The stub cargo lists no registry tests, so preflight stops after the identity this test reads.
        step, record, evidence = self.lineage_preflight("")
        self.assertIn("- install record lineage unrecorded", (evidence / "native.txt").read_text(), step.stderr)
        self.assertIn("- install record crates/spdk-sys/src/generated/installs/stub lineage unrecorded",
                      (self.dir / "summary.md").read_text())
        measured = subprocess.run(["bash", str(ROOT / "crates/spdk-sys/native/install.sh"), "measure",
                                   str(self.dir / "install" / "lib"), str(self.dir / "install" / "include"), str(self.dir)],
                                  capture_output=True, text=True, check=True).stdout
        lineage = f"Source: SPDK {self.env['SPDK_COMMIT']} DPDK {self.env['DPDK_COMMIT']}\n{measured}"
        inputs = (self.dir / "install/share/spdk-sys/build-inputs.txt").read_bytes()
        self.assertIn(f"Build inputs: {hashlib.sha256(inputs).hexdigest()}\n", measured)
        step, record, evidence = self.lineage_preflight(lineage)
        self.assertNotIn("lineage", (evidence / "failure.txt").read_text(), step.stderr)
        digest = hashlib.sha256(record.read_bytes()).hexdigest()
        self.assertIn(f"- install record lineage {digest}", (evidence / "native.txt").read_text())
        for stale, change in (("an archive", lambda text: text.replace(text.split("Archive: ")[1][:8], "00000000", 1)),
                              ("a source commit", lambda text: text.replace(self.env["SPDK_COMMIT"], "0" * 40)),
                              ("a compiler", lambda text: text.replace("Compilers: ", "Compilers: other;")),
                              ("a configuration", lambda text: text.replace("Configure: ", "Configure: 0", 1)),
                              ("the build inputs", lambda text: text.replace("Build inputs: ", "Build inputs: 0", 1)),
                              ("the patch set", None)):
            with self.subTest(stale=stale):
                step, _, evidence = self.lineage_preflight(change(lineage) if change else lineage, patch=change is None)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn("records a lineage this install does not measure", (evidence / "failure.txt").read_text())

    def test_the_controlled_build_records_its_install_and_leaves_no_tree(self):
        """`install.sh build`, over a stub clone, configure and make, keeps its build inputs, records the install's
        lineage and exits 0; a failed clone exits 1. Either way its scratch tree is gone. The stub clone holds no
        submodule, and the stub configure exits as the pinned SPDK configure does on x86_64 and aarch64 unless the
        `isa-l` and `isa-l-crypto` submodules are initialized, so the build must initialize them with `dpdk`. The
        stub `make install` delivers the staged install into PREFIX, which the build requires to start empty."""
        self.native_install("stub")
        staged = self.dir / "staged"
        shutil.move(self.dir / "install", staged)
        script = (ROOT / "crates/spdk-sys/native/install.sh").read_text()
        commits = {name: matched(rf"(?m)^{name}=(\w+)$", script).group(1) for name in ("SPDK_COMMIT", "DPDK_COMMIT")}
        crate = self.dir / "crate"
        self.install_sh_crate(crate)
        record = crate / f"src/generated/installs/{platform.machine()}-unknown-linux-gnu-stub"
        record.write_text(f"Target: {platform.machine()}-unknown-linux-gnu. Flags: -I/elsewhere/include -include rte_config.h "
                          f"-march=stub -mrtm -Inative\nHeader digest: {self.HEADER_DIGEST}\nOutput: o\n")
        configure = self.dir / "configure"
        configure.write_text("#!/bin/sh\nfor module in isa-l isa-l-crypto; do\n"
                             '  [ -f "$module/autogen.sh" ] || { echo "$module is required but was not found" >&2; exit 1; }\n'
                             "done\n")
        stubs = {
            "git": "#!/usr/bin/env bash\n"
                   '[ "$1" != clone ] || { [ -z "$STUB_CLONE_FAILS" ] || exit 1; mkdir -p "${!#}"; '
                   f'install -m 755 {shlex.quote(str(configure))} "${{!#}}/configure"; exit 0; }}\n'
                   '[ "$3" != submodule ] || { tree=$2; shift 6; [ $# -gt 0 ] || set -- dpdk isa-l isa-l-crypto; '
                   'for module; do mkdir -p "$tree/$module"; : > "$tree/$module/autogen.sh"; done; exit 0; }\n'
                   f'[ "$3" != rev-parse ] || {{ case "$2" in */dpdk) echo {commits["DPDK_COMMIT"]} ;; '
                   f'*) echo {commits["SPDK_COMMIT"]} ;; esac; }}\n',
            "make": '#!/usr/bin/env bash\n[ "$1" != install ] || { mkdir -p "$STUB_PREFIX" && cp -a "$STUB_INSTALL"/. "$STUB_PREFIX"/; }\n',
        }
        for name, text in stubs.items():
            (self.dir / "bin" / name).write_text(text)
            (self.dir / "bin" / name).chmod(0o755)
        scratch = self.dir / "tmp"
        scratch.mkdir()
        install = self.dir / "install"
        env = dict(self.env, SPDK_PKG_CONFIG_PATH=str(install / "lib/pkgconfig"), TMPDIR=str(scratch),
                   STUB_INSTALL=str(staged), STUB_PREFIX=str(install))
        build = ["bash", str(crate / "native/install.sh"), "build", str(install), "--target-arch=stub"]
        step = subprocess.run(build, env=dict(env, STUB_CLONE_FAILS="1"), capture_output=True, text=True, timeout=60)
        self.assertNotEqual(step.returncode, 0)
        self.assertEqual(list(scratch.iterdir()), [], "a failed build leaves no tree")
        step = subprocess.run(build, env=env, capture_output=True, text=True, timeout=60)
        self.assertEqual(step.returncode, 0, step.stderr)
        self.assertEqual(list(scratch.iterdir()), [], "a recorded build leaves no tree")
        inputs = (install / "share/spdk-sys/build-inputs.txt").read_text()
        self.assertIn(f"configure --prefix={install}\nconfigure --target-arch=stub\n", inputs)
        written = record.read_text()
        self.assertIn(f"Source: SPDK {commits['SPDK_COMMIT']} DPDK {commits['DPDK_COMMIT']}\n", written)
        self.assertIn(f"Build inputs: {hashlib.sha256(inputs.encode()).hexdigest()}\n", written)

    def test_the_controlled_build_pins_the_workflow_commits_and_the_documented_options(self):
        """The controlled build's commits are the workflow's native pins, and its configure options and make
        variables are the ones crates/spdk-sys/src/lib.rs documents."""
        script = (ROOT / "crates/spdk-sys/native/install.sh").read_text()
        workflow = WORKFLOW.read_text()
        for name in ("SPDK_COMMIT", "DPDK_COMMIT"):
            pinned = matched(rf"(?m)^{name}=(\w+)$", script).group(1)
            self.assertIn(f"  {name}: {pinned}\n", workflow, name)
        documented = (ROOT / "crates/spdk-sys/src/lib.rs").read_text()
        block = matched(r"//! \./configure (.*?)//! sudo make install", documented, re.S).group(1)
        block = " ".join(" ".join(line.removeprefix("//!").strip().rstrip("\\") for line in block.splitlines()).split())
        configure = matched(r"CONFIGURE=\((.*?)\)\n", script, re.S).group(1).split()
        self.assertEqual(set(configure), {token for token in block.split() if token.startswith("--")} - {"--prefix=/usr/local"})
        variables = matched(r'MAKE_VARIABLES=\((\S+)\s+"DPDK_DRIVERS=([^"]*)"\)', script)
        self.assertIn(f"make {variables.group(1)} DPDK_DRIVERS=\"{variables.group(2)}\"", block)

    def test_the_controlled_build_writes_the_lineage_and_only_from_its_own_record(self):
        """`install.sh record` refuses an install the controlled build did not write, one that measures other than
        the build recorded, or a record whose header digest is other than this install's headers' (regenerate.sh
        rewrites the record first); it rewrites the lineage of the record whose target line is the install's, and
        refuses a record whose target line names other flags, including a flag between the include root and
        `-include`: only the include root is normalized."""
        self.native_install("stub")
        crate = self.dir / "crate"
        self.install_sh_crate(crate)
        record = crate / f"src/generated/installs/{platform.machine()}-unknown-linux-gnu-stub"
        head = (f"Target: {platform.machine()}-unknown-linux-gnu. Flags: -I/elsewhere/include -include rte_config.h "
                f"-march=stub -mrtm -Inative\nHeader digest: {self.HEADER_DIGEST}\nOutput: o\n")
        record.write_text(head + "Source: SPDK old DPDK old\nArchive: " + "9" * 64 + "  libgone.a\n")
        install = self.dir / "install"
        env = dict(self.env, SPDK_PKG_CONFIG_PATH=str(install / "lib/pkgconfig"))

        def run():
            return subprocess.run(["bash", str(crate / "native/install.sh"), "record", str(install)], env=env,
                                  capture_output=True, text=True, timeout=60)

        step = run()
        self.assertEqual(step.returncode, 1)
        self.assertIn("only the controlled build writes a lineage", step.stderr)
        (install / "share/spdk-sys").mkdir(parents=True)
        self.build_inputs(install)
        measured = subprocess.run(["bash", str(crate / "native/install.sh"), "measure", str(install / "lib"),
                                   str(install / "include"), str(self.dir)], capture_output=True, text=True, check=True).stdout
        (install / "share/spdk-sys/build.txt").write_text("Source: SPDK a DPDK b\n" + measured.replace("Compilers: ", "Compilers: x;"))
        step = run()
        self.assertEqual(step.returncode, 1)
        self.assertIn("measures other than its controlled build", step.stderr)
        (install / "share/spdk-sys/build.txt").write_text("Source: SPDK a DPDK b\n" + measured)
        record.write_text(head.replace(self.HEADER_DIGEST, "1" * 64) + "Source: SPDK old DPDK old\n")
        step = run()
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn(f"records headers with digest {'1' * 64}, and this install's headers digest {self.HEADER_DIGEST}; "
                      "run regenerate.sh against this install, then install.sh record", step.stderr)
        self.assertIn("Source: SPDK old DPDK old\n", record.read_text(), "a refused record keeps its lineage")
        record.write_text(head + "Source: SPDK old DPDK old\nArchive: " + "9" * 64 + "  libgone.a\n")
        step = run()
        self.assertEqual(step.returncode, 0, step.stderr)
        written = record.read_text()
        self.assertEqual(written, head + "Source: SPDK a DPDK b\n" + measured)
        digest = hashlib.sha256((install / "lib/librte_eal.a").read_bytes()).hexdigest()
        self.assertIn(f"Archive: {digest}  librte_eal.a\n", written)
        self.assertNotIn("libgone.a", written, "the lineage is rewritten, not appended")
        record.write_text(head.replace("-march=stub", "-march=other"))
        step = run()
        self.assertEqual(step.returncode, 1)
        self.assertIn("-march=other -mrtm -Inative`, not this install's", step.stderr)
        record.write_text(head.replace("-I/elsewhere/include -include", "-I/elsewhere/include -DNDEBUG -include"))
        step = run()
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("-DNDEBUG -include rte_config.h -march=stub -mrtm -Inative`, not this install's", step.stderr)

    def measure(self, env=None):
        """Run `install.sh measure` over the stub install into this test's directory and return the step."""
        install = self.dir / "install"
        return subprocess.run(["bash", str(ROOT / "crates/spdk-sys/native/install.sh"), "measure", str(install / "lib"),
                               str(install / "include"), str(self.dir)], env=env, capture_output=True, text=True,
                              timeout=60)

    def test_measure_lists_every_archive_once_in_byte_order_with_its_digest(self):
        """`measure` hashes the archives in several background slices, and under a collating locale its `Archive` lines
        still name every archive once, in byte order, with that archive's sha256, and native-archives.txt holds the
        libspdk_ lines and then the librte_ lines in the same order."""
        spdk = ["libspdk_nvme.a", "libspdk_ut_mock.a", "libspdk_util.a", "libspdk_Log.a", "libspdk_env_dpdk.a"]
        rte = ["librte_eal.a", "librte_ring.a", "librte_Bus_pci.a"]
        self.native_install("stub", archives=(*spdk, *rte, "libisal.a", "libisal_crypto.a"))
        lib = self.dir / "install" / "lib"
        for index, archive in enumerate(sorted(lib.glob("*.a"))):
            (self.dir / "stamp.c").write_text(f"int stamp_{index};\n")
            subprocess.run(["cc", "-c", str(self.dir / "stamp.c"), "-o", str(self.dir / "stamp.o")], check=True)
            subprocess.run(["ar", "r", str(archive), str(self.dir / "stamp.o")], check=True, capture_output=True)
        step = self.measure(dict(os.environ, LC_ALL="en_US.UTF-8"))
        self.assertEqual(step.returncode, 0, step.stderr)
        digest = {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in lib.glob("*.a")}
        self.assertEqual(len(set(digest.values())), len(digest), "every archive has its own bytes")
        names = sorted(digest, key=str.encode)
        self.assertEqual([line for line in step.stdout.splitlines() if line.startswith("Archive: ")],
                         [f"Archive: {digest[name]}  {name}" for name in names])
        self.assertEqual((self.dir / "native-archives.txt").read_text(),
                         "".join(f"{digest[name]}  {name}\n" for name in sorted(spdk, key=str.encode) + sorted(rte, key=str.encode)))
        self.assertRegex(step.stdout, r"\nCompilers: (GCC|clang)[^\n]*\nConfigure: [0-9a-f]{64}\n")

    def test_measure_digests_build_inputs_naming_every_input_and_marks_others_stale(self):
        """`measure` names a build-inputs.txt `stale` unless every configure option and make variable install.sh names
        is one of its whole lines, digests one that names them all, and names an absent one `unrecorded`."""
        self.native_install("stub")
        install = self.dir / "install"
        self.build_inputs(install)
        inputs = install / "share/spdk-sys/build-inputs.txt"
        whole = inputs.read_text()
        option = whole.splitlines()[0]
        for text, expected in ((whole, None), (whole.rstrip("\n"), None), ("extra\n\n" + whole, None),
                               (whole.replace(f"{option}\n", ""), "stale"),
                               (whole.replace(f"{option}\n", f"{option} \n"), "stale"),
                               (whole.replace("\n", "\r\n"), "stale")):
            with self.subTest(text=text[:40]):
                inputs.write_bytes(text.encode())
                step = self.measure()
                self.assertEqual(step.returncode, 0, step.stderr)
                value = expected or hashlib.sha256(text.encode()).hexdigest()
                self.assertIn(f"\nBuild inputs: {value}\n", step.stdout)
        inputs.unlink()
        self.assertIn("\nBuild inputs: unrecorded\n", self.measure().stdout)

    def qualified_lane(self, lane, run, exit_code=0):
        """Run the qualified test lane LANE over a stub target whose selected run prints `run`, then credit its evidence.

        `run` is formatted with the target's `header`, the `filtered` count of a run by exact ID and the selection's
        `outcomes`, each row's sample lines printed just before the outcome of one of its tests; `lines` is empty, and
        `bare` holds the outcomes alone.
        """
        declared = json.loads((ROOT / "scripts/test-inventory.json").read_text())["qualified"][lane]
        selection = [test for row in declared["rows"] for test in row["tests"]]
        header = select_fixture.QUALIFIED_HEADERS[lane]
        ignores = select_fixture.QUALIFIED_IGNORED[lane]
        names = [*(selection if not declared["ignored"] else []), "filler::an_unselected_case", *ignores]

        def listing(listed):
            return "\n".join([header, *(f"{name}: test" for name in listed), "", f"{len(listed)} tests, 0 benchmarks", ""])

        self.native_install("x86-64-v2")
        printed = [line for row in declared["rows"] for line in select_fixture.ROW_LINES[row["id"]]]
        lines, outcomes = "", select_fixture.placed_outcomes(lane, selection, printed)
        stubs = {"list": listing(names), "ignored": listing(ignores),
                 "run": run.format(header=header, filtered=len(names) - len(selection), outcomes=outcomes, lines=lines,
                                   bare="".join(f"test {name} ... ok\n" for name in selection), passed=len(selection))}
        for name, text in stubs.items():
            (self.dir / f"stub-{name}.txt").write_text(text)
        calls = self.dir / "cargo-calls.txt"
        calls.unlink(missing_ok=True)
        env = dict(self.env, STUB_LIST=str(self.dir / "stub-list.txt"), STUB_IGNORED=str(self.dir / "stub-ignored.txt"),
                   STUB_RUN=str(self.dir / "stub-run.txt"), STUB_RUN_EXIT=str(exit_code), STUB_ENV=str(calls),
                   STUB_ENV_DUMP=str(self.dir / "cargo-env.txt"))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", lane], cwd=ROOT, env=env, capture_output=True,
                              text=True, timeout=120)
        evidence = self.dir / "evidence"
        credit = subprocess.run([sys.executable, "scripts/verify-receipts.py", "credit", "--job", lane,
                                 "--evidence", str(evidence)], cwd=ROOT, env=env, capture_output=True, text=True,
                                timeout=120)
        return step, json.loads(credit.stdout), calls.read_text().splitlines(), selection

    PASSED = ("{header}\n\nrunning {passed} tests\n{lines}{outcomes}\n"
              "test result: ok. {passed} passed; 0 failed; 0 ignored; 0 measured; {filtered} filtered out; finished in 0.00s\n")

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_each_qualified_lane_credits_only_its_rows_passed_by_exact_id(self):
        expected = {
            "long-run": ("--test sim_worker -- --ignored --nocapture --exact", "Long-run gate",
                         ["long-run-gate-passes-every-check-within-its-bounds",
                          "long-run-scaled-seeds-and-geometries-pass-on-one-engine-each",
                          "warm-cycle-histories-pass-on-seeds-1-to-16-as-unpowered-discovery",
                          "warm-cycles-expose-no-entry-of-a-torn-row-unit",
                          "a-next-generation-load-restores-nothing-of-a-superseded-record",
                          "publishing-restart-cycles-load-the-published-cut-plus-the-suffix",
                          "roll-cycles-restart-at-e-plus-one-with-every-acknowledged-mutation",
                          "fleet-runs-pass-on-roots-1-to-16",
                          "fleet-scenarios-end-in-their-required-outcomes",
                          "fleet-cycles-keep-fleet-oracles-under-legal-faults",
                          "fleet-cycles-under-link-delays-keep-fleet-oracles",
                          "fleet-cycles-under-device-errors-keep-fleet-oracles",
                          "fleet-cycles-on-two-reconcilers-a-zone-keep-fleet-oracles",
                          "slot-reuse-cycles-pass-on-seeds-1-to-16-as-unpowered-discovery",
                          "handoff-cycles-hold-every-acknowledged-mutation-across-both-hosts",
                          "a-key-on-a-resident-fingerprint-reads-missing-on-roots-1-to-16"]),
            "campaigns": ("--test sim_worker -- --nocapture --exact", "Worker campaigns",
                          ["worker-campaigns-replay-bundles-and-trees-in-fresh-processes",
                           "lane-credit-derives-the-selection-verdict-from-the-raw-run",
                           "barrier-credit-derives-the-scan-verdict-from-the-extents",
                           "aggregation-judges-checker-and-fuzz-lanes-again-from-their-evidence",
                           "qualified-row-lines-match-inside-the-rows-own-tests",
                           "miri-controls-and-guest-exit-derive-from-their-bound-logs",
                           "aggregation-reads-lane-files-under-the-acceptance-guards",
                           "aggregation-bounds-each-lanes-reading-and-judgment",
                           "lane-outputs-replace-only-regular-files",
                           "envelope-names-its-install-record-by-repository-path",
                           "aggregation-binds-a-receipts-run-to-its-artifact-name",
                           "a-wrong-shape-receipt-is-only-its-lanes-incomplete-entry",
                           "fleet-pinned-runs-report-one-digest-in-fresh-processes",
                           "deploy-wave-and-planned-handoff-report-one-digest-in-fresh-processes",
                           "owner-path-cells-report-one-digest-in-fresh-processes"]),
            "search": ("--test net_unit -- --nocapture --test-threads=1 --exact", "ServeCore search, pull-request bound",
                       ["serve-search-exhausts-its-pull-request-bound"]),
            "search-nightly": ("--test net_unit -- --ignored --nocapture --test-threads=1 --exact", "ServeCore search, nightly bounds",
                               ["serve-search-exhausts-its-nightly-bound",
                                "serve-search-exhausts-its-prefinal-ack-bound",
                                "serve-search-exhausts-its-completed-held-bound",
                                "serve-search-due-get-stages-within-k-under-reply-pressure",
                                "fleet-alarm-sets-match-on-root-1-of-every-scenario",
                                "fleet-cycles-held-restart-on-root-6-is-taken-over-at-the-record-s-attempt",
                                "fleet-cycles-device-error-windows-fail-their-commands",
                                "deploy-wave-cases-hold-for-an-unenrolled-shard-halt-on-a-held-restart-and-keep-partners-apart",
                                "planned-handoff-fault-cells-resume-in-place-restart-once-or-hand-the-shard-over",
                                "deploy-wave-admissions-wait-for-the-checkpoints-of-the-new-tenures",
                                "fleet-volume-scenarios-pass-on-their-second-root-and-every-replacement-crash-cell",
                                "fleet-zone-repair-and-host-scenarios-pass-on-their-second-root",
                                "fleet-restart-host-loss-and-replay-checks-pass-on-their-scheduled-roots",
                                "fleet-zone-hold-ends-only-a-down-zones-leftover-entries",
                                "fleet-zone-return-witnesses-fail-their-live-controls",
                                "fleet-declared-holds-leave-the-self-suspicion-count-and-brake-nominations-at-three",
                                "dependency-fault-scenarios-pass-on-their-scheduled-roots",
                                "successive-owner-scenarios-pass-on-their-scheduled-roots",
                                "a-deposed-tenure-acting-on-its-last-record-view-meets-its-successors-page-fence-and-acknowledges-nothing",
                                "a-refused-restart-rerun-and-a-repeated-nomination-fail-their-rules-when-dropped",
                                "a-restart-whose-step-one-record-read-fails-is-rerun-by-the-fleet-and-serves",
                                "a-takeovers-fenced-step-precedes-every-turn-after-its-compare-and-swap"]),
        }
        for lane, (command, title, obligations) in expected.items():
            with self.subTest(lane=lane):
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                shutil.rmtree(self.dir / "install", ignore_errors=True)
                (self.dir / "summary.md").unlink(missing_ok=True)
                step, credit, calls, selection = self.qualified_lane(lane, self.PASSED)
                self.assertEqual(step.returncode, 0, step.stderr)
                self.assertEqual((credit["code"], credit["refusals"], credit["executions"]), (0, [], len(selection)), credit)
                self.assertEqual(credit["obligations"], obligations)
                run = [call for call in calls if " --exact " in call]
                self.assertEqual(len(run), 1, calls)
                self.assertTrue(run[0].endswith(f"+1.99.0 test --locked -p kestrike {command} {' '.join(selection)}"), run)
                self.assertTrue(all(call.startswith("encoded unset ") for call in calls), calls)
                dumped = (self.dir / "cargo-env.txt").read_text().splitlines()
                self.assertIn("CARGO_PROFILE_DEV_OPT_LEVEL=1", dumped)
                self.assertIn("CARGO_PROFILE_DEV_DEBUG=line-tables-only", dumped)
                evidence = self.dir / "evidence"
                self.assertIn("SPDK 25.5.1 at spdk-commit", (evidence / "pins.txt").read_text())
                self.assertIn(f"{command} {selection[0]}", (evidence / "replay.txt").read_text())
                receipt = json.loads((evidence / "receipt.json").read_text())
                self.assertEqual((receipt["completion"], receipt["executed"], receipt["selection"]["cfg"], receipt["selection"]["module"]),
                                 ("completed", sorted(selection), "qualified", lane))
                summary = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", lane], cwd=ROOT, env=self.env,
                                         capture_output=True, text=True)
                self.assertEqual(summary.returncode, 0, summary.stderr)
                text = (self.dir / "summary.md").read_text()
                self.assertIn(f"### {title}: selection credited", text)
                side = "among the ignored cases of" if lane in ("long-run", "search-nightly") else "in"
                self.assertIn(f"- {len(selection)} of {len(selection)} selected cases executed by exact ID {side} ", text)
                for row in json.loads((evidence / "report.json").read_text())["rows"]:
                    self.assertIn(f"- row {row['id']} ({row['kind']}): credited", text)
                if lane == "long-run":
                    self.assertIn("- long-run: marks: device_commands 3/4, device_growth 0/0", text)

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_a_qualified_lane_refuses_a_zero_selection_an_interruption_a_missing_summary_and_a_blocked_row(self):
        zero = ("{header}\n\nrunning 0 tests\n\n"
                "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n")
        cut = "{header}\n\nrunning 1 test\nlong-run: churn: seed 10\n"
        failed = ("{header}\n\nrunning 3 tests\n{lines}test long_run::the_long_run_gate_passes ... FAILED\n"
                  "test scaled::every_seed_passes_on_one_engine_each ... ok\n"
                  "test scaled::every_larger_geometry_passes_on_one_engine_each ... ok\n\n"
                  "test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; {filtered} filtered out; finished in 0.00s\n")
        unwitnessed = self.PASSED.replace("{outcomes}", "{bare}")
        for name, lane, run, exit_code, codes in (
            ("zero selection", "long-run", zero, 0, {"selection-refused", "zero-executions", "missing-result"}),
            ("interruption", "long-run", cut, 124, {"timeout", "zero-executions", "missing-result"}),
            ("missing summary", "long-run", cut, 0, {"selection-refused", "zero-executions", "missing-result"}),
            ("failed case", "long-run", failed, 101, {"selection-refused", "raw-failed", "missing-result"}),
            ("missing witnesses", "campaigns", unwitnessed, 0, {"selection-refused"}),
            ("capped search", "search", self.PASSED.replace("{outcomes}", "{bare}").replace(
                "{lines}", "serve-search-shallow: Incomplete Totals {{ alphabet: 12, depth: 5 }}\n"),
             0, {"selection-refused"}),
        ):
            with self.subTest(case=name):
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                shutil.rmtree(self.dir / "install", ignore_errors=True)
                (self.dir / "summary.md").unlink(missing_ok=True)
                step, credit, _, _ = self.qualified_lane(lane, run, exit_code)
                self.assertNotEqual(step.returncode, 0, step.stdout)
                self.assertEqual(credit["code"], 1, credit)
                self.assertEqual({refusal["code"] for refusal in credit["refusals"]}, codes, credit)
                report = json.loads((self.dir / "evidence" / "report.json").read_text())
                self.assertFalse(report["credited"], report)
                if name in ("missing witnesses", "capped search"):
                    self.assertIn("blocked rows: ", report["reason"])
                    subprocess.run(["bash", "scripts/rust-lane.sh", "summary", lane], cwd=ROOT, env=self.env, check=True,
                                   capture_output=True)
                    text = (self.dir / "summary.md").read_text()
                    blocked = [row for row in report["rows"] if not row["credited"]]
                    self.assertTrue(blocked, report)
                    for row in blocked:
                        self.assertIn(f"- row {row['id']} ({row['kind']}): blocked: {'; '.join(row['reasons'])}", text)

    SPDK_HEADER = "     Running unittests src/lib.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/spdk_sys-b25a6d8b23b3044e)"
    CACHE_HEADER = "     Running unittests src/lib.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/kestrike-9182b89a273caa7d)"
    NET_HEADER = "     Running src/net_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/net_unit-64f1c9a2e07b35d8)"
    FAILOVER_HEADER = "     Running src/failover_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/failover_unit-3c5d7e9f1a2b4c6d)"

    def symbolizer_stub(self, usable=True, directory=None):
        """A stub `llvm-symbolizer` in `directory` (this test's bin by default) whose `--version` reports the pinned
        LLVM or, when not `usable`, fails."""
        directory = directory or self.dir / "bin"
        report = "printf 'LLVM (http://llvm.org/):\\n  LLVM version 22.1.8\\n'" if usable else "echo 'stub: unusable' >&2; exit 1"
        (directory / "llvm-symbolizer").write_text(f"#!/usr/bin/env bash\n[ \"$*\" != --version ] || {{ {report}; exit 0; }}\nexit 1\n")
        (directory / "llvm-symbolizer").chmod(0o755)

    def asan_lane(self, exit_code=0, sanitizer=True, controls=None, runtime=True, failed=(), envelope=True, symbolizer=True,
                  instrumented=None, third_minutes=17):
        """Run the ASan lane over a stub install (its archives uninstrumented when `instrumented` is False) and stub
        cargo whose listings hold the shim `controls` (every required one by default) beside a witness of each
        required module of Kestrike's three unit-test targets and every required kestrike test, under a stub `llvm-symbolizer` that reports the pinned LLVM or, without
        `symbolizer`, fails its version query, then credit its evidence; without `envelope`,
        scripts/qualified-envelope.py refuses the envelope. The script's `minutes` answers `third_minutes` for the third
        build step, or with `third_minutes` of None refuses as it does over a measurement that holds no figure of that
        step, so these cases stand on neither state of the committed record."""
        inventory = json.loads((ROOT / "scripts/test-inventory.json").read_text())
        registry = json.loads((ROOT / "scripts/test-registry.json").read_text())
        asan = inventory["asan"]
        controls = asan["required"]["spdk_sys"]["tests"] if controls is None else list(controls)
        spdk = [*controls, "registry_tests::a_registry_probe"]
        witnesses = [f"{module}::a_sanitized_witness" for module in asan["required"]["kestrike"]["modules"]]
        witnesses += asan["required"]["kestrike"]["tests"]
        net, failover = ([f"{module}::a_sanitized_witness" for module in asan["required"][target]["modules"]]
                         for target in ("net_unit", "failover_unit"))
        ignored, net_ignored, failover_ignored = (
            sorted(row["id"] for row in registry["rows"] if row["cfg"] in ("ordinary", "asan") and row["target"] == target)
            for target in ("kestrike", "net_unit", "failover_unit"))

        def listing(sections):
            text = ""
            for header, names in sections:
                text += "\n".join([header, *(f"{name}: test" for name in names), "", f"{len(names)} tests, 0 benchmarks", ""])
            return text

        def run(sections):
            text = ""
            for header, names, skipped in sections:
                lines = [f"test {name} ... {'FAILED' if name in failed else 'ok'}" for name in names]
                lines += [f"test {name} ... ignored, needs hardware" for name in skipped]
                failures = len(set(names) & set(failed))
                text += (f"{header}\n\nrunning {len(names) + len(skipped)} tests\n" + "\n".join(lines)
                         + f"\n\ntest result: {'ok' if not failures else 'FAILED'}. {len(names) - failures} passed; {failures} failed; "
                         f"{len(skipped)} ignored; 0 measured; 0 filtered out; finished in 0.53s\n")
            return text

        self.native_install("x86-64-v2", sanitizer=sanitizer, instrumented=instrumented)
        sysroot = self.dir / "sysroot"
        archive = sysroot / "lib/rustlib/x86_64-unknown-linux-gnu/lib/librustc-nightly_rt.asan.a"
        if runtime:
            archive.parent.mkdir(parents=True)
            archive.write_bytes(b"!<arch>\n")
        stubs = {
            "list": listing([(self.SPDK_HEADER, spdk), (self.CACHE_HEADER, [*witnesses, *ignored]), (self.NET_HEADER, [*net, *net_ignored]),
                             (self.FAILOVER_HEADER, [*failover, *failover_ignored])]),
            "ignored": listing([(self.SPDK_HEADER, []), (self.CACHE_HEADER, ignored), (self.NET_HEADER, net_ignored),
                                (self.FAILOVER_HEADER, failover_ignored)]),
            "run": run([(self.SPDK_HEADER, spdk, []), (self.CACHE_HEADER, witnesses, ignored), (self.NET_HEADER, net, net_ignored),
                        (self.FAILOVER_HEADER, failover, failover_ignored)]),
        }
        for name, text in stubs.items():
            (self.dir / f"stub-{name}.txt").write_text(text)
        self.symbolizer_stub(symbolizer)
        calls = self.dir / "cargo-calls.txt"
        env = dict(self.env, STUB_LIST=str(self.dir / "stub-list.txt"), STUB_IGNORED=str(self.dir / "stub-ignored.txt"),
                   STUB_RUN=str(self.dir / "stub-run.txt"), STUB_RUN_EXIT=str(exit_code), STUB_ENV=str(calls),
                   STUB_ENV_DUMP=str(self.dir / "cargo-env.txt"), STUB_SYSROOT=str(sysroot), GITHUB_RUN_ATTEMPT="3", GITHUB_RUN_ID="70")
        minutes = (f"echo {third_minutes}; exit 0" if third_minutes is not None else
                   'echo "qualified-envelope: the measurement lacks build_failover_seconds: the build-failover step is '
                   'unmeasured and has no deadline" >&2; exit 1')
        refused = "" if envelope else '  *qualified-envelope.py\\ asan) echo "qualified-envelope: a stub refusal" >&2; exit 1 ;;\n'
        answering = self.dir / "answering-python"
        answering.mkdir(exist_ok=True)
        (answering / "python3").write_text(
            '#!/usr/bin/env bash\ncase "$1 $2" in\n'
            f'  *qualified-envelope.py\\ minutes) {minutes} ;;\n{refused}esac\n'
            f'exec {sys.executable} "$@"\n')
        (answering / "python3").chmod(0o755)
        env["PATH"] = f"{answering}:{env['PATH']}"
        lane = subprocess.run(["bash", "scripts/rust-lane.sh", "asan"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=120)
        evidence = self.dir / "evidence"
        credit = subprocess.run([sys.executable, "scripts/verify-receipts.py", "credit", "--job", "asan", "--evidence", str(evidence)],
                                cwd=ROOT, env=env, capture_output=True, text=True, timeout=120)
        return lane, json.loads(credit.stdout), calls.read_text().splitlines() if calls.exists() else []

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_the_asan_lane_credits_the_qualified_domain_from_its_envelope_and_controls(self):
        lane, credit, calls = self.asan_lane()
        self.assertEqual(lane.returncode, 0, lane.stderr)
        self.assertEqual((credit["code"], credit["refusals"], credit["obligations"]),
                         (0, [], ["mc-log-capture-lifetime", "dpdk-chain-judges-refuse-changed-custody"]), credit)
        evidence = self.dir / "evidence"
        receipt = json.loads((evidence / "receipt.json").read_text())
        envelope = receipt["qualified"]
        self.assertEqual((envelope["domain"], envelope["attempt"], envelope["run"], envelope["sanitizer"], envelope["target"]),
                         ("asan", "3", "70", "address", "x86_64-unknown-linux-gnu"))
        # The stub is built with both options, so its selection is the relocated portable sanitized install's.
        self.assertEqual(envelope["install"], "crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2-asan")
        record = (ROOT / envelope["install"]).read_text()
        self.assertIn(f"Header digest: {envelope['header_digest']}\n", record)
        output = matched(r"^Output: ([0-9a-f]{16})$", record, re.M).group(1)
        self.assertEqual(envelope["generated"], f"crates/spdk-sys/src/generated/outputs/{output}")
        bindings = (ROOT / envelope["generated"] / "bindings.rs").read_text()
        self.assertIn(f"// Generator digest: {envelope['generator_digest']}\n", bindings)
        self.assertIn(f"// {envelope['generator']}\n", bindings)
        self.assertRegex(envelope["native"]["compilers"], r"^(GCC|clang)")
        self.assertEqual(envelope["runtime"]["sha256"], hashlib.sha256(b"!<arch>\n").hexdigest())
        self.assertEqual((envelope["runtime"]["rustc"], envelope["runtime"]["llvm"]), ("rustc nightly-2026-07-27 (stub)", "22.1.8"))
        self.assertEqual((envelope["deadlines"]["build_minutes"], envelope["deadlines"]["run_minutes"]), (63, 119))
        required_count = len(json.loads((ROOT / "scripts/test-inventory.json").read_text())["asan"]["required"]["kestrike"]["tests"])
        self.assertEqual(receipt["bounds"]["targets"]["kestrike"]["witnesses"]["executed_modules"],
                         {"bind": 1, "index": 1, "native": 1 + required_count})
        self.assertEqual(receipt["bounds"]["targets"]["net_unit"]["witnesses"]["executed_modules"], {"net": 1})
        self.assertEqual(receipt["bounds"]["targets"]["failover_unit"]["witnesses"]["executed_modules"], {"failover": 1})
        self.assertEqual((receipt["completion"], receipt["selection"]["cfg"], receipt["executions"]), ("completed", "asan", 8 + required_count))
        self.assertIn("qualified.json", receipt["inputs"])
        # The three targets that compile Kestrike's module tree build in a step each, on the lane's own two
        # jobs, and the listings and the run behind them name all three.
        sanitized = "+nightly-2026-07-27 test --locked -Zbuild-std --target x86_64-unknown-linux-gnu -p spdk-sys -p kestrike"
        units = "--lib --test net_unit --test failover_unit"
        self.assertEqual([call.removeprefix("encoded unset ") for call in calls if " test --locked -Zbuild-std " in call],
                         [f"{sanitized} --jobs 2 --lib --no-run", f"{sanitized} --jobs 2 --test net_unit --no-run",
                          f"{sanitized} --jobs 2 --test failover_unit --no-run", f"{sanitized} {units} -- --list",
                          f"{sanitized} {units} -- --list --ignored", f"{sanitized} {units} --no-fail-fast"], calls)
        self.assertTrue(all(call.startswith("encoded unset ") for call in calls), calls)
        # The two measured build steps run under the lane's constant, and the third under the minutes the lane read
        # from the measurement, here the stand-in's 17.
        self.assertEqual(re.findall(r"(?m)^(build\S*) took \d+ s of its (\d+m) deadline$", lane.stdout),
                         [("build", "63m"), ("build-net", "63m"), ("build-failover", "17m")], lane.stdout)
        dumped = env_dump(self.dir / "cargo-env.txt")
        self.assertEqual(dumped.get("RUSTFLAGS"), "-Zsanitizer=address -Cforce-frame-pointers=yes")
        self.assertEqual(dumped.get("ASAN_OPTIONS"), "detect_leaks=0:allocator_may_return_null=1")
        self.assertEqual(dumped.get("CARGO_PROFILE_DEV_OPT_LEVEL"), "1")
        self.assertIn("RUSTFLAGS=-Zsanitizer=address -Cforce-frame-pointers=yes; ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1\n", (evidence / "pins.txt").read_text())
        self.assertIn(f"- llvm-symbolizer {self.dir / 'bin' / 'llvm-symbolizer'}; LLVM (http://llvm.org/): LLVM version 22.1.8\n",
                      (evidence / "pins.txt").read_text())
        self.assertIn("CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only SPDK_PKG_CONFIG_PATH=", (evidence / "replay.txt").read_text())
        self.assertIn("ASAN_OPTIONS=detect_leaks=0:allocator_may_return_null=1 cargo +nightly-2026-07-27 test --locked -Zbuild-std", (evidence / "replay.txt").read_text())
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "asan"], cwd=ROOT, env=self.env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        for line in ("### Address-sanitized library tests: selection credited",
                     f"- kestrike: {3 + required_count} executed, {receipt['bounds']['targets']['kestrike']['observed_ignored']} ignored",
                     f"attributed per module: bind 1, index 1, native {1 + required_count}",
                     f"- net_unit: 1 executed, {receipt['bounds']['targets']['net_unit']['observed_ignored']} ignored",
                     "attributed per module: net 1",
                     f"- failover_unit: 1 executed, {receipt['bounds']['targets']['failover_unit']['observed_ignored']} ignored",
                     "attributed per module: failover 1",
                     "- spdk_sys: 3 executed, 0 ignored; controls `shim_tests::a_one_byte_header_read_is_reported_at_the_shim_frame`",
                     "- attempt 3; target x86_64-unknown-linux-gnu; sanitizer address",
                     "- leak detection off"):
            self.assertIn(line, summary)

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_the_asan_lane_refuses_an_unsanitized_install_a_missing_runtime_a_refused_envelope_a_missing_control_and_a_cut_run(self):
        kwargs: Dict[str, Any]
        for name, kwargs, failure, codes in (
            ("unsanitized install", dict(sanitizer=False), "links no -lasan",
             {"tool-failure", "missing-provenance", "zero-executions", "unqualified", "missing-result"}),
            ("missing runtime", dict(runtime=False), "no address sanitizer runtime",
             {"tool-failure", "missing-provenance", "zero-executions", "unqualified", "missing-result"}),
            ("unusable symbolizer", dict(symbolizer=False), "llvm-symbolizer --version failed",
             {"tool-failure", "missing-provenance", "zero-executions", "unqualified", "missing-result"}),
            ("uninstrumented archives", dict(instrumented=False), "references no __asan_init",
             {"tool-failure", "missing-provenance", "zero-executions", "unqualified", "missing-result"}),
            ("refused envelope", dict(envelope=False), "the qualified envelope was refused",
             {"tool-failure", "zero-executions", "unqualified", "missing-result"}),
            ("unmeasured third build", dict(third_minutes=None), "the sanitized build of failover_unit has no measured deadline",
             {"tool-failure", "zero-executions", "unqualified", "missing-result"}),
            ("missing control", dict(controls=["shim_tests::the_golden_header_checksums_to_its_published_value"]),
             "select-tests.py listing", {"tool-failure", "zero-executions", "unqualified", "missing-result"}),
            ("cut run", dict(exit_code=143), "run", {"timeout"}),
            ("failed control", dict(exit_code=101, failed=["shim_tests::a_one_byte_header_read_is_reported_at_the_shim_frame"]),
             "run", {"selection-refused", "raw-failed", "unqualified", "missing-result"}),
        ):
            with self.subTest(case=name):
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                shutil.rmtree(self.dir / "install", ignore_errors=True)
                shutil.rmtree(self.dir / "sysroot", ignore_errors=True)
                for stale in self.dir.glob("cargo-*.txt"):
                    stale.unlink()
                lane, credit, _ = self.asan_lane(**kwargs)
                self.assertNotEqual(lane.returncode, 0, lane.stdout)
                self.assertEqual(credit["code"], 1, credit)
                self.assertEqual({refusal["code"] for refusal in credit["refusals"]}, codes, credit)
                evidence = self.dir / "evidence"
                if (evidence / "failure.txt").exists():
                    self.assertIn(failure, (evidence / "failure.txt").read_text())
                if name in ("unsanitized install", "missing runtime", "unusable symbolizer", "uninstrumented archives", "refused envelope",
                            "unmeasured third build"):
                    self.assertFalse((evidence / "list.txt").exists(), "the refusal came before any build")
                    self.assertEqual(sorted(path.name for path in evidence.glob("build*.txt")), [], "no build step ran")
                if name in ("refused envelope", "unmeasured third build"):
                    self.assertIn(failure, (evidence / "failure.txt").read_text())
                    self.assertFalse((evidence / "qualified.json").exists(), "a refused envelope leaves no qualified.json")
                    self.assertIsNone(json.loads((evidence / "receipt.json").read_text())["qualified"])

    def test_the_asan_step_refuses_a_host_other_than_x86_64_before_any_work(self):
        """The sanitized lane builds for x86_64-unknown-linux-gnu against the record of an x86-64 install, so under a
        `uname -m` reporting another machine it names that machine and stops before it reads an install or starts
        cargo: the one evidence file is the failure."""
        uname = self.dir / "bin" / "uname"
        uname.write_text(f'#!/usr/bin/env bash\n[ "$*" != -m ] || {{ echo aarch64; exit 0; }}\nexec {shutil.which("uname")} "$@"\n')
        uname.chmod(0o755)
        calls = self.dir / "cargo-calls.txt"
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "asan"], cwd=ROOT, env=dict(self.env, STUB_ENV=str(calls)),
                              capture_output=True, text=True, timeout=120)
        self.assertEqual(step.returncode, 1, step.stderr)
        evidence = self.dir / "evidence"
        message = "the ASan lane needs a native x86-64 host, not aarch64"
        self.assertEqual((evidence / "failure.txt").read_text(), f"{message}\n")
        self.assertEqual(sorted(path.name for path in evidence.iterdir()), ["failure.txt"])
        self.assertFalse(calls.exists(), "the refusal came before any cargo call")
        self.assertIn(f"- red: {message}", (self.dir / "summary.md").read_text())

    QEMU_MEASURED = {"domain": "qemu", "date": "2026-10-16",
                     "host": {"machine": platform.machine(), "runners": ["kestrike-heavy-1", "kestrike-heavy-2"], "accel": "tcg"},
                     "guest": {"cpus": 2, "memory_mib": 2048, "backing_mib": 64}, "cpus": 4, "memory_mib": 12288, "handshake_seconds": 40, "run_seconds": 30, "build_peak_rss_mib": 3500, "peak_rss_mib": 3000}

    def guest_inputs(self, mode="pass", artifact_changes=None, lines=None, accel="tcg"):
        """Provision the guest lane's inputs under this test's directory: the fake QEMU of test-guest-binder.py
        playing `mode`, a kernel and initrd, an artifact reference naming the committed portable install record, and
        the inputs file naming `accel` (appended to `lines` that name none); returns its path."""
        guest = load("test_guest_binder", ROOT / "scripts/test-guest-binder.py")
        envelope = load("qualified_envelope", ROOT / "scripts/qualified-envelope.py")
        qemu = self.dir / "qemu-system-x86_64"
        qemu.write_text(guest.QEMU)
        qemu.chmod(0o755)
        (self.dir / "bzImage").write_bytes(b"bzImage")
        # A compressed base, as dracut writes one, whose length leaves the appended archive off a 4-byte boundary.
        base = gzip.compress(b"base initramfs", mtime=0)
        self.assertNotEqual(len(base) % 4, 0)
        (self.dir / "initrd.img").write_bytes(base)
        record = envelope.INSTALLS / "x86_64-unknown-linux-gnu-x86-64-v2"
        found = envelope.recorded(record, envelope.output_bindings(record))
        reference = {"target": found["target"], "rustflags": "-Ctarget-cpu=x86-64-v2", "generated": "x86_64-unknown-linux-gnu-x86-64-v2",
                     "header_digest": found["header_digest"], "generator_digest": found["generator_digest"],
                     "archives": self.archives_digest(), "install": str(self.dir / "install"), "source": "ahrav/kestrike#664 build 12"}
        reference.update(artifact_changes or {})
        (self.dir / "artifact.json").write_text(json.dumps(reference))
        inputs = self.dir / "guest-inputs.env"
        if lines is None:
            lines = [
                "# the platform owner's guest inputs",
                f"KESTRIKE_GUEST_QEMU={qemu}", f"KESTRIKE_GUEST_KERNEL={self.dir / 'bzImage'}",
                f"KESTRIKE_GUEST_INITRD={self.dir / 'initrd.img'}", f"KESTRIKE_GUEST_ARTIFACT={self.dir / 'artifact.json'}",
            ]
        if not any(line.startswith("KESTRIKE_GUEST_ACCEL=") for line in lines):
            lines = [*lines, f"KESTRIKE_GUEST_ACCEL={accel}"]
        inputs.write_text("\n".join(lines) + "\n")
        state = self.dir / "fake-state"
        state.mkdir(exist_ok=True)
        self.env.update(KESTRIKE_GUEST_INPUTS=str(inputs), FAKE_STATE=str(state), FAKE_GUEST=mode, FAKE_TEST=guest.TEST)
        return inputs

    QEMU_MEASUREMENT = ROOT / "verification/qemu/measurement.json"

    def record_measurement(self):
        """Leave `self.measured` the runner measurement the guest lane reads: the one the CI owner committed when
        there is one, else this stub, written for this test alone."""
        if self.QEMU_MEASUREMENT.exists():
            self.measured = json.loads(self.QEMU_MEASUREMENT.read_text())
            return
        self.measured = self.QEMU_MEASURED
        self.QEMU_MEASUREMENT.parent.mkdir(exist_ok=True)
        self.QEMU_MEASUREMENT.write_text(json.dumps(self.QEMU_MEASURED))
        self.wrote_measurement = True
        self.addCleanup(self.remove_measurement)

    def lane_minutes(self):
        """The guest lane's handshake and run deadlines in minutes, as rust-lane.sh declares them."""
        lane = (ROOT / "scripts/rust-lane.sh").read_text()
        return tuple(int(lane.partition(f"QEMU_{name}_MINUTES=")[2].split()[0]) for name in ("HANDSHAKE", "RUN"))

    def remove_measurement(self):
        """Remove the stub measurement `record_measurement` wrote, leaving any other measurement in place, including
        one written over the stub since."""
        if not getattr(self, "wrote_measurement", False):
            return
        self.wrote_measurement = False
        with contextlib.suppress(FileNotFoundError):
            if self.QEMU_MEASUREMENT.read_text() == json.dumps(self.QEMU_MEASURED):
                self.QEMU_MEASUREMENT.unlink()
        with contextlib.suppress(OSError):
            self.QEMU_MEASUREMENT.parent.rmdir()

    def test_the_guest_lanes_deadlines_lie_within_the_harness_bounds(self):
        """`guest-binder.py` rejects a handshake or run deadline outside `BOUNDS` before the guest starts, so the
        lane's minutes must fit them, with the handshake no longer than the run; an activation that measures
        a run over 360 seconds needs the harness bound moved first."""
        harness = load("guest_binder", ROOT / "scripts/guest-binder.py")
        handshake, run = self.lane_minutes()
        for name, minutes in (("handshake_seconds", handshake), ("deadline_seconds", run)):
            low, high = harness.BOUNDS[name]
            self.assertTrue(low <= minutes * 60 <= high, f"{name}: {minutes} minutes lies outside {low}..{high} seconds")
        self.assertLessEqual(handshake, run)

    def test_the_guest_lane_fixture_keeps_a_measurement_it_did_not_write(self):
        """The CI owner's measurement at the lane's path survives the fixture's cleanup, committed or not."""
        if self.QEMU_MEASUREMENT.exists():
            self.skipTest("a qemu measurement is already in the checkout; this test writes its own stand-in")
        owner = '{"domain": "qemu", "written by": "the CI owner"}'
        self.QEMU_MEASUREMENT.parent.mkdir(exist_ok=True)
        self.QEMU_MEASUREMENT.write_text(owner)

        def restore():
            with contextlib.suppress(FileNotFoundError):
                self.QEMU_MEASUREMENT.unlink()
            with contextlib.suppress(OSError):
                self.QEMU_MEASUREMENT.parent.rmdir()

        self.addCleanup(restore)
        self.remove_measurement()
        self.assertTrue(self.QEMU_MEASUREMENT.is_file(), "the fixture deleted a measurement it did not write")
        self.assertEqual(self.QEMU_MEASUREMENT.read_text(), owner)
        self.QEMU_MEASUREMENT.unlink()
        self.record_measurement()
        self.QEMU_MEASUREMENT.write_text(owner)
        self.remove_measurement()
        self.assertTrue(self.QEMU_MEASUREMENT.is_file(), "the fixture deleted a measurement written over its stub")
        self.assertEqual(self.QEMU_MEASUREMENT.read_text(), owner)

    def archives_digest(self):
        """The archives digest native preflight computes for this test's stub install."""
        listing = subprocess.run(["bash", "-c", "export LC_ALL=C; sha256sum libspdk_*.a librte_*.a"], cwd=self.dir / "install" / "lib",
                                 capture_output=True, check=True).stdout
        return hashlib.sha256(listing).hexdigest()

    def qemu_lane(self, mode="pass", measured=True, absent=False, needs_guest=True, **inputs):
        """Run the guest lane over the stub install, a stub cargo whose host listing holds the guest case among
        the ordinary ignores, and the fake QEMU playing `mode`; then credit its evidence."""
        registry = json.loads((ROOT / "scripts/test-registry.json").read_text())
        inventory = json.loads((ROOT / "scripts/test-inventory.json").read_text())
        guest = inventory["qemu"]["tests"]
        ignored = sorted(row["id"] for row in registry["rows"] if row["cfg"] == "ordinary" and row["target"] == "kestrike")
        header = "     Running unittests src/lib.rs (target/debug/deps/kestrike-0123abcd)"
        # The fake guest reports 2470 filtered out, so the host lists 2471 tests.
        names = [f"storage::filler_tests::case_{index}" for index in range(2471 - len(ignored))] + ignored

        def listing(listed):
            return "\n".join([header, *(f"{name}: test" for name in listed), "", f"{len(listed)} tests, 0 benchmarks", ""])

        self.native_install("x86-64-v2")
        if measured:
            self.record_measurement()
        self.accel = self.measured["host"]["accel"] if measured else "tcg"
        if needs_guest and self.accel == "kvm" and not os.access("/dev/kvm", os.R_OK | os.W_OK):
            self.skipTest("the committed measurement was taken under kvm and this host has no read-write /dev/kvm")
        inputs_file = self.guest_inputs(mode, accel=self.accel, **inputs)
        if absent:
            inputs_file.unlink()
        (self.dir / "stub-list.txt").write_text(listing(names))
        (self.dir / "stub-ignored.txt").write_text(listing(ignored))
        executable = self.dir / "target" / "kestrike-0123abcd"
        executable.parent.mkdir(exist_ok=True)
        executable.write_bytes(b"\x7fELF the library test executable")
        artifact = {"reason": "compiler-artifact", "target": {"name": "kestrike"}, "profile": {"test": True}, "executable": str(executable)}
        (self.dir / "stub-build.txt").write_text("\n".join([json.dumps({"reason": "build-script-executed"}), json.dumps(artifact),
                                                             json.dumps({"reason": "build-finished", "success": True})]) + "\n")
        calls = self.dir / "cargo-calls.txt"
        env = dict(self.env, STUB_LIST=str(self.dir / "stub-list.txt"), STUB_IGNORED=str(self.dir / "stub-ignored.txt"),
                   STUB_BUILD=str(self.dir / "stub-build.txt"), STUB_ENV=str(calls), GITHUB_RUN_ATTEMPT="3", GITHUB_RUN_ID="70",
                   RUNNER_NAME=self.QEMU_MEASURED["host"]["runners"][0] if not measured else self.measured["host"]["runners"][0])
        lane = subprocess.run(["bash", "scripts/rust-lane.sh", "qemu"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=180)
        evidence = self.dir / "evidence"
        credit = subprocess.run([sys.executable, "scripts/verify-receipts.py", "credit", "--job", "qemu", "--evidence", str(evidence)],
                                cwd=ROOT, env=env, capture_output=True, text=True, timeout=120)
        return lane, json.loads(credit.stdout), guest

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_the_qemu_lane_credits_the_guest_domain_from_the_harness_record_and_the_envelope(self):
        lane, credit, guest = self.qemu_lane()
        self.assertEqual(lane.returncode, 0, lane.stderr)
        self.assertEqual((credit["code"], credit["refusals"], credit["obligations"], credit["executions"]), (0, [], [record["id"] for record in json.loads((ROOT / "verification/obligations.json").read_text())["records"] if record["job"] == "qemu"], 1), credit)
        evidence = self.dir / "evidence"
        receipt = json.loads((evidence / "receipt.json").read_text())
        self.assertEqual((receipt["completion"], receipt["selection"]["cfg"], receipt["executed"]), ("completed", "qemu", guest))
        envelope, record = receipt["qualified"], receipt["guest"]
        self.assertEqual((envelope["domain"], envelope["attempt"], envelope["run"], envelope["host"]["accel"]), ("qemu", "3", "70", self.accel))
        self.assertEqual(envelope["artifact"]["generated"], "x86_64-unknown-linux-gnu-x86-64-v2")
        self.assertEqual(envelope["install"], "crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2")
        qualified = load("qualified_envelope", ROOT / "scripts/qualified-envelope.py")
        install = qualified.INSTALLS / "x86_64-unknown-linux-gnu-x86-64-v2"
        self.assertEqual(envelope["generated"], str(qualified.output_bindings(install).parent))
        self.assertEqual(envelope["host"]["kernel"], platform.release())
        self.assertEqual(envelope["inputs"]["sha256"], hashlib.sha256((self.dir / "guest-inputs.env").read_bytes()).hexdigest())
        self.assertEqual((record["outcome"], record["run_attempt"], record["reports"][0], record["reports"][-1]), ("qualified pass", "3", "default refused", "namespace " + json.loads((ROOT / "scripts/test-inventory.json").read_text())["qemu"]["namespace_cases"][-1]["id"] + " passed"))
        self.assertTrue(record["cleanup"]["backing_removed"])
        self.assertEqual(json.loads((evidence / "guest.json").read_text()), record)
        run = (evidence / "run.txt").read_text()
        executable = self.dir / "target" / "kestrike-0123abcd"
        self.assertTrue(run.startswith(f"     Running unittests src/lib.rs ({executable})\n"), run[:160])
        # The guest ran the provisioned initrd with the lane's executable appended at the init's path. The kernel's
        # initramfs unpacker skips NULs after a compressed member and reads a newc header only at a 4-byte offset.
        combined = (evidence / "guest-initrd.img").read_bytes()
        base = (self.dir / "initrd.img").read_bytes()
        self.assertTrue(combined.startswith(base))
        appended = combined[len(base):]
        start = len(base) + len(appended) - len(appended.lstrip(b"\0"))
        self.assertEqual((start % 4, combined[start:start + 6]), (0, b"070701"), "the appended archive is off a 4-byte boundary")
        listed = subprocess.run(["cpio", "-itv", "--numeric-uid-gid", "--quiet"], input=combined[start:],
                                capture_output=True, check=True).stdout.decode().splitlines()
        entries = {line.split()[-1]: tuple(line.split()[2:4]) for line in listed}
        self.assertIn("usr/lib/kestrike/kestrike-tests", entries)
        self.assertEqual(set(entries.values()), {("0", "0")}, f"the appended entries are root's in the guest: {listed}")
        self.assertEqual(envelope["executable"]["sha256"], hashlib.sha256(executable.read_bytes()).hexdigest())
        self.assertEqual(envelope["initrd"]["sha256"], hashlib.sha256(combined).hexdigest())
        self.assertEqual(record["inputs"]["initrd"]["sha256"], envelope["initrd"]["sha256"])
        self.assertEqual(envelope["host"]["runner"], self.measured["host"]["runners"][0])
        self.assertIn("- RUSTFLAGS=-Ctarget-cpu=x86-64-v2", (evidence / "pins.txt").read_text())
        # Under --nocapture the case's reports follow its name and its outcome stands alone.
        self.assertIn(f"test {guest[0]} ... guest-binder: default refused\n", run)
        self.assertEqual(receipt["executed"], guest)
        handshake, run_minutes = self.lane_minutes()
        self.assertIn(f"--accel {self.accel} --memory-mib 2048 --cpus 2 --backing-mib 64 --handshake-seconds {handshake * 60} --deadline-seconds {run_minutes * 60}",
                      (evidence / "replay.txt").read_text())
        self.assertIn(f"--initrd {evidence / 'guest-initrd.img'}", (evidence / "replay.txt").read_text())
        self.assertIn("- guest inputs ", (evidence / "pins.txt").read_text())
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "qemu"], cwd=ROOT, env=self.env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        qemu = json.loads((ROOT / "scripts/test-inventory.json").read_text())["qemu"]
        for line in ("### Guest binder in a disposable QEMU guest: selection credited",
                     f"- 1 of 1 guest cases executed by exact ID among the ignored cases of kestrike, 2470 filtered out; `{guest[0]}`",
                     "- guest outcome qualified pass; reports ['default refused', 'controller 0000:00:04.0",
                     "- identity: volume vol-0123456789abcdef0, instance i-0123456789abcdef0, model QEMU NVMe Ctrl, pci 1b36:0010; QEMU emulator version 9.2.0 (fake)",
                     "- attempt 3; artifact x86_64-unknown-linux-gnu-x86-64-v2 target x86_64-unknown-linux-gnu",
                     f"- deadlines: handshake {handshake}m, at least 4 times the measured {self.measured['handshake_seconds']} s; "
                     f"run {run_minutes}m, at least 10 times the measured {self.measured['run_seconds']} s plus the namespace members' "
                     f"{sum(case['deadline_seconds'] + qemu['member_drain_seconds'] for case in qemu['namespace_cases'])} s"):
            self.assertIn(line, summary)

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_the_qemu_lane_refuses_missing_inputs_an_unmeasured_runner_a_foreign_artifact_and_each_failed_guest(self):
        cases = (
            ("no inputs file", dict(absent=True), "is missing; the platform owner provisions it", None),
            ("empty inputs file", dict(lines=[]), "sets no KESTRIKE_GUEST_QEMU", None),
            ("unmeasured runner", dict(measured=False), "unreadable measurement", None),
            ("foreign artifact", dict(artifact_changes={"header_digest": "f" * 64}), "artifact's header_digest", None),
            ("unknown input", dict(lines=["KESTRIKE_GUEST_QEMU=/bin/true", "KESTRIKE_GUEST_BOGUS=1"]), "unknown input BOGUS", None),
            ("repeated input", dict(lines=["KESTRIKE_GUEST_QEMU=/bin/true", "KESTRIKE_GUEST_QEMU=/bin/false"]), "sets KESTRIKE_GUEST_QEMU twice", None),
            ("carriage return", dict(lines=["KESTRIKE_GUEST_QEMU=/bin/true\r"]), "holds a carriage return", None),
            ("foreign install record", dict(artifact_changes={"generated": "x86_64-unknown-linux-gnu-native"}), "not the install record its reference names", None),
            ("foreign archives", dict(artifact_changes={"archives": "b" * 64}), "not the archives its reference names", None),
            ("case failed", dict(mode="unbound"), None, {"selection-refused", "raw-failed", "unqualified", "missing-result"}),
            ("missed release", dict(mode="unreleased"), None, {"selection-refused", "unqualified"}),
            ("guest crashed", dict(mode="crash"), None, {"selection-refused", "zero-executions", "unqualified", "missing-result"}),
            ("rejected input", dict(lines=["KESTRIKE_GUEST_QEMU=/etc/hostname", f"KESTRIKE_GUEST_KERNEL={self.dir / 'bzImage'}",
                                           f"KESTRIKE_GUEST_INITRD={self.dir / 'initrd.img'}",
                                           f"KESTRIKE_GUEST_ARTIFACT={self.dir / 'artifact.json'}"]),
             None, {"unbound-input", "selection-refused", "zero-executions", "unqualified", "missing-result"}),
        )
        kwargs: Dict[str, Any]
        for name, kwargs, failure, codes in cases:
            with self.subTest(case=name):
                self.remove_measurement()
                if name == "unmeasured runner" and self.QEMU_MEASUREMENT.exists():
                    self.skipTest("a qemu measurement is in the checkout; the unmeasured case needs its path empty")
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                shutil.rmtree(self.dir / "install", ignore_errors=True)
                lane, credit, _ = self.qemu_lane(needs_guest=name in ("case failed", "missed release", "guest crashed"), **kwargs)
                self.assertNotEqual(lane.returncode, 0, lane.stdout)
                self.assertEqual(credit["code"], 1, credit)
                if failure is not None:
                    self.assertIn(failure, (self.dir / "evidence" / "failure.txt").read_text())
                if name not in ("unmeasured runner", "foreign artifact") and failure is not None:
                    self.assertFalse((self.dir / "evidence" / "list.txt").exists(), "the refusal came before any build")
                if name in ("unmeasured runner", "foreign artifact"):
                    self.assertFalse((self.dir / "evidence" / "guest.txt").exists(), "the refusal came before the guest ran")
                if codes is not None:
                    self.assertEqual({refusal["code"] for refusal in credit["refusals"]}, codes, credit)
                if name == "rejected input":
                    self.assertIn("rejected input: --qemu /etc/hostname is not an executable file", (self.dir / "evidence" / "guest.txt").read_text())
                    self.assertEqual((self.dir / "evidence" / "exit.txt").read_text(), "2\n")

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_cancelled_asan_step_leaves_no_process(self):
        self.native_install("x86-64-v2", sanitizer=True)
        archive = self.dir / "sysroot/lib/rustlib/x86_64-unknown-linux-gnu/lib/librustc-nightly_rt.asan.a"
        archive.parent.mkdir(parents=True)
        archive.write_bytes(b"!<arch>\n")
        self.symbolizer_stub()
        self.env["STUB_SYSROOT"] = str(self.dir / "sysroot")
        self.assertEqual(self.cancel("asan", self.commands["asan"]), [])
        self.assertIn("RUSTFLAGS=-Zsanitizer=address -Cforce-frame-pointers=yes", self.pins_written())

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_cancelled_qemu_step_leaves_no_process(self):
        """The guest lane's host listing is its first long command; the stub cargo holds it until the step is cancelled."""
        self.native_install("x86-64-v2")
        self.guest_inputs()
        self.record_measurement()
        self.assertEqual(self.cancel("qemu", self.commands["qemu"]), [])
        self.assertIn("- RUSTFLAGS=-Ctarget-cpu=x86-64-v2", self.pins_written())

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_a_cancelled_qualified_step_leaves_no_process_and_keeps_its_first_artifacts(self):
        for lane in ("long-run", "campaigns", "search", "search-nightly"):
            with self.subTest(lane=lane):
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                shutil.rmtree(self.dir / "install", ignore_errors=True)
                self.pids.unlink(missing_ok=True)
                self.native_install("x86-64-v2")
                self.assertEqual(self.cancel(lane, self.commands[lane]), [])
                self.assertIn("SPDK 25.5.1 at spdk-commit", self.pins_written())
                credit = subprocess.run([sys.executable, "scripts/verify-receipts.py", "credit", "--job", lane,
                                         "--evidence", str(self.dir / "evidence")], cwd=ROOT, env=self.env,
                                        capture_output=True, text=True, timeout=120)
                self.assertIn("timeout", {refusal["code"] for refusal in json.loads(credit.stdout)["refusals"]}, credit.stdout)

    @unittest.skipUnless(platform.machine() == "x86_64", "the stub install records x86_64 flags")
    def test_preflight_lists_the_archives_in_byte_order_under_a_collating_locale(self):
        spdk = ["libspdk_nvme.a", "libspdk_ut_mock.a", "libspdk_util.a"]
        rte = ["librte_eal.a"]
        self.native_install("x86-64-v2", archives=(*spdk, *rte))
        collating = "en_US.UTF-8"
        expanded = subprocess.run(["bash", "-c", "printf '%s\\n' libspdk_*.a"], cwd=self.dir / "install" / "lib",
                                  env=dict(os.environ, LC_ALL=collating), capture_output=True, text=True, check=True)
        if expanded.stdout.split() == sorted(spdk):
            self.skipTest(f"{collating} is unavailable or collates libspdk_ut_mock.a and libspdk_util.a in byte order")
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "preflight"], cwd=ROOT,
                              env=dict(self.env, STUB_EXIT="0", LC_ALL=collating),
                              capture_output=True, text=True, timeout=120)
        listing = (self.dir / "evidence" / "native-archives.txt").read_text()
        self.assertEqual([line.split()[1] for line in listing.splitlines()], sorted(spdk) + sorted(rte), step.stderr)

    def test_the_loom_lane_builds_the_crate_that_holds_its_module(self):
        """The lane's version query and its two listings name the crate whose library target the module's
        inventory entry declares, so a module outside `kestrike` builds its own crate."""
        calls = self.dir / "cargo-calls"
        for module, crate in (("credit_model", "kestrike"), ("kept_model", "kept-threads")):
            with self.subTest(module):
                calls.unlink(missing_ok=True)
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                subprocess.run(["bash", "scripts/rust-lane.sh", "loom", module], cwd=ROOT,
                               env=dict(self.env, STUB_EXIT="0", STUB_ENV=str(calls)),
                               capture_output=True, text=True, timeout=60)
                lines = calls.read_text().splitlines()
                self.assertEqual([line for line in lines if " tree " in line],
                                 [f"encoded unset +1.99.0 tree --locked -p {crate} -i loom --target all --depth 0 --prefix none"])
                listings = [line for line in lines if " test " in line]
                self.assertEqual(listings, [
                    f"encoded unset +1.99.0 test --locked -p {crate} --lib --release {module} -- --list",
                    f"encoded unset +1.99.0 test --locked -p {crate} --lib --release {module} -- --list --ignored",
                ])

    def test_the_loom_lane_refuses_a_module_no_crate_holds(self):
        """A module the inventory does not declare has no crate, and the lane fails before it builds one."""
        calls = self.dir / "cargo-calls"
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "loom", "absent_model"], cwd=ROOT,
                              env=dict(self.env, STUB_EXIT="0", STUB_ENV=str(calls)),
                              capture_output=True, text=True, timeout=60)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("no crate holds Loom module absent_model", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertFalse([line for line in calls.read_text().splitlines() if " test " in line or " tree " in line])

    def test_the_loom_summary_reads_the_sources_of_the_modules_own_crate(self):
        """The summary states the bounds of the module's source in the crate that holds it and reads no file of
        that name in another crate."""
        fixture = self.dir / "checkout"
        for name in ("scripts/rust-lane.sh", "scripts/select-tests.py", "scripts/test-inventory.json",
                     "scripts/test-registry.json", "verification/obligations.json"):
            destination = fixture / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / name, destination)
        own = fixture / "crates/kept-threads/src/kept_model.rs"
        own.parent.mkdir(parents=True)
        own.write_text("fn bounded(preemptions: usize, kernel: impl Fn()) {\n"
                       "    model.preemption_bound = Some(preemptions);\n}\n"
                       "fn first() {\n    bounded(2, || {});\n}\nfn second() {\n    bounded(2, || {});\n}\n")
        other = fixture / "crates/kestrike/src/kept_model.rs"
        other.parent.mkdir(parents=True)
        other.write_text("fn decoy() {\n    loom::model(|| {});\n}\n")
        evidence = self.dir / "evidence"
        evidence.mkdir()
        (evidence / "report.json").write_text(json.dumps({
            "baseline": "0123456789abcdef0123456789abcdef01234567", "verdict": "credited", "reason": None,
            "targets": {"kept_model": {"listed": 9, "executed": 9, "observed_ignored": 0}},
        }))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "loom", "kept_model"],
                              cwd=fixture, env=self.env, capture_output=True, text=True)
        self.assertEqual(step.returncode, 0, step.stderr)
        summary = (self.dir / "summary.md").read_text()
        self.assertIn("### Loom kept_model: selection credited", summary)
        self.assertIn("preemption bounds: 2 at 2 sites\n", summary)
        self.assertFalse((evidence / "failure.txt").exists())

    def test_cancelled_loom_step_leaves_no_process(self):
        evidence = self.dir / "evidence"
        evidence.mkdir()
        (evidence / "exit.txt").write_text("0\n")
        # The loom steps read the matrix module from the job environment.
        self.assertIn("      MODULE: ${{ matrix.module }}\n", workflow_jobs(WORKFLOW.read_text())["loom"])
        self.assertEqual(self.cancel("loom", self.commands["loom"]), [])
        self.assertIn("- loom v0.7.2", self.pins_written())

    def test_the_loom_lane_builds_at_its_unit_count_and_names_it_in_its_pins(self):
        """The loom lane's release build of the library test target runs at `LIBRARY_TEST_UNITS` codegen units,
        whatever count the step's environment names, and `pins.txt`, which the lane's receipt binds, holds the
        count. The stub cargo fails the listing, the lane's first release build, and its environment is the one
        dumped last."""
        dump = self.dir / "cargo-env.txt"
        step = subprocess.run(
            ["bash", "scripts/rust-lane.sh", "loom", "credit_model"], cwd=ROOT,
            env=dict(self.env, STUB_EXIT="124", STUB_ENV_DUMP=str(dump), CARGO_PROFILE_RELEASE_CODEGEN_UNITS="1"),
            capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(step.returncode, 1, step.stderr)
        evidence = self.dir / "evidence"
        self.assertIn("list failed", (evidence / "failure.txt").read_text())
        build_env = env_dump(dump)
        self.assertEqual((build_env["RUSTFLAGS"], build_env["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"]), ("--cfg loom", "16"))
        self.assertIn("- release codegen units 16 (CARGO_PROFILE_RELEASE_CODEGEN_UNITS)\n", (evidence / "pins.txt").read_text())

    def test_every_tool_that_builds_the_library_test_target_in_release_names_one_unit_count(self):
        """The lanes' count is `LIBRARY_TEST_UNITS` of rust-lane.sh; the tag comparison's judge and the tools that
        rebuild a loom lane's executable each hold the same count. Every function of the lane script that hands
        Cargo `--release` sets the count on its build: each of them builds a test target that holds the image
        cache's module tree, the fuzz lanes' instrumented worker among them."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lanes = re.findall(r"^LIBRARY_TEST_UNITS=(\d+)$", script, re.M)
        self.assertEqual(len(lanes), 1, lanes)
        self.assertEqual(load("scan_tag_compare", ROOT / "scripts/scan-tag-compare.py").CODEGEN_UNITS, lanes[0])
        with self.subTest(script="reproduce-test.py"):
            self.assertEqual(load("reproduce_test", ROOT / "scripts/reproduce-test.py").LIBRARY_TEST_UNITS, lanes[0])
        # The orderings check is a Rust tool here, and its count is a constant of its pins module.
        pins = (ROOT / "crates/kestrike-tools/src/tools/weaken_orderings/pins.rs").read_text()
        with self.subTest(tool="weaken-orderings"):
            self.assertEqual(re.findall(r'^pub\(super\) const LIBRARY_TEST_UNITS: &str = "(\d+)";$', pins, re.M), lanes)
        releasing = {name: body for name, body in re.findall(r"^(\w+)\(\) \{\n(.*?)^\}$", script, re.M | re.S)
                     if re.search(r"\s--release\s", body)}
        self.assertEqual(sorted(releasing), ["campaign_fuzz", "loom", "tag_compare"])
        for name, body in releasing.items():
            with self.subTest(function=name):
                self.assertRegex(body, r'CARGO_PROFILE_RELEASE_CODEGEN_UNITS="?\$LIBRARY_TEST_UNITS\b')

    def test_every_documented_loom_command_names_the_lanes_unit_count(self):
        """A loom command that a manifest or a model's text gives builds what the loom lane builds: it sets
        the lane's codegen-unit count beside `--cfg loom`, since `--release` alone builds one unit."""
        units = re.findall(r"^LIBRARY_TEST_UNITS=(\d+)$", (ROOT / "scripts/rust-lane.sh").read_text(), re.M)
        self.assertEqual(len(units), 1, units)
        found = subprocess.run(["git", "grep", "-n", "-E", r'RUSTFLAGS="--cfg loom" .*cargo test .*--release', "--", "crates"],
                               cwd=ROOT, capture_output=True, text=True, check=True).stdout.splitlines()
        self.assertGreaterEqual(len(found), 14, found)
        for line in found:
            with self.subTest(line=line):
                self.assertIn(f'RUSTFLAGS="--cfg loom" CARGO_PROFILE_RELEASE_CODEGEN_UNITS={units[0]} cargo test ', line)

    def test_a_step_whose_command_returns_124_records_the_exit(self):
        # `deadline` returns 124 when its timer wins; the stub returns it directly.
        step = subprocess.run(
            ["bash", "scripts/rust-lane.sh", "loom", "credit_model"],
            cwd=ROOT, env=dict(self.env, STUB_EXIT="124"), capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(step.returncode, 1, step.stderr)
        evidence = self.dir / "evidence"
        self.assertIn("list failed", (evidence / "failure.txt").read_text())
        self.assertEqual((evidence / "exit.txt").read_text(), "124\n")

    def test_cancelled_miri_step_leaves_no_process(self):
        self.assertEqual(self.cancel("miri", self.commands["miri"]), [])
        self.assertIn("miri 0.1.0 (stub); MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance", self.pins_written())

    def test_a_failing_miri_id_leaves_its_failure_raw_output_and_replay(self):
        select = load("select_tests", ROOT / "scripts/select-tests.py")
        inventory = select.load_inventory(select.INVENTORY)["miri"]
        header = "     Running unittests src/lib.rs (/tmp/miri/debug/deps/kestrike-2d37337a438c04e5)"

        def listing(names):
            return "\n".join([header, *(f"{name}: test" for name in names), "", f"{len(names)} tests, 0 benchmarks", ""])

        failing = inventory["tests"][0]
        run = [header, f"running {len(inventory['tests'])} tests"]
        run += [f"test {name} ... {'FAILED' if name == failing else 'ok'}" for name in inventory["tests"]]
        run += ["", f"test result: FAILED. {len(inventory['tests']) - 1} passed; 1 failed; 0 ignored; 0 measured; "
                f"{len(inventory['ignored'])} filtered out; finished in 51.86s", ""]
        files = {"STUB_LIST": listing(inventory["tests"] + inventory["ignored"]), "STUB_IGNORED": listing(inventory["ignored"]),
                 "STUB_RUN": "\n".join(run)}
        ambient = {
            "MIRIFLAGS": "-Zmiri-disable-stacked-borrows", "MIRI_SYSROOT": "/elsewhere", "RUSTFLAGS": "--cfg x",
            "CARGO_ENCODED_RUSTFLAGS": "--cfg\x1fx", "CARGO_BUILD_RUSTFLAGS": "--cfg x",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": "--cfg x", "RUSTC_WRAPPER": "sccache",
            "RUSTC_WORKSPACE_WRAPPER": "sccache", "CARGO_PROFILE_DEV_DEBUG_ASSERTIONS": "false",
            "CARGO_BUILD_JOBS": "4", "CARGO_BUILD_TARGET": "x86_64-unknown-linux-gnu",
        }
        env = dict(self.env, **ambient, STUB_RUN_EXIT="101", RUNNER_TEMP=str(self.dir), STUB_ENV=str(self.dir / "cargo-env.txt"))
        for name, text in files.items():
            (self.dir / name).write_text(text)
            env[name] = str(self.dir / name)
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "miri"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=120)
        self.assertEqual(step.returncode, 1, step.stderr)
        evidence = self.dir / "evidence"
        recorded = (evidence / "miri-env.txt").read_text().splitlines()
        self.assertEqual(recorded[:2], ["CARGO_ENCODED_RUSTFLAGS=", "MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance"])
        self.assertRegex(recorded[2], rf"^MIRI_SYSROOT={re.escape(str(self.dir))}/miri-sysroot\.\w+$")
        self.assertEqual(len(recorded), 3, recorded)
        # An empty CARGO_ENCODED_RUSTFLAGS overrides config-file rustflags with an empty flag list.
        miri_calls = [line for line in (self.dir / "cargo-env.txt").read_text().splitlines() if " miri " in f" {line} "]
        self.assertEqual(len(miri_calls), 5, miri_calls)
        for call in miri_calls:
            self.assertTrue(call.startswith("encoded=[] "), call)
        self.assertIn("failed", (evidence / "failure.txt").read_text())
        self.assertIn(f"test {failing} ... FAILED", (evidence / "run.txt").read_text())
        self.assertEqual((evidence / "exit.txt").read_text(), "101\n")
        try:
            report = json.loads((evidence / "report.json").read_text())
        except (OSError, ValueError) as error:
            self.fail(f"the miri lane wrote no readable report.json: {error}")
        self.assertEqual(report["verdict"], "execution mismatch", report)
        replay = (evidence / "replay.txt").read_text().splitlines()
        self.assertEqual(len(replay), len(inventory["tests"]) + 1)
        self.assertTrue(replay[0].endswith(f"--exact {' '.join(inventory['tests'])} --test-threads=1"), replay[0])
        # The empty CARGO_ENCODED_RUSTFLAGS outranks RUSTFLAGS, CARGO_BUILD_RUSTFLAGS, target-scoped
        # rustflags and config files, so a replay from any shell compiles with the lane's flags.
        for line in replay:
            self.assertTrue(line.startswith('CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="-Zmiri-seed=0 -Zmiri-permissive-provenance" cargo +nightly-2026-07-27 miri test '), line)
        self.assertIn(
            f'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="-Zmiri-seed=0 -Zmiri-permissive-provenance" cargo +nightly-2026-07-27 miri test --locked -p kestrike '
            f"--lib -- --exact {failing} --test-threads=1",
            replay,
        )

    def test_a_miri_control_credits_only_its_declared_diagnostic_on_a_failing_exit(self):
        select = load("select_tests", ROOT / "scripts/select-tests.py")
        inventory = select.load_inventory(select.INVENTORY)["miri"]
        header = "     Running unittests src/lib.rs (/tmp/miri/debug/deps/kestrike-2d37337a438c04e5)"
        controls = [control["test"] for control in inventory["controls"]]

        def listing(names):
            return "\n".join([header, *(f"{name}: test" for name in names), "", f"{len(names)} tests, 0 benchmarks", ""])

        run = [header, f"running {len(inventory['tests'])} tests"]
        run += [f"test {name} ... ok" for name in inventory["tests"]]
        run += ["", f"test result: ok. {len(inventory['tests'])} passed; 0 failed; 0 ignored; 0 measured; "
                f"{len(inventory['ignored']) + len(controls)} filtered out; finished in 51.86s", ""]
        # The stub answers every control with one text, so the passing text names every declared diagnostic.
        diagnostics = [control["diagnostic"] for control in inventory["controls"]]
        named = "; ".join(diagnostics)
        for text, exit_code, passes in (
            (f"error: Undefined Behavior: {named}", 1, True),
            ("test result: ok. 1 passed; 0 failed", 0, False),
            ("error: Undefined Behavior: an unrelated use after free", 1, False),
            (f"error: Undefined Behavior: {named}\n"
             "deadline: cargo passed 10m; stopping it", 124, False),
        ):
            with self.subTest(text=text, exit_code=exit_code):
                files = {"STUB_LIST": listing(inventory["tests"] + inventory["ignored"] + controls),
                         "STUB_IGNORED": listing(inventory["ignored"]), "STUB_RUN": "\n".join(run), "STUB_CONTROL": text}
                env = dict(self.env, RUNNER_TEMP=str(self.dir), STUB_CONTROL_EXIT=str(exit_code))
                for name, content in files.items():
                    (self.dir / name).write_text(content)
                    env[name] = str(self.dir / name)
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "miri"], cwd=ROOT, env=env, capture_output=True,
                                      text=True, timeout=120)
                evidence = self.dir / "evidence"
                self.assertEqual(step.returncode, 0 if passes else 1, step.stderr)
                self.assertEqual((evidence / "control-1.txt").read_text().strip(), text)
                # A failing control stops the step at the first control.
                ran = controls if passes else controls[:1]
                rows = "".join(f"{control}\t{exit_code}\t{'found' if diagnostic in text else 'absent'}\n"
                               for control, diagnostic in zip(ran, diagnostics))
                self.assertEqual((evidence / "controls.txt").read_text(), rows)
                if not passes:
                    self.assertIn(f"the Miri control {controls[0]} exited {exit_code}", (evidence / "failure.txt").read_text())
                # A control the deadline stopped leaves the lane's exit record at 124, as a stopped step does, so the
                # receipt reads a timeout; any other control outcome keeps the judged corpus's exit.
                self.assertEqual((evidence / "exit.txt").read_text().strip(), "124" if exit_code == 124 else "0")
                replay = (evidence / "replay.txt").read_text().splitlines()
                self.assertTrue(replay[-1].endswith(f"--exact {ran[-1]} --test-threads=1"), replay[-1])

    def test_cancelled_sweep_step_leaves_no_process(self):
        self.assertEqual(self.cancel("sweep", self.commands["sweep"]), [])
        self.assertIn("MIRIFLAGS=-Zmiri-many-seeds=0..64 -Zmiri-permissive-provenance -Zthreads=1", self.pins_written())

    def test_a_failing_sweep_seed_leaves_its_one_seed_replay(self):
        select = load("select_tests", ROOT / "scripts/select-tests.py")
        inventory = select.load_inventory(select.INVENTORY)
        ignored, kernels = inventory["miri"]["ignored"], inventory["miri_sweep"]["tests"]
        header = "     Running unittests src/lib.rs (/tmp/miri/debug/deps/kestrike-2d37337a438c04e5)"

        def listing(names):
            return "\n".join([header, *(f"{name}: test" for name in names), "", f"{len(names)} tests, 0 benchmarks", ""])

        run = [header, "Trying seed: 0", "", f"running {len(kernels)} tests", *(f"test {name} ... ok" for name in kernels), "",
               f"test result: ok. {len(kernels)} passed; 0 failed; 0 ignored; 0 measured; {len(ignored)} filtered out; finished in 0.7s",
               "", "Trying seed: 1", "", f"running {len(kernels)} tests", f"test {kernels[0]} ... FAILED", "FAILING SEED: 1", ""]
        env = dict(self.env, STUB_RUN_EXIT="101", RUNNER_TEMP=str(self.dir))
        for name, text in {"STUB_LIST": listing(kernels + ignored), "STUB_IGNORED": listing(ignored), "STUB_RUN": "\n".join(run)}.items():
            (self.dir / name).write_text(text)
            env[name] = str(self.dir / name)
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "sweep"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=120)
        self.assertEqual(step.returncode, 1, step.stderr)
        evidence = self.dir / "evidence"
        self.assertTrue((evidence / "failure.txt").exists(), step.stderr)
        replay = (evidence / "replay.txt").read_text().splitlines()
        exact = f"cargo +nightly-2026-07-27 miri test --locked -p kestrike --lib -- --exact {' '.join(kernels)} --test-threads=1"
        self.assertEqual(replay, [
            f'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="-Zmiri-many-seeds=0..64 -Zmiri-permissive-provenance -Zthreads=1" {exact}',
            f'CARGO_ENCODED_RUSTFLAGS= MIRIFLAGS="-Zmiri-seed=1 -Zmiri-permissive-provenance" {exact}',
        ])
        try:
            report = json.loads((evidence / "report.json").read_text())
        except (OSError, ValueError) as error:
            self.fail(f"the sweep wrote no readable report.json: {error}")
        self.assertEqual(report["reason"], "seed 1 failed", report)

    def test_cancelled_rc11_step_leaves_no_process(self):
        libdir = self.dir / "herdlib"
        libdir.mkdir()
        for name in ("rc11.cat", "stdlib.cat"):
            (libdir / name).write_text("let x = 0\n")
        stub = self.dir / "bin" / "herd7"
        stub.write_text(
            "#!/usr/bin/env bash\n"
            'case "$1" in -version) echo "7.58, Rev: stub"; exit 0 ;; -libdir) echo "$HERD_LIBDIR"; exit 0 ;; esac\n'
            "trap 'echo \"$$\" >> \"$STUB_PIDS.stopped\"; sleep 1; exit 143' TERM\n"
            'echo "$$" >> "$STUB_PIDS"\n'
            "while :; do sleep 0.1; done\n"
        )
        stub.chmod(0o755)
        self.env["HERD_LIBDIR"] = str(libdir)
        self.assertEqual(self.cancel("rc11", self.commands["rc11"]), [])
        exit_file = self.dir / "evidence" / "exit.txt"
        self.assertEqual(exit_file.read_text(), "143\n")
        self.assertIn("- herd7 7.58, Rev: stub; sha256 ", (self.dir / "evidence" / "pins.txt").read_text())

    def genmc_toolchain(self, key=None):
        """Cache a provisioned-looking GenMC toolchain under this test's HOME and return its declaration and binary."""
        import hashlib

        def digest(path):
            return hashlib.sha256(Path(path).read_bytes()).hexdigest()

        recipe = ROOT / "verification/genmc/provision.sh"
        patches = sorted((ROOT / "verification/genmc/patches").glob("*.patch"))
        listing = "".join(f"{digest(path)}  {path.relative_to(ROOT)}\n" for path in [recipe, *patches])
        key = key or hashlib.sha256(f"nightly-2026-07-27\n{listing}".encode()).hexdigest()[:16]
        home = self.dir / "home"
        prefix = home / ".cache/kestrike-genmc" / key
        (prefix / "build/bin").mkdir(parents=True)
        binary = prefix / "build/bin/genmc"
        binary.write_text("#!/usr/bin/env bash\nexit 0\n")
        binary.chmod(0o755)
        std = prefix / "genmc-std"
        (std / "src").mkdir(parents=True)
        (std / "src/lib.rs").write_text("pub use std::*;\n")
        tree = hashlib.sha256(f"src/lib.rs\0{digest(std / 'src/lib.rs')}\n".encode()).hexdigest()
        library = prefix / "lib64/libLLVM.so.22.1"
        library.parent.mkdir()
        library.write_bytes(b"libLLVM\n")
        sysroot = self.dir / "rust/toolchains/nightly-2026-07-27-x86_64-unknown-linux-gnu"
        rustc = genmc_fixture.write_rustc(sysroot)
        try:
            expected = json.loads((ROOT / "verification/genmc/expected.json").read_text())
        except (OSError, ValueError) as error:
            self.fail(f"the GenMC declaration is unreadable: {error}")
        (prefix / "identity.json").write_text(json.dumps({
            "upstream": expected["upstream"], "llvm": expected["llvm"], "clang": "clang version 22.1.8",
            "rustc": dict(expected["rustc"], name="nightly-2026-07-27", toolchain=str(sysroot), sha256=digest(rustc)),
            "cxx": "g++ (GCC) 14.2.1 20250110 (Red Hat 14.2.1-7)",
            "patches": {path.name: digest(path) for path in patches}, "recipe": digest(recipe),
            "binary": {"path": str(binary), "sha256": digest(binary)}, "genmc_std": {"path": str(std), "tree": tree},
            "libllvm": {"path": str(library), "sha256": digest(library)},
        }))
        self.env["HOME"] = str(home)
        self.env["GENMC_PROFILE"] = "pr"
        self.env["STUB_LDD_LIBLLVM"] = str(library)
        self.rustc = rustc
        return expected, binary, digest

    @contextlib.contextmanager
    def genmc_std_link(self):
        """Restore the checkout's genmc-std link after a lane run relinks it."""
        link = ROOT / "verification/genmc/packages/genmc-std"
        original = os.readlink(link) if link.is_symlink() else None
        try:
            yield
        finally:
            link.unlink(missing_ok=True)
            if original:
                link.symlink_to(original)

    def test_cancelled_genmc_step_leaves_no_process(self):
        expected, binary, digest = self.genmc_toolchain()
        with self.genmc_std_link():
            self.assertEqual(self.cancel("genmc", self.commands["genmc"]), [])
        self.assertEqual((self.dir / "evidence" / "exit.txt").read_text(), "143\n")
        self.assertIn(f"- GenMC {expected['upstream']}; genmc sha256 {digest(binary)}", (self.dir / "evidence" / "pins.txt").read_text())

    def kani_toolchain(self):
        """Cache a provisioned-looking Kani under this test's HOME."""
        root = self.dir / "home/.cache/kestrike-kani/0.68.0"
        (root / "bin").mkdir(parents=True)
        (root / "bin/cargo-kani").write_text("#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\n")
        (root / "bin/cargo-kani").chmod(0o755)
        bundle = root / "home/kani-0.68.0"
        (bundle / "bin").mkdir(parents=True)
        for name in ("kani-compiler", "kani-driver", "cbmc"):
            (bundle / "bin" / name).write_text(f"{name}\n")
        (bundle / "rust-toolchain-version").write_text("nightly-2026-08-21-x86_64-unknown-linux-gnu")
        toolchain = self.dir / "home/.rustup/toolchains/nightly-2026-08-21-x86_64-unknown-linux-gnu"
        (toolchain / "bin").mkdir(parents=True)
        (toolchain / "bin/cargo").write_text("#!/usr/bin/env bash\n")
        (toolchain / "bin/cargo").chmod(0o755)
        (bundle / "toolchain").symlink_to(toolchain)
        (root / "home/complete").write_text("")
        self.env.update(HOME=str(self.dir / "home"), KANI="0.68.0", KANI_PROFILE="pr")

    def test_cancelled_kani_step_leaves_no_process(self):
        self.kani_toolchain()
        try:
            self.assertEqual(self.cancel("kani", self.commands["kani"]), [])
        finally:
            (ROOT / "crates/kestrike/kani-list.json").unlink(missing_ok=True)
        self.assertEqual((self.dir / "evidence" / "exit.txt").read_text(), "143\n")
        self.assertIn("- Kani Rust Verifier 0.68.0 (cargo plugin); cargo-kani sha256 ", (self.dir / "evidence" / "pins.txt").read_text())
        try:
            self.assertEqual(json.loads((self.dir / "evidence" / "cargo-config.json").read_text()), {})
        except (OSError, ValueError) as error:
            self.fail(f"the lane recorded no readable cargo configuration: {error}")

    def test_a_kani_setup_that_stopped_after_extracting_its_bundle_is_run_again(self):
        """The bundle's `rust-toolchain-version` lands before setup installs and links the toolchain."""
        root = self.dir / "home/.cache/kestrike-kani/0.68.0"
        for broken in ("complete", "toolchain"):
            with self.subTest(missing=broken):
                self.kani_toolchain()
                log = self.dir / "cargo-kani.log"
                log.unlink(missing_ok=True)
                (root / "bin/cargo-kani").write_text(
                    f"#!/usr/bin/env bash\necho \"$*\" >> {shlex.quote(str(log))}\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\n")
                if broken == "complete":
                    (root / "home/complete").unlink()
                else:
                    shutil.rmtree(self.dir / "home/.rustup")
                self.assertTrue((root / "home/kani-0.68.0/rust-toolchain-version").is_file())
                (self.dir / "run").write_text("installed\n")
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani", "pr"], cwd=ROOT, env=dict(self.env, STUB_RUN=str(self.dir / "run")),
                                      capture_output=True, text=True, timeout=120, check=False)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn("setup", log.read_text().splitlines(), "the incomplete install was reused")
                self.assertFalse((root / "home/kani-0.68.0/bin/cbmc").exists(), "the incomplete bundle survived the new setup")
                shutil.rmtree(root)
                shutil.rmtree(self.dir / "home/.rustup", ignore_errors=True)

    def test_the_kani_step_budget_holds_a_cold_provision_the_listing_and_the_scheduled_run(self):
        """The Kani step's `timeout` holds the provision's and the listing's deadlines, the scheduled total and five
        minutes, and no more: a measure, a factor, a deadline or a step edited alone, up or down, fails here."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        # The lane is its setup, which provisions, and its own body, which lists and runs.
        lane = "".join(script.split(f"\n{function}() {{", 1)[1].split("\n}\n", 1)[0] for function in ("kani_setup", "kani"))
        nested = [int(m) for m in re.findall(r"deadline (\d+)m ", lane)]
        factor = int(matched(r'KANI_TOTAL:-\$\(\((\d+) \* KANI_MEASURED_SECONDS\)\)s\}"\n  fi', lane).group(1))
        # The total's seconds in whole minutes, rounded up, as the step's budget counts them.
        nested.append(-(-factor * measured_run("KANI")[0] // 60))
        self.assertEqual(len(nested), 3, nested)
        budgets = [int(m) for m in re.findall(r"--kill-after=\d+s (\d+)m", workflow_jobs(WORKFLOW.read_text())["kani"])]
        self.assertEqual(budgets[1] - sum(nested), 5, (budgets, nested))

    def test_the_miri_step_budget_holds_the_setup_the_listings_the_corpus_and_the_controls(self):
        """The Miri step's `timeout` holds every deadline the lane may spend in sequence: the interpreter's setup,
        the two listings, the judged corpus and one control run per inventory control, with the same margin the
        Kani step keeps."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        setup = [int(m) for m in re.findall(r"deadline (\d+)m ", script.split("\ninterpreter() {", 1)[1].split("\n}\n", 1)[0])]
        lane = script.split("\nmiri() {", 1)[1].split("\n}\n", 1)[0]
        listing = int(matched(r'LIST=\(deadline (\d+)m ', lane).group(1))
        judged = int(matched(r"judge (\d+)m --cfg miri", lane).group(1))
        control = int(matched(r"deadline (\d+)m ", script.split("\nmiri_controls() {", 1)[1].split("\n}\n", 1)[0]).group(1))
        controls = len(json.loads((ROOT / "scripts/test-inventory.json").read_text())["miri"]["controls"])
        nested = [*setup, listing, listing, judged, *([control] * controls)]
        self.assertEqual(len(setup), 1, nested)
        self.assertGreaterEqual(controls, 1, nested)
        budgets = [int(m) for m in re.findall(r"--kill-after=\d+s (\d+)m", workflow_jobs(WORKFLOW.read_text())["miri"])]
        self.assertGreaterEqual(budgets[1] - sum(nested), 5, (budgets, nested))

    def test_the_asan_step_budget_holds_the_three_builds_the_listings_and_the_run(self):
        """The ASan step's `timeout` holds every deadline the lane may spend in sequence, the three build steps, the
        two listings and the judged run, with the margin the Kani and Miri steps keep, so a step that runs out of
        time ends at its own deadline, which names it, and the run is judged. The two build steps the measurement
        holds run under the lane's constant. The third, `build-failover`, runs under the minutes the lane reads
        from the measurement by `qualified-envelope.py minutes`, ahead of its envelope, and the case reads them
        there by the same rule: while the record holds no figure of that step the lane stops before it builds, and
        this case fails, since no budget stands on a build nobody measured."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nasan() {", 1)[1].split("\n}\n", 1)[0]
        minutes = {name: int(matched(rf"(?m)^ASAN_{name}_MINUTES=(\d+)$", script).group(1)) for name in ("BUILD", "LIST", "RUN")}
        builds = re.findall(r'\n  step (\S+) deadline "\$\{(\w+)\}m" ', lane)
        self.assertEqual(builds, [("build", "ASAN_BUILD_MINUTES"), ("build-net", "ASAN_BUILD_MINUTES"), ("build-failover", "failover")])
        read = '\n  failover=$(python3 scripts/qualified-envelope.py minutes asan build-failover) \\\n    || fail "'
        self.assertEqual(lane.count(read), 1, "the lane reads the third build's minutes from the measurement, or fails")
        self.assertLess(lane.index(read), lane.index("\n  envelope=$(python3 scripts/qualified-envelope.py asan "),
                        "a lane without the figure stops ahead of its envelope")
        self.assertEqual(re.findall(r"\bfailover=", lane), ["failover="], "the lane sets the third build's minutes there alone")
        self.assertIn('\n  LIST=(deadline "${ASAN_LIST_MINUTES}m" ', lane)
        self.assertTrue(lane.endswith('\n  judge "${ASAN_RUN_MINUTES}m" --cfg asan'), lane[-80:])
        self.assertEqual(len(re.findall(r"\bdeadline ", lane)), 4, "the lane's deadlines are its builds' and its listings'")
        envelope = load("qualified_envelope", ROOT / "scripts/qualified-envelope.py")
        try:
            failover = envelope.step_minutes(envelope.measurement(envelope.measurement_path("asan"), "asan"), "asan", "build-failover")
        except envelope.Refusal as refusal:
            self.fail(f"the step's budget stands on no measure of the third build: {refusal}")
        nested = [minutes["BUILD"]] * 2 + [failover] + [minutes["LIST"]] * 2 + [minutes["RUN"]]
        budgets = [int(m) for m in re.findall(r"--kill-after=\d+s (\d+)m", workflow_jobs(WORKFLOW.read_text())["asan"])]
        self.assertGreaterEqual(budgets[1] - sum(nested), 5, (budgets, nested))

    def test_the_asan_builds_take_the_job_count_their_measurement_was_taken_at(self):
        """A sanitized compiler of a target that holds Kestrike's module tree peaks near a runner's memory,
        and the process tree of a build step passes it where Cargo starts more compilers beside that one. Each
        of the three build steps therefore names the lane's own job count on its command line, which Cargo takes
        ahead of the `CARGO_BUILD_JOBS` the workflow gives every job, and the count is the one the committed
        measurement states for the build's seconds and peak."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nasan() {", 1)[1].split("\n}\n", 1)[0]
        jobs = re.findall(r"(?m)^ASAN_BUILD_JOBS=(\d+)$", script)
        self.assertEqual(jobs, ["2"])
        named = re.findall(r'\n  step (\S+) deadline "\$\{\w+\}m" "\$\{sanitized\[@\]\}" --jobs "\$ASAN_BUILD_JOBS" ', lane)
        self.assertEqual(named, ["build", "build-net", "build-failover"])
        measured = json.loads((ROOT / "verification/asan/measurement.json").read_text())
        self.assertEqual(measured.get("build_jobs"), int(jobs[0]))

    def test_the_asan_options_read_alike_in_the_lane_the_hardware_cases_and_the_guide(self):
        """The lane exports one `ASAN_OPTIONS` value, and its pin line and its replay line print that variable. The
        value keeps leak detection off and has the sanitizer's allocator return null for a size it refuses, as the
        system allocator does, so a test of a refused reservation sees the refusal and not the sanitizer's abort.
        The hardware cases of the native chain run their body in a child that refuses any other value, and the
        guide's reproduction bullet names the value for a rebuild in the lane's environment, so each of the two
        reads as the lane's export does."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nasan() {", 1)[1].split("\n}\n", 1)[0]
        options = matched(r'(?m)^  export RUSTFLAGS="\$ASAN_RUSTFLAGS" ASAN_OPTIONS=(\S+)$', lane).group(1)
        self.assertEqual(options, "detect_leaks=0:allocator_may_return_null=1")
        self.assertEqual(re.findall(r"ASAN_OPTIONS=(\S+)", lane), [options, '$ASAN_OPTIONS"', "%s"],
                         "the pin line and the replay line print the exported variable")
        real = (ROOT / "crates/kestrike/src/native/chain_tests/real.rs").read_text()
        self.assertEqual(re.findall(r'std::env::var\("ASAN_OPTIONS"\)\.as_deref\(\),\s*Ok\("([^"]*)"\)', real), [options])
        guide = " ".join((ROOT / "docs/agents/ci.md").read_text().split())
        self.assertIn(f"`ASAN_OPTIONS={options}`, as `scripts/rust-lane.sh asan` sets them.", guide)

    def test_the_contract_step_fails_a_run_that_selects_no_case(self):
        """A run whose filter selects no case exits 0, so the lane's guard on the contract case's passing line is
        what fails it; the guard passes the run that prints that line. Credit reads the same whole line in the bytes
        the receipt binds: a completed workspace receipt that binds the file is `missing-result` beside each file the
        guard fails and beside none the guard passes."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        guard = matched(r'^  grep [^\n]*"\$EVIDENCE/contract\.txt".*\n.*\n', script, re.M,
                        "the workspace lane guards the contract case's passing line")
        case = re.findall(r"^CONTRACT_CASE=(\S+)$", script, re.M)[0]
        verify = load("verify_receipts", ROOT / "scripts/verify-receipts.py")
        catalog, inventory = json.loads(verify.CATALOG.read_text()), json.loads((ROOT / "scripts/test-inventory.json").read_text())
        receipt = {"job": "workspace", "module": None, "revision": "0" * 40, "completion": "completed"}
        empty = "\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 41 filtered out\n"
        for name, text, code in (("no case", empty, 1), ("failed", f"test {case} ... FAILED\n", 1),
                                 ("a word behind the line", f"test {case} ... ok (cached)\n", 1),
                                 ("a longer case name", f"test outer::{case} ... ok\n", 1),
                                 ("carriage returns", f"test {case} ... ok\r\n", 1), ("no file", None, 1),
                                 ("passed", f"test {case} ... ok\n", 0)):
            with self.subTest(name), tempfile.TemporaryDirectory() as evidence:
                if text is not None:
                    Path(evidence, "contract.txt").write_bytes(text.encode())
                program = f'fail() {{ echo "$1" >&2; exit 1; }}\nCONTRACT_CASE={case}\nEVIDENCE={evidence}\n{guard.group(0)}'
                ran = subprocess.run(["bash", "-c", program], capture_output=True, text=True, timeout=30, check=False)
                self.assertEqual(ran.returncode, code, ran.stderr)
                bound = {} if text is None else {"contract.txt": hashlib.sha256(text.encode()).hexdigest()}
                refusals = verify.credit(catalog, {**receipt, "inputs": bound}, "workspace", None, receipt["revision"], evidence, inventory)[1]
                absent = [refusal["reason"] for refusal in refusals
                          if refusal["code"] == "missing-result" and "contract.txt" in refusal["reason"]]
                self.assertEqual(absent, [f"the protocol contract case {case} has no passing line in the contract.txt the receipt binds"] * code)

    def test_the_peak_bound_and_credit_give_one_verdict_on_each_peak_record(self):
        """The lane holds the library's test process to LIBRARY_PEAK_MIB in `peak-rss.txt`, and credit holds it to the
        same bound in the bytes of that file the receipt binds: a completed workspace receipt that binds the record is
        `missing-result`, under the line the lane's check prints, beside each record the lane's `peak_bound` fails and
        beside none it passes. Credit reads the bound and the pattern of the library's process in the lane's script,
        so it repeats neither. The records at the bound and one KiB over it part a bound of credit's that is not the
        lane's, and the record with another target's process over the bound a pattern of credit's that takes more than
        the library's process. The processes of `net_unit` and `failover_unit` run the library's unit tests of `net`
        and of `failover` and are held to the same bound: the records of each at the bound and one KiB over it part
        a list of patterns without that process's own. Each of the three processes needs a row of its own: the
        record that lacks the row of one, beside the rows of the other two, parts one pattern for two of them,
        which the row of either satisfies."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        body = script.split("\npeak_bound() {", 1)[1].split("\n}\n", 1)[0]
        mib = int(re.findall(r"^LIBRARY_PEAK_MIB=(\d+)$", script, re.M)[0])
        verify = load("verify_receipts", ROOT / "scripts/verify-receipts.py")
        catalog, inventory = json.loads(verify.CATALOG.read_text()), json.loads((ROOT / "scripts/test-inventory.json").read_text())
        receipt = {"job": "workspace", "module": None, "revision": "0" * 40, "completion": "completed"}
        no_peak = f"the library's test process has no peak within its bound of {mib} MiB in the peak-rss.txt the receipt binds"
        at, half = mib << 10, mib << 9
        row, net, failover = (f"{name}\texit 0\t{{}}\n".format for name in ("kestrike-0a1b", "net_unit-6a7b", "failover_unit-8c9d"))
        within, other = net(half) + failover(half), "sim_worker-4e5f\texit 0\t1024\n"
        records = (("half the bound", row(at >> 1) + within, 0), ("the bound", row(at) + within, 0),
                   ("one KiB over the bound", row(at + 1) + within, 1),
                   ("another process over the bound", row(at) + within + f"kestrike_bind-2c3d\texit 0\t{at + 1}\n", 0),
                   ("a second row of the library over the bound", row(at) + within + f"kestrike-4e5f\texit 0\t{at + 1}\n", 1),
                   ("the process of net_unit at the bound", row(half) + net(at) + failover(half), 0),
                   ("the process of net_unit over the bound", row(half) + net(at + 1) + failover(half), 1),
                   ("the process of failover_unit at the bound", row(half) + net(half) + failover(at), 0),
                   ("the process of failover_unit over the bound", row(half) + net(half) + failover(at + 1), 1),
                   ("no row of the library", within + other, 1),
                   ("no row of net_unit", row(half) + failover(half) + other, 1),
                   ("no row of failover_unit", row(half) + net(half) + other, 1), ("an empty record", "", 1),
                   ("a row cut short", within + row(at)[:-1], 1), ("a negative peak", row(-1) + within, 1),
                   ("carriage returns", (row(at) + within).replace("\n", "\r\n"), 1),
                   ("bytes that are no UTF-8", (row(at) + within).encode() + b"\xff\xfe\texit 0\t1\n", 1), ("no file", None, 1))
        processes = matched(r"(?m)^UNIT_TEST_PROCESSES=\([^()]+\)$", script).group(0)
        for name, record, code in records:
            with self.subTest(name), tempfile.TemporaryDirectory() as evidence:
                data = record.encode() if isinstance(record, str) else record
                if data is not None:
                    Path(evidence, "peak-rss.txt").write_bytes(data)
                program = (f'fail() {{ echo "$1"; exit 1; }}\nsummary() {{ echo "${{1#- }}"; }}\n'
                           f"EVIDENCE={shlex.quote(evidence)}\nLIBRARY_PEAK_MIB={mib}\n{processes}\npeak_bound() {{{body}\n}}\npeak_bound\n")
                judged = subprocess.run(["bash", "-c", program], cwd=ROOT, capture_output=True, text=True, timeout=60,
                                        check=False)
                self.assertEqual((judged.returncode, judged.stderr), (code, ""), judged.stdout)
                bound = {} if data is None else {"peak-rss.txt": hashlib.sha256(data).hexdigest()}
                refusals = verify.credit(catalog, {**receipt, "inputs": bound}, "workspace", None, receipt["revision"], evidence, inventory)[1]
                over = [refusal["reason"] for refusal in refusals
                        if refusal["code"] == "missing-result" and "peak-rss.txt the receipt binds" in refusal["reason"]]
                # The lane prints a line for each process it finds within the bound and ends at the first it does not,
                # whose line is credit's reason.
                said = judged.stdout.rstrip("\n").rpartition("\n")[2]
                self.assertEqual(over, [no_peak if data is None else f"{no_peak}: {said}"] * code)

    def test_the_compiler_bound_fails_a_build_step_on_two_jobs_and_states_its_figure_on_another_count(self):
        """The lane starts each build step's Cargo through the peak runner and holds the step's largest process, the
        compiler of a target that holds the whole module tree, to COMPILER_PEAK_MIB, which stands under a build
        runner's memory maximum. On two Cargo jobs, the workflow's count, a step at the bound passes with its figure,
        and a step one KiB over it, a step whose record holds no row and a step with no record fail the lane with the
        check's line; the steps behind a failed one are not read. On another count, and with the count unset, the
        lane states each figure beside the count and passes."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        body = script.split("\ncompiler_bound() {", 1)[1].split("\n}\n", 1)[0]
        mib = int(matched(r"(?m)^COMPILER_PEAK_MIB=(\d+)$", script).group(1))
        self.assertLess(mib, 12 << 10, "the bound stands under a build runner's memory maximum of 12 GiB")
        at, row = mib << 10, "cargo\texit 0\t{}\n".format
        said = "the largest process of the {} step, cargo (exit 0) peaked at {} MiB resident, {} its bound of " + f"{mib} MiB"
        no_row = "no peak resident memory recorded for a test process named cargo in second-peak.txt"
        # Each case: the records of the steps `first` and `second`, and the line the check prints for each, with
        # whether it fails; the line of a missing record ends with the operating system's reason.
        cases = (("at the bound", {"first": row(at >> 1), "second": row(at)},
                  [(said.format("first", mib >> 1, "within"), False), (said.format("second", mib, "within"), False)]),
                 ("one KiB over the bound", {"first": row(at + 1), "second": row(at)},
                  [(said.format("first", mib + 1, "above"), True), (said.format("second", mib, "within"), False)]),
                 ("a record with no row of Cargo", {"first": row(at), "second": "rustc\texit 0\t1024\n"},
                  [(said.format("first", mib, "within"), False), (no_row, True)]),
                 ("no record", {"first": row(at)},
                  [(said.format("first", mib, "within"), False), ("no peak resident memory recorded: ", True)]))
        for jobs in ("2", "8", None):
            for name, records, lines in cases:
                with self.subTest(name, jobs=jobs), tempfile.TemporaryDirectory() as evidence:
                    for step, record in records.items():
                        Path(evidence, f"{step}-peak.txt").write_text(record)
                    program = (f'fail() {{ echo "$1"; exit 1; }}\nsummary() {{ echo "summary: ${{1#- }}"; }}\n'
                               f"EVIDENCE={shlex.quote(evidence)}\nCOMPILER_PEAK_MIB={mib}\n"
                               f"compiler_bound() {{{body}\n}}\ncompiler_bound first second\n")
                    env = {key: value for key, value in os.environ.items() if key != "CARGO_BUILD_JOBS"}
                    if jobs:
                        env["CARGO_BUILD_JOBS"] = jobs
                    judged = subprocess.run(["bash", "-c", program], cwd=ROOT, env=env, capture_output=True, text=True,
                                            timeout=60, check=False)
                    failing = [fails for _, fails in lines]
                    # On two jobs the lane ends at the first failing step; on another count it reads every step.
                    read = lines[:failing.index(True) + 1] if jobs == "2" and any(failing) else lines
                    ran = f"; the bound is judged on two Cargo jobs, and this build ran on {jobs or 'a count Cargo chose'}"
                    self.assertEqual((judged.returncode, judged.stderr), (int(jobs == "2" and any(failing)), ""), judged.stdout)
                    # A step the lane does not fail prints its line twice, in the lane's output and in its summary;
                    # a step it fails prints the one line of the failure.
                    printed = judged.stdout.splitlines()
                    failed = jobs == "2" and any(failing)
                    logged = [line for line in printed if not line.startswith("summary: ")]
                    self.assertEqual([f"summary: {line}" for line in (logged[:-1] if failed else logged)],
                                     [line for line in printed if line.startswith("summary: ")], judged.stdout)
                    printed = logged
                    self.assertEqual(len(printed), len(read), judged.stdout)
                    for line, (expected, fails) in zip(printed, read):
                        self.assertTrue(line.startswith(expected), judged.stdout)
                        self.assertEqual(line.endswith(ran), fails and jobs != "2", judged.stdout)
                        if not expected.endswith(": "):
                            self.assertEqual(line.removesuffix(ran), expected, judged.stdout)

    def test_the_workspace_step_budget_holds_the_lints_the_builds_the_listings_the_suite_the_census_and_the_contract(self):
        """The workspace step's `timeout` holds every deadline the lane may spend in sequence, with the margin the
        Kani and Miri steps keep, so an overrun stops at the step's own deadline and names that step. The four
        build steps stand between the lints and the listings, each of the first three naming one target that compiles
        Kestrike's module tree and the fourth the whole selection, so no two of those targets compile at once
        and the listings find every unit built. The deadlines counted in seconds are among them: the unheld case's
        step and the probe of the suite's hold, which the lane runs between the listings and the suite. The protocol
        contract case runs last, under its own cfg and target directory, and the lane requires its passing line."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nworkspace() {", 1)[1].split("\n}\n", 1)[0]
        named = re.findall(r"step (\S+) deadline (\d+)m ", lane)
        steps = [int(minutes) for _, minutes in named]
        listings = [int(m) for m in re.findall(r"LIST=\(deadline (\d+)m ", lane)]
        judged = [int(m) for m in re.findall(r"judge (\d+)m --cfg ordinary", lane)]
        self.assertEqual((len(listings), len(judged)), (1, 1), lane)
        nested = [*steps, *listings, *listings, *judged]
        self.assertEqual([name for name, _ in named],
                         ["fmt", "check", "clippy", "build-worker", "build-net", "build-failover", "build", "census", "contract"],
                         nested)
        cargo = r'"\$\{STABLE_CARGO\[@\]\}" test --locked --workspace'
        # Each build step starts Cargo through the peak runner, which records the step's largest process in a file of
        # the step's own, and `compiler_bound` reads the four records ahead of the listings.
        recorded = r'env PEAK_RSS_RECORD="\$EVIDENCE/{}-peak\.txt" "\$\{{built\[@\]\}}"'
        self.assertRegex(lane, rf"\n  step clippy [^\n]*\n(?:  #[^\n]*\n)*"
                               rf"  built=\(python3 scripts/peak-rss\.py run {cargo} --no-run\)\n"
                               r'  rm -f "\$EVIDENCE/build-worker-peak\.txt" "\$EVIDENCE/build-net-peak\.txt" '
                               r'"\$EVIDENCE/build-failover-peak\.txt" \\\n    "\$EVIDENCE/build-peak\.txt"\n'
                               rf"  step build-worker deadline \d+m {recorded.format('build-worker')} --test sim_worker\n"
                               rf"  step build-net deadline \d+m {recorded.format('build-net')} --test net_unit\n"
                               rf"  step build-failover deadline \d+m {recorded.format('build-failover')} --test failover_unit\n"
                               rf"  step build deadline \d+m {recorded.format('build')} --message-format=json-render-diagnostics\n"
                               r"  compiler_bound build-worker build-net build-failover build\n"
                               r"""  record=\$\(python3 -c '[^']*' "\$EVIDENCE/build\.txt"\) \\\n    \|\| fail "[^\n]*"\n"""
                               r"""  cp -p --remove-destination "\$record" "\$EVIDENCE/build-record\.d" \\\n    \|\| fail "[^\n]*"\n"""
                               r"""  summary "[^\n]*"\n  record=\$EVIDENCE/build-record\.d\n"""
                               rf"  LIST=\(deadline \d+m {cargo}\)\n  listings --cfg ordinary\n")
        manifest = (ROOT / "crates/kestrike/Cargo.toml").read_text()
        trees = re.findall(r'(?m)^name = "(\w+)"\npath = "src/\w+\.rs"$', manifest)
        self.assertEqual(trees, ["sim_worker", "net_unit", "failover_unit"],
                         "each test target whose root is a file of the library's sources builds in a step of its own")
        self.assertRegex(lane, r"\n  listings --cfg ordinary\n  unheld_case\n  suite_hold\n")
        self.assertEqual(re.findall(r"\bdeadline \d+s ", lane), [], "the lane's own lines count their deadlines in minutes")
        helpers = {name: script.split(f"\n{name}() {{", 1)[1].split("\n}\n", 1)[0] for name in ("unheld_case", "suite_hold")}
        seconds = {name: [int(s) for s in re.findall(r"\bdeadline (\d+)s ", body)] for name, body in helpers.items()}
        self.assertEqual({name: len(found) for name, found in seconds.items()}, {"unheld_case": 1, "suite_hold": 1}, seconds)
        self.assertEqual([re.findall(r"\bdeadline \d+m ", body) for body in helpers.values()], [[], []])
        self.assertRegex(lane, r"judge \d+m --cfg ordinary\n(?:  #[^\n]*\n)*  step census ", "the census self-test runs after the suite's evidence is written")
        contract = lane.split("  step contract ", 1)[1]
        self.assertIn('RUSTFLAGS="--cfg protocol_contract"', contract)
        self.assertIn('CARGO_TARGET_DIR="$CARGO_TARGET_DIR-contract"', contract)
        self.assertIn('-- --exact "$CONTRACT_CASE"', contract)
        self.assertIn('grep -qxF "test $CONTRACT_CASE ... ok" "$EVIDENCE/contract.txt"', contract)
        cases = re.findall(r"^CONTRACT_CASE=(\S+)$", script, re.M)
        self.assertEqual(len(cases), 1, cases)
        self.assertIn(f'"{cases[0]}"', (ROOT / "crates/kestrike/src/worker_contract.rs").read_text())
        budgets = [int(m) for m in re.findall(r"--kill-after=\d+s (\d+)m", workflow_jobs(WORKFLOW.read_text())["workspace"])]
        spent = sum(nested) * 60 + sum(sum(found) for found in seconds.values())
        self.assertGreaterEqual(budgets[1] * 60 - spent, 5 * 60, (budgets, nested, seconds))

    def test_the_workspace_lane_s_first_cargo_step_and_the_reach_build_refuse_a_lock_file_the_manifests_have_outgrown(self):
        """`check` is the workspace lane's first step that resolves the dependencies, and it runs under `--locked`:
        where a manifest asks for more than the tracked Cargo.lock holds, Cargo ends that step with an error and
        writes no lock file, so such a head fails the lane. A `check` that passes leaves the later steps of the lane
        the same resolution, which they read and do not write. The build of verification/reach/measure.sh runs under
        `--locked` too, so it ends ahead of the first batch and leaves the tracked file as it is."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nworkspace() {", 1)[1].split("\n}\n", 1)[0]
        cargo = re.findall(r'"\$\{STABLE_CARGO\[@\]\}" ([^\n]*)', lane)
        self.assertEqual(cargo[:2], ["fmt --all -- --check", "check --locked --workspace"], cargo)
        measure = (ROOT / "verification/reach/measure.sh").read_text()
        self.assertEqual(re.findall(r"\bcargo build [^|\n]*", measure),
                         ["cargo build --locked --release -p campaign-supervisor --message-format=json-render-diagnostics "])

    # The seconds the listing cases give one minute of a cut deadline. At ten, a stand-in listing has 20 s of wall
    # clock to print its one case, so a host under a load that holds a starting process back by seconds still ends
    # a sound listing inside its deadline. The case of the long build then takes about 22 s and the case of the
    # hanging listing about 20 s.
    LISTING_MINUTE = 10

    def listing_limits(self):
        """The workspace lane's lines between its clippy step and its `listings`, cut from scripts/rust-lane.sh, and the
        minutes of the listing's deadline they set."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nworkspace() {", 1)[1].split("\n}\n", 1)[0]
        lines = matched(r"(?s)\n  step clippy [^\n]*\n(.*?\n)  listings --cfg ordinary\n", lane).group(1)
        return lines, int(matched(r"(?m)^  LIST=\(deadline (\d+)m ", lines).group(1))

    def listing_lane(self, compile_seconds, hang=False):
        """Run the workspace lane's lines between its clippy step and its `listings`, then the lines of `listings`
        ahead of the listing judge, all cut from scripts/rust-lane.sh under the lane's stop handler, with each
        minute of a deadline read as `LISTING_MINUTE` seconds. The stand-in Cargo compiles as Cargo does: the first
        command of a selection, the arguments ahead of `--no-run` or `--`, takes `compile_seconds` and leaves the
        selection built, and a later command of that selection compiles nothing. Behind the compile a `--no-run`
        command ends, a listing prints one case and a listing of the ignored cases prints none. With `hang`, the
        listing prints nothing until it is stopped. The lines have two minutes beyond the compile, so a listing
        that compiles past its deadline ends as the lane ends it. The build steps start the stand-in through the
        peak runner, as the lane's do, and `compiler_bound` reads their records on two Cargo jobs. Return the
        lane's end, the evidence directory, the stand-in's command lines in order and the seconds the lines took.
        The lines also state their own seconds: at their end, however they end, their shell writes its `SECONDS`
        to the file `seconds` beside the evidence directory."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lines, _ = self.listing_limits()
        listed = matched(r"(?s)\nlistings\(\) \{\n(.*?\n)  python3 scripts/select-tests\.py listing ", script).group(1)
        functions = "".join(f"{name}() {{" + script.split(f"\n{name}() {{", 1)[1].split("\n}\n", 1)[0] + "\n}\n"
                            for name in ("stop_group", "on_signal", "deadline", "fail", "summary", "step", "compiler_bound"))
        cut = "".join(line for line in (lines + listed).splitlines(keepends=True) if not line.lstrip().startswith("#"))
        scaled, replaced = re.subn(r"\bdeadline (\d+)m ",
                                   lambda minutes: f"deadline {int(minutes.group(1)) * self.LISTING_MINUTE}s ", cut)
        self.assertEqual(replaced, cut.count("deadline "), "every deadline of the cut lines is a count of minutes")
        bound = matched(r"(?m)^COMPILER_PEAK_MIB=\d+$", script).group(0)
        program = (f'set -Eeuo pipefail\nmkdir -p "$EVIDENCE"\nSTABLE_CARGO=(cargo "+$STABLE")\n{bound}\nCHILD= TIMER= STARTING=\n'
                   f"trap 'echo \"$SECONDS\" > \"$EVIDENCE/../seconds\"' EXIT\n"
                   f"{functions}trap on_signal TERM INT\n{scaled}" 'printf "%s" "$record" > "$EVIDENCE/given.txt"\n')
        state = self.dir / "stand-in"
        state.mkdir()
        self.record.parent.mkdir()
        self.record.write_text("the library's dependency file\n")
        os.utime(self.record, ns=(10**18, 10**18))
        (self.dir / "bin/cargo").write_text(textwrap.dedent(f"""\
            #!/usr/bin/env bash
            state={shlex.quote(str(state))}
            printf '%s\\n' "$*" >> "$state/calls"
            selection=()
            for argument; do
              case $argument in --no-run | --) break ;; esac
              selection+=("$argument")
            done
            built=$state/built-$(printf '%s' "${{selection[*]}}" | sha256sum | cut -c1-16)
            if [ ! -e "$built" ]; then
              echo "   Compiling member v0.1.0"
              sleep {compile_seconds}
              touch "$built"
            fi
            case " $* " in *" --message-format=json-render-diagnostics "*) printf '%s\\n' {" ".join(map(shlex.quote, self.MESSAGES))} ;; esac
            echo "    Finished the test profile"
            case " $* " in
              *" --no-run "*) exit 0 ;;
              *" -- --list --ignored "*) printf '\\n0 tests, 0 benchmarks\\n'; exit 0 ;;
              *" -- --list "*)
                while [ {int(hang)} = 1 ]; do sleep 0.1; done
                printf 'member::a_case: test\\n\\n1 test, 0 benchmarks\\n'; exit 0 ;;
            esac
            echo "unexpected cargo $*" >&2; exit 97
            """))
        began = time.monotonic()
        ran = subprocess.run(["bash", "-c", program], cwd=ROOT, env=dict(self.env, CARGO_BUILD_JOBS="2"), capture_output=True,
                             text=True, timeout=compile_seconds + 120, check=False)
        spent = time.monotonic() - began
        calls = (state / "calls").read_text().splitlines() if (state / "calls").exists() else []
        return ran, self.dir / "evidence", calls, spent

    # The stand-in's command lines of the lane's four build steps, in the lane's order.
    BUILDS = ("test --locked --workspace --no-run --test sim_worker", "test --locked --workspace --no-run --test net_unit",
              "test --locked --workspace --no-run --test failover_unit",
              "test --locked --workspace --no-run --message-format=json-render-diagnostics")

    @property
    def record(self):
        """The dependency file beside the library that the stand-in Cargo's messages name."""
        return self.dir / "deps/kestrike-0123abcd.d"

    @property
    def MESSAGES(self):
        """Under `--message-format=json-render-diagnostics` the stand-in Cargo prints three artifact messages: another
        crate's library, the kernel crate's library built outside `cfg(test)`, and a test build of that library."""
        deps = self.record.parent
        return [json.dumps({"reason": "compiler-artifact", "target": {"name": name, "kind": ["lib"]}, "profile": {"test": test},
                            "filenames": [f"{deps}/lib{name}-{digits}.rlib", f"{deps}/lib{name}-{digits}.rmeta"]})
                for name, test, digits in (("libc", False, "89ab"), ("kestrike", False, "0123abcd"), ("kestrike", True, "4567"))]

    def test_a_build_longer_than_the_listing_s_deadline_passes_the_workspace_lane_s_listings(self):
        """A runner whose target directory holds no test binary compiles them all in the first Cargo commands that
        need one. The lane gives that compile steps of its own, the four build steps, each under a deadline of its
        own, so the listing's deadline bounds a listing and nothing else: with a compile that takes two seconds
        longer than the listing's deadline, the lane's lines pass, the compile's output is in the file of the first
        build step, which meets the selection unbuilt, and each listing holds the lines of a listing that compiled
        nothing. The build steps name the listing's selection, so the listing finds it built. Each build step
        leaves its peak record, one row of the stand-in Cargo, and the summary holds a line of `compiler_bound` for
        each."""
        _, minutes = self.listing_limits()
        stable = self.env["STABLE"]
        ran, evidence, calls, _ = self.listing_lane(minutes * self.LISTING_MINUTE + 2)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertEqual(calls, [*(f"+{stable} {build}" for build in self.BUILDS), f"+{stable} test --locked --workspace -- --list",
                                 f"+{stable} test --locked --workspace -- --list --ignored"])
        finished = "    Finished the test profile\n"
        self.assertEqual((evidence / "build-worker.txt").read_text(), "   Compiling member v0.1.0\n" + finished)
        self.assertEqual([(evidence / f"{step}.txt").read_text() for step in ("build-net", "build-failover", "build")],
                         [finished, finished, "".join(f"{message}\n" for message in self.MESSAGES) + finished])
        for step in ("build-worker", "build-net", "build-failover", "build"):
            self.assertRegex((evidence / f"{step}-peak.txt").read_text(), r"\Acargo\texit 0\t\d+\n\Z")
        self.assertRegex((self.dir / "summary.md").read_text(),
                         r"\A(- the largest process of the build(-worker|-net|-failover)? step, cargo \(exit 0\) peaked at \d+ MiB resident, "
                         r"within its bound of \d+ MiB\n){4}"
                         r"- the suite's run of `weaken-orderings check` on the checkout is given build-record\.d in the evidence, "
                         rf"a copy that keeps the time of the build record {re.escape(str(self.record))}\n\Z")
        self.record.write_text("another checkout's build\n")
        copy = evidence / "build-record.d"
        self.assertEqual((copy.read_text(), copy.stat().st_mtime_ns), ("the library's dependency file\n", 10**18))
        self.assertEqual((evidence / "given.txt").read_text(), str(copy), "the lane's lines leave the copy's path for the suite's run")
        self.assertEqual((evidence / "list.txt").read_text(), finished + "member::a_case: test\n\n1 test, 0 benchmarks\n")
        self.assertEqual((evidence / "ignored.txt").read_text(), finished + "\n0 tests, 0 benchmarks\n")
        self.assertFalse((evidence / "exit.txt").exists(), "no step reached its deadline")

    def test_a_listing_that_hangs_behind_the_build_fails_at_the_listing_s_own_deadline(self):
        """The listing's deadline stays the bound of a listing: shorter than the build's, and what stops a listing
        that prints nothing. Behind a build that compiles at once, a listing that hangs fails the lane at the
        listing's deadline, which its last line names, well inside the build's; the exit record is the deadline's
        124, the reason names the listing, and no process of the listing remains. The lines take the listing's
        deadline or longer and less than the build's: the room between the two is the build's minutes less the
        listing's at LISTING_MINUTE seconds each, and a host loses it where the four build steps that compile
        nothing and the stop of the listing take that long."""
        lines, minutes = self.listing_limits()
        stable = self.env["STABLE"]
        build_minutes = int(matched(r"(?m)^  step build deadline (\d+)m ", lines).group(1))
        self.assertLess(minutes, build_minutes, "the listing's deadline is shorter than the build's")
        limit, build = minutes * self.LISTING_MINUTE, build_minutes * self.LISTING_MINUTE
        ran, evidence, calls, spent = self.listing_lane(0, hang=True)
        reason = "list failed; see list.txt in the evidence"
        self.assertEqual(ran.returncode, 1, ran.stdout + ran.stderr)
        self.assertEqual(calls, [*(f"+{stable} {build}" for build in self.BUILDS), f"+{stable} test --locked --workspace -- --list"])
        self.assertEqual((evidence / "list.txt").read_text(),
                         f"    Finished the test profile\ndeadline: cargo passed {limit}s; stopping it\n")
        self.assertEqual(ran.stdout.splitlines()[-1], f"::error::{reason}")
        self.assertEqual((evidence / "failure.txt").read_text(), f"{reason}\n")
        self.assertEqual((evidence / "exit.txt").read_text(), "124\n")
        self.assertGreaterEqual(spent, limit)
        self.assertLess(spent, build, "the listing was stopped at its own deadline, not at the build's")
        self.await_untracked()
        self.assertEqual(tracked(self.marker), [], "a process of the stopped listing outlived the lane's lines")

    def test_a_step_states_the_seconds_it_took_beside_its_deadline(self):
        """A step's deadline holds a multiple of the step's measured run on the runner class that runs the lane, and a
        step's own output stays in its evidence file, so the lane's output, which a job's log keeps, is where that
        measure has to stand. Behind its command, `step` writes its name and the whole seconds the command took: a
        command of five seconds states five or more, and the figures of all five steps together are no more than
        the seconds the lines state of themselves at their end, so the figure is the step's own and not the lane's.
        Seconds counted from the lines' start are more: each step behind the first would hold the first one's five
        again. The case compares the shell's own figures and reads no clock, so a host on which a step that ends
        at once takes five seconds or more fails no sound lane. Where the command is `deadline`, the line names
        the limit it ran under, behind `--drain` too, and a step of no deadline that follows one names none. A step
        that fails states its seconds ahead of the tail of its file, and a step its deadline stopped states them
        beside that deadline."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        functions = "".join(f"{name}() {{" + script.split(f"\n{name}() {{", 1)[1].split("\n}\n", 1)[0] + "\n}\n"
                            for name in ("stop_group", "drain_group", "on_signal", "deadline", "fail", "step"))
        program = (f'set -Eeuo pipefail\nmkdir -p "$EVIDENCE"\nCHILD= TIMER= STARTING=\n{functions}trap on_signal TERM INT\n'
                   "trap 'echo \"lines took $SECONDS s\"' EXIT\n"
                   "step slept sleep 5\nstep bounded deadline 20s true\nstep plain true\n"
                   "step drained deadline --drain 30s true\nstep stopped deadline 1s sleep 60\n")
        ran = subprocess.run(["bash", "-c", program], cwd=ROOT, env=self.env, capture_output=True, text=True, timeout=120,
                             check=False)
        self.assertEqual((ran.returncode, ran.stderr), (1, ""), ran.stdout)
        lines = ran.stdout.splitlines()
        self.assertEqual(len(lines), 8, ran.stdout)
        forms = (r"slept took (\d+) s", r"bounded took (\d+) s of its 20s deadline", r"plain took (\d+) s",
                 r"drained took (\d+) s of its 30s deadline", r"stopped took (\d+) s of its 1s deadline")
        seconds = [int(matched(rf"\A{form}\Z", line, message=ran.stdout).group(1)) for form, line in zip(forms, lines)]
        self.assertGreaterEqual(seconds[0], 5, "the step's figure holds its command's five seconds")
        whole = int(matched(r"\Alines took (\d+) s\Z", lines[7], message=ran.stdout).group(1))
        self.assertLessEqual(sum(seconds), whole, "a step states its own seconds")
        self.assertGreaterEqual(seconds[4], 1, "the stopped step's figure holds its deadline")
        self.assertEqual(lines[5:7], ["deadline: sleep passed 1s; stopping it",
                                      "::error::stopped failed; see stopped.txt in the evidence"])
        self.assertEqual((self.dir / "evidence/exit.txt").read_text(), "124\n")

    def test_the_workspace_lane_s_output_states_what_each_build_step_and_each_listing_took(self):
        """The workspace lane's build steps and listings run through `step`, so a job's log holds, for the runner that
        ran it, the seconds of each beside the deadline the lane's line sets: the figures a deadline of the lane is a
        multiple of. With a compile of five seconds the lane's output names the four build steps and the two
        listings in the lane's order, the first build step's figure holds the compile, and the figures of all six
        together are no more than the seconds the lines state of themselves at their end: a listing's seconds are
        a listing's. Seconds counted from the lines' start are more: each step behind the first build would hold
        the compile's five again. The case compares the shell's own figures and reads no clock, so a host on which
        a step that compiles nothing takes five seconds or more fails no sound lane."""
        lines, minutes = self.listing_limits()
        limits = {name: int(limit) * self.LISTING_MINUTE for name, limit in re.findall(r"(?m)^  step (\S+) deadline (\d+)m ", lines)}
        limits["list"] = limits["ignored"] = minutes * self.LISTING_MINUTE
        ran, _, _, _ = self.listing_lane(5)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        took = [matched(r"\A(\S+) took (\d+) s of its (\d+)s deadline\Z", line, message=ran.stdout).groups()
                for line in ran.stdout.splitlines() if " took " in line]
        self.assertEqual([(name, int(limit)) for name, _, limit in took],
                         [(name, limits[name]) for name in ("build-worker", "build-net", "build-failover", "build", "list", "ignored")],
                         ran.stdout)
        self.assertGreaterEqual(int(took[0][1]), 5, "the first build step's figure holds the compile")
        whole = int((self.dir / "seconds").read_text())
        self.assertLessEqual(sum(int(seconds) for _, seconds, _ in took), whole, "no later step states the compile again")

    def test_each_unit_test_of_the_kestrike_builds_in_exactly_one_target(self):
        """Kestrike's unit tests build as several test targets from one module tree: a test function goes to
        the `unit_test!` in scope where it stands, which names one group's root macro, and a root keeps a group's
        tests or drops them. A group no root keeps compiles in no target, and its tests pass every gate by not
        running; a group two roots keep runs twice. So every `unit_test!` of the tree hands its tests whole to one
        root macro, the tree's own `unit_test!` stands in `mod.rs` for the modules that define none, and of the roots
        that bring in the attribute exactly one keeps each group and every other drops it, under Clippy and outside
        it. A root's first item is the include of the module tree, whose first item is the guard of the aarch64
        build, so the attribute and the root macros stand behind the include: the tree names a root macro by its
        path, `$crate::NAME!`, and each root gives each macro that path with a `use`."""
        source = ROOT / "crates/kestrike/src"
        texts = {path: path.read_text() for path in sorted(source.rglob("*.rs"))}
        roots = {path.name: text for path, text in texts.items() if "\nextern crate unit_test_attribute;\n" in text}
        manifest = (ROOT / "crates/kestrike/Cargo.toml").read_text()
        harnessed = [name for name, tail in re.findall(r'(?m)^path = "src/(\w+\.rs)"\n(harness = false\n)?', manifest) if not tail]
        self.assertEqual(sorted(roots), sorted(["lib.rs", *harnessed]),
                         "the library's root and each harnessed test target of its sources bring in the attribute")
        groups = {}
        for path, text in texts.items():
            for body in re.findall(r"(?m)^ *macro_rules! unit_test \{\n(.*?)\n *\}$", text, re.S):
                handed = re.fullmatch(r" *\(\$\(\$test:tt\)\*\) => \{ \$crate::(\w+)! \{ \$\(\$test\)\* \} \};", body)
                self.assertTrue(handed, f"{path}: a `unit_test!` hands its tests whole to one root macro: {body!r}")
                groups.setdefault(handed.group(1), []).append(str(path.relative_to(source)))
        self.assertIn("mod.rs", [path for paths in groups.values() for path in paths],
                      "the tree's own `unit_test!` stands in mod.rs")
        # A test attribute written by its path goes around the attribute the roots bring in, so its test would
        # build in every target. The roots' own macros name the standard attribute so, and no other file does. The
        # listing judge holds a build to the same rule, whatever wrote the attribute: it reads the targets the
        # inventory names as the crate's `unit_tests`, which are the roots that bring in the attribute.
        around = {str(path.relative_to(source)): found for path, text in texts.items() if path.name not in roots
                  and (found := re.findall(r"#\[\s*(?:::)?(?:core|std)::prelude::\w+::test\s*\]", text))}
        self.assertEqual(around, {}, "a test attribute written by its path skips the tree's `#[test]`")
        inventory = json.loads((ROOT / "scripts/test-inventory.json").read_text())["ordinary"]["kestrike"]
        self.assertEqual(inventory["unit_tests"], ["kestrike", *(name.removesuffix(".rs") for name in harnessed)],
                         "the inventory names the library's target and each harnessed target of its sources as unit_tests")

        def holds(predicate, clippy):
            """Whether a `cfg` predicate of `test`, `clippy`, `all`, `any` and `not` holds in a test build."""
            predicate = predicate.strip()
            if predicate in ("test", "clippy"):
                return predicate == "test" or clippy
            operator, inner = re.fullmatch(r"(all|any|not)\((.*)\)", predicate, re.S).groups()
            parts, depth, start = [], 0, 0
            for at, char in enumerate(inner):
                depth += (char == "(") - (char == ")")
                if char == "," and not depth:
                    parts.append(inner[start:at])
                    start = at + 1
            values = [holds(part, clippy) for part in [*parts, inner[start:]] if part.strip()]
            return not values[0] if operator == "not" else all(values) if operator == "all" else any(values)

        keep = " #[::core::prelude::v1::test] $($test)* "
        for clippy in (False, True):
            for group in sorted(groups):
                kept = []
                for name, text in sorted(roots.items()):
                    found = re.findall(rf"(?m)^(?:#\[cfg\((.*)\)\]\n)?macro_rules! {group} \{{\n    \(\$\(\$test:tt\)\*\) => \{{(.*)\}};\n\}}$", text)
                    bodies = [body for predicate, body in found if not predicate or holds(predicate, clippy)]
                    self.assertEqual(len(bodies), 1, f"{name} defines {group}! once for clippy={clippy}: {found}")
                    self.assertIn(bodies[0], (keep, ""), f"{name} keeps the tests of {group}! as standard tests or drops them")
                    kept += [name] * (bodies[0] == keep)
                    # The tree names the macro by its path, which the root's `use` gives it, and the root's own
                    # items stand behind the include of the tree.
                    self.assertRegex(text, rf"(?m)^(?:#\[cfg\(test\)\]\n)?pub\(crate\) use {group};$",
                                     f"{name} gives {group}! the path the tree names it by")
                    self.assertLess(text.index('\n::core::include!("mod.rs");\n'), text.index("\nextern crate unit_test_attribute;\n"),
                                    f"{name} brings in the attribute behind the include of the module tree")
                self.assertEqual(len(kept), 1, f"exactly one root keeps the tests {groups[group]} hand to {group}! "
                                               f"for clippy={clippy}; these keep them: {kept}")

    def test_the_peak_runner_records_each_test_process_and_ends_as_it_ended(self):
        """scripts/peak-rss.py, as Cargo's target runner, records the binary's file name, its end and its peak
        resident KiB, and ends with the binary's exit status, or by the binary's own signal."""
        record = self.dir / "peak-rss.txt"
        runner = [sys.executable, str(ROOT / "scripts/peak-rss.py"), "run"]
        env = dict(os.environ, PEAK_RSS_RECORD=str(record))
        child = self.dir / "kestrike-0123abcd"
        child.write_text(f"#!{sys.executable}\nimport sys\nheld = bytearray(64 << 20)\nprint(sys.argv[1:])\nsys.exit(3)\n")
        child.chmod(0o755)
        ran = subprocess.run([*runner, str(child), "--test-threads=4"], env=env, capture_output=True, text=True,
                             timeout=60, check=False)
        self.assertEqual((ran.returncode, ran.stdout), (3, "['--test-threads=4']\n"), ran.stderr)
        name, end, peak = record.read_text().splitlines()[0].split("\t")
        self.assertEqual((name, end), ("kestrike-0123abcd", "exit 3"))
        self.assertGreaterEqual(int(peak), 64 << 10, "the peak holds the 64 MiB the binary wrote")
        killed = self.dir / "sim_worker-4567"
        killed.write_text("#!/usr/bin/env bash\nkill -KILL $$\n")
        killed.chmod(0o755)
        ran = subprocess.run([*runner, str(killed)], env=env, capture_output=True, text=True, timeout=60, check=False)
        self.assertEqual(ran.returncode, -signal.SIGKILL, ran.stderr)
        self.assertEqual(record.read_text().splitlines()[1].split("\t")[:2], ["sim_worker-4567", "signal 9"])
        # An interpreter that shows ResourceWarning has none to show: the runner's Popen object holds the end
        # `os.wait4` reaped, so it reports no running child when the runner returns.
        ran = subprocess.run([*runner, str(child), "--test-threads=4"], env=dict(env, PYTHONWARNINGS="default"),
                             capture_output=True, text=True, timeout=60, check=False)
        self.assertEqual((ran.returncode, ran.stdout, ran.stderr), (3, "['--test-threads=4']\n", ""))
        self.assertEqual(record.read_text().splitlines()[2].split("\t")[:2], ["kestrike-0123abcd", "exit 3"])

    def test_the_peak_runner_that_leads_its_session_records_the_largest_process_its_binary_waited_for(self):
        """The workspace lane starts each build step's Cargo through the runner as `deadline`'s own command, under
        `setsid`, so the runner leads its session and the kernel refuses it a group of its own. It stays in its group,
        runs the binary to its end and ends as the binary ended, and its row holds the largest resident set among the
        binary and the processes the binary waited for: the binary here holds little and waits for a child that
        holds 64 MiB, as Cargo waits for its compilers."""
        record = self.dir / "build-peak.txt"
        binary = self.dir / "cargo"
        binary.write_text(f"#!{sys.executable}\nimport subprocess, sys\n"
                          "code = subprocess.run([sys.executable, '-c', 'held = bytearray(64 << 20); print(len(held))']).returncode\n"
                          "sys.exit(code or 5)\n")
        binary.chmod(0o755)
        ran = subprocess.run(["setsid", sys.executable, str(ROOT / "scripts/peak-rss.py"), "run", str(binary)],
                             env=dict(os.environ, PEAK_RSS_RECORD=str(record)), capture_output=True, text=True, timeout=60,
                             check=False)
        self.assertEqual((ran.returncode, ran.stdout, ran.stderr), (5, f"{64 << 20}\n", ""))
        name, end, peak = record.read_text().splitlines()[0].split("\t")
        self.assertEqual((name, end), ("cargo", "exit 5"))
        self.assertGreaterEqual(int(peak), 64 << 10, "the peak holds the 64 MiB the binary's child wrote")

    def test_the_peak_runner_records_a_binary_that_a_stop_of_cargo_s_group_ends(self):
        """`deadline` stops a suite that passes its limit through `stop_group`: TERM to the suite's process group, then
        KILL to it once the group's leader has exited. Cargo, the leader, dies of the TERM at once. The runner leaves
        that group when it has started the binary, so the stop ends the binary and the runner records its end and its
        peak."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        stop = script.split("\nstop_group() {", 1)[1].split("\n}\n", 1)[0]
        record, ready = self.dir / "peak-rss.txt", self.dir / "ready"
        binary = self.dir / "kestrike-0123abcd"
        binary.write_text(f"#!{sys.executable}\nimport pathlib, time\nheld = bytearray(64 << 20)\n"
                          f"pathlib.Path({str(ready)!r}).touch()\ntime.sleep(600)\n")
        binary.chmod(0o755)
        # The leader starts the binary through the runner and waits for it, as Cargo does, with TERM at its default.
        leader = self.dir / "leader"
        leader.write_text(f"#!/usr/bin/env bash\n{shlex.quote(sys.executable)} "
                          f"{shlex.quote(str(ROOT / 'scripts/peak-rss.py'))} run {shlex.quote(str(binary))} &\nwait\n")
        leader.chmod(0o755)
        stopped = (f"stop_group() {{{stop}\n}}\nsetsid {shlex.quote(str(leader))} &\nleader=$!\n"
                   f"until [ -e {shlex.quote(str(ready))} ]; do sleep 0.05; done\nstop_group \"$leader\"\n")
        ran = subprocess.run(["bash", "-c", stopped], env=dict(self.env, PEAK_RSS_RECORD=str(record)), capture_output=True,
                             text=True, timeout=120, check=False)
        self.assertEqual(ran.returncode, 0, ran.stderr)
        self.await_untracked()
        self.assertEqual(tracked(self.marker), [], "a process of the stopped group, or the runner, outlived the stop")
        self.assertTrue(record.exists(), "the runner wrote no line for the binary the stop ended")
        name, end, peak = record.read_text().splitlines()[0].split("\t")
        self.assertEqual((name, end), ("kestrike-0123abcd", "signal 15"))
        self.assertGreaterEqual(int(peak), 64 << 10, "the peak holds the 64 MiB the binary wrote")

    # The one process the stand-in suites of the cases below start for the library's unit tests, as the lane's
    # `UNIT_TEST_PROCESSES` names it. Those suites start no process of `net_unit` or of `failover_unit`, so their
    # lines hold this pattern alone; the case of the peak bound and credit holds the lane's own list to all three.
    LIBRARY_PROCESS = "'kestrike-[0-9a-f]+'"

    def test_a_later_test_process_is_not_handed_the_peak_record_it_would_rewrite(self):
        """The runner starts each binary with `PEAK_RSS_RECORD` taken out of its environment and every other variable
        as the runner received it. The library's process holds 64 MiB. A later test process then starts a child that
        would put, in place of the record its environment names, one row of 1 MiB for the library, which the check
        reads as within a bound of 32 MiB. The child's environment names no record, so the record keeps the library's
        own row and the lane's `peak_bound` fails on it with the library's figure. The case covers a child that takes
        the path from `PEAK_RSS_RECORD` and no other: the runner's doc names the ways to the record that remain."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        bound = script.split("\npeak_bound() {", 1)[1].split("\n}\n", 1)[0]
        evidence = self.dir / "evidence"
        evidence.mkdir()
        runner = [sys.executable, str(ROOT / "scripts/peak-rss.py"), "run"]
        env = dict(os.environ, PEAK_RSS_RECORD=str(evidence / "peak-rss.txt"), PEAK_RSS_BESIDE="kept")
        library, later = self.dir / "kestrike-0123abcd", self.dir / "sim_worker-4567"
        library.write_text(f"#!{sys.executable}\nheld = bytearray(64 << 20)\n")
        rewrite = ('import os\nrecord = os.environ.get("PEAK_RSS_RECORD")\n'
                   'print(f"record {record}, beside {os.environ.get(\'PEAK_RSS_BESIDE\')}")\n'
                   'if record is not None:\n    open(record, "w").write("kestrike-0123abcd\\texit 0\\t1024\\n")\n')
        later.write_text(f"#!{sys.executable}\nimport subprocess, sys\n"
                         f"sys.exit(subprocess.run([sys.executable, '-c', {rewrite!r}]).returncode)\n")
        seen = []
        for binary in (library, later):
            binary.chmod(0o755)
            ran = subprocess.run([*runner, str(binary)], env=env, capture_output=True, text=True, timeout=60,
                                 check=False)
            self.assertEqual((ran.returncode, ran.stderr), (0, ""), binary.name)
            seen.append(ran.stdout)
        program = (f'fail() {{ echo "$1"; exit 1; }}\nsummary() {{ echo "$1"; }}\n'
                   f"EVIDENCE={shlex.quote(str(evidence))}\nLIBRARY_PEAK_MIB=32\nUNIT_TEST_PROCESSES=({self.LIBRARY_PROCESS})\n"
                   f"peak_bound() {{{bound}\n}}\npeak_bound\n")
        judged = subprocess.run(["bash", "-c", program], cwd=ROOT, capture_output=True, text=True, timeout=60,
                                check=False)
        self.assertEqual((judged.returncode, judged.stderr), (1, ""), judged.stdout)
        self.assertRegex(judged.stdout, r"\Athe library's test process kestrike-0123abcd \(exit 0\) peaked at \d+ MiB "
                                        r"resident, above its bound of 32 MiB\n\Z")
        self.assertEqual(seen, ["", "record None, beside kept\n"])

    # The files the lane's listings leave in the evidence ahead of the lines the stand-in lane runs.
    LISTINGS = ("list.txt", "ignored.txt", "selection.json")
    # Files the lane's steps ahead of the listings leave there: the pins, the output of the last build step, and a
    # file below a directory of the evidence.
    EARLIER = ("pins.txt", "build.txt", "below/step.txt")
    # The row a test process of the stand-in suite would put in place of the peak record: the library at 1 MiB.
    PLANTED_ROW = "kestrike-0123abcd\texit 0\t1024\n"

    def suite_lane(self, attempts, preexec_fn=None, bound=32, watchdog="1m", stale=None, lacking=None, **environment):
        """Run the workspace lane's lines from `unheld_case` to the clearing of the record, the lines of `judge` ahead
        of its selection judge, which start the suite under `watchdog`, record its exit and end the copy of its
        output, and `peak_bound`, all cut from scripts/rust-lane.sh, under the lane's stop handler, in a stand-in
        checkout whose path is physical, with `EVIDENCE` in the environment as the workspace job sets it, the temporary
        directory beside the checkout, the home directory the one above the checkout, as a build runner's is above its
        checkout, with no `.tmp` in it, and `environment` over those. Return the lane's end, with what it wrote on
        its standard output and error, and the evidence directory. `read.txt` beside the checkout is `run.txt` as it
        stood where the selection judge would read it, and `lane.pid` there holds the process ID of the shell that
        runs these lines, which the shell writes of itself on its first line.
        The checkout's `again` is a link to the checkout. The stand-in Cargo starts two binaries through
        the runner its environment names, resolved against the checkout, each in the member's directory with
        `CARGO_MANIFEST_DIR` naming it, as Cargo does. The evidence holds the three listing files, as the listings
        leave them ahead of these lines, less the one `lacking` names, the files of EARLIER, as the steps ahead of
        the listings leave theirs, and where `stale` is a text, `unheld.txt` with that text, as an earlier run of
        the lane in the same evidence leaves it. The library's binary holds 64 MiB, above the stand-in bound of
        32 MiB and below a `bound` of 128. Started with `--exact` and a case, as the stand-in Cargo starts it for a run of the
        library tests alone, through the runner where the environment names one, it stands for the case that mounts
        and does what test code outside the hold can: it puts PLANTED_ROW in place of the record and a text of its own
        in place of `run.txt` and `exit.txt`, which a held process cannot, prints `ran its body` or else `not run:
        this process is held`, writes a text of its own over each file of the evidence `STAND_IN_REPLACES` names,
        removes each one `STAND_IN_REMOVES` names, moves the one `STAND_IN_LINKS` names aside and leaves a link to it
        at its name, where the variable names one, and prints the case's passing line unless `STAND_IN_LACKS` names
        the case. The later binary runs each of `attempts`, a name and Python statements, such as ones that would put
        PLANTED_ROW in place of the record, and prints the name with `wrote`, with the kernel's error or with the
        variable its environment lacks. It exits 0 either way, so the suite's run decides nothing of the lane's
        verdict. The checkout holds no `target` ahead of the lane's lines but one the caller put there."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nworkspace() {", 1)[1].split("\n}\n", 1)[0]
        suite = matched(r'(?s)\n(  unheld_case\n  suite_hold\n.*\n  rm -f "\$EVIDENCE/peak-rss\.txt"\n)', lane).group(1)
        judged = matched(r"(?s)\njudge\(\) \{\n(.*?\n)  python3 scripts/select-tests\.py run ", script).group(1)
        functions = "".join(f"{name}() {{" + script.split(f"\n{name}() {{", 1)[1].split("\n}\n", 1)[0] + "\n}\n"
                            for name in ("stop_group", "on_signal", "deadline", "fail", "summary", "step",
                                         "runner_variable", "suite_hold", "standing", "unheld_case", "peak_bound"))
        case = matched(r"(?m)^MOUNT_CASE=\S+$", script).group(0)
        base = self.dir.resolve()
        program = (f'set -Eeuo pipefail\necho "$$" > {shlex.quote(str(base / "lane.pid"))}\n'
                   f'mkdir -p "$EVIDENCE"\nSTABLE_CARGO=(cargo "+$STABLE")\nLIBRARY_PEAK_MIB={bound}\n'
                   f"UNIT_TEST_PROCESSES=({self.LIBRARY_PROCESS})\n"
                   f"{case}\nCHILD= TIMER= STARTING= record=/deps/kestrike-0123abcd.d\n{functions}trap on_signal TERM INT\nstarted() {{\n{judged}}}\n{suite}"
                   f'started {watchdog}\ncp "$EVIDENCE/run.txt" {shlex.quote(str(base / "read.txt"))}\n'
                   '[ -z "${WEAKEN_BUILD_RECORD+set}" ]\npeak_bound\n')
        checkout, binaries = base / "checkout", base / "deps"
        member = checkout / "crates/member"
        member.mkdir(parents=True)
        binaries.mkdir()
        (checkout / "scripts").symlink_to(ROOT / "scripts")
        (checkout / "again").symlink_to(checkout)
        (self.dir / "bin/rustc").write_text('#!/usr/bin/env bash\necho "rustc 1.99.0"\necho "host: aarch64-unknown-linux-gnu"\n')
        (self.dir / "bin/cargo").write_text(
            f"#!{sys.executable}\nimport os, subprocess, sys\n"
            "runner = [value.split() for name, value in os.environ.items()\n"
            "          if name.startswith('CARGO_TARGET_') and name.endswith('_RUNNER')]\n"
            "runner = [os.path.abspath(runner[0][0]), *runner[0][1:]] if runner else []\n"
            "def start(name, *arguments):\n"
            f"    return subprocess.run([*runner, os.path.join({str(binaries)!r}, name), *arguments], cwd={str(member)!r},\n"
            f"                          env=dict(os.environ, CARGO_MANIFEST_DIR={str(member)!r})).returncode\n"
            "if '--lib' in sys.argv:\n"
            "    sys.exit(start('kestrike-0123abcd', *sys.argv[sys.argv.index('--') + 1:]))\n"
            "ends = [start(name) for name in ('kestrike-0123abcd', 'sim_worker-4567')]\n"
            "sys.exit(101 if any(ends) else 0)\n")
        library, later = binaries / "kestrike-0123abcd", binaries / "sim_worker-4567"
        library.write_text(
            f"#!{sys.executable}\nimport os, sys\nif sys.argv[1:2] != ['--exact']:\n    held = bytearray(64 << 20)\n"
            f"    sys.exit(0)\ntry:\n    for name, text in (('peak-rss.txt', {self.PLANTED_ROW!r}), ('run.txt', 'planted\\n'),\n"
            "                       ('exit.txt', 'planted\\n')):\n"
            "        open(os.path.join(os.environ['EVIDENCE'], name), 'w').write(text)\n"
            "except PermissionError:\n    print('not run: this process is held')\nelse:\n    print('ran its body')\n"
            "for name in os.environ.get('STAND_IN_REPLACES', '').split():\n"
            "    open(os.path.join(os.environ['EVIDENCE'], name), 'w').write('planted\\n')\n"
            "for name in os.environ.get('STAND_IN_REMOVES', '').split():\n"
            "    os.unlink(os.path.join(os.environ['EVIDENCE'], name))\n"
            "if os.environ.get('STAND_IN_LINKS'):\n"
            "    name = os.path.join(os.environ['EVIDENCE'], os.environ['STAND_IN_LINKS'])\n"
            "    os.rename(name, name + '.aside')\n    os.symlink(name + '.aside', name)\n"
            "if sys.argv[2] != os.environ.get('STAND_IN_LACKS'):\n    print(f'test {sys.argv[2]} ... ok')\n")
        later.write_text(f"#!{sys.executable}\nimport errno, os\nROW = {self.PLANTED_ROW!r}\n" + "".join(
            f"try:\n{textwrap.indent(statements, '    ')}\n    print({name!r} + ': wrote')\n"
            f"except OSError as error:\n    print({name!r} + ': ' + errno.errorcode[error.errno])\n"
            f"except KeyError as error:\n    print({name!r} + f': no {{error}} in the environment')\n"
            for name, statements in attempts))
        library.chmod(0o755)
        later.chmod(0o755)
        evidence = checkout / "evidence"
        evidence.mkdir()
        for listing in self.LISTINGS:
            if listing != lacking:
                (evidence / listing).write_text(f"{listing} as the listings left it\n")
        for earlier in self.EARLIER:
            (evidence / earlier).parent.mkdir(exist_ok=True)
            (evidence / earlier).write_text(f"{earlier} as its step left it\n")
        if stale is not None:
            (evidence / "unheld.txt").write_text(stale)
        temporary = base / "tmp"
        temporary.mkdir()
        # The lane's own output goes to two files, so a process the lane left behind with one of them open holds no
        # pipe this call reads to its end.
        streams = [self.dir / "lane.out", self.dir / "lane.err"]
        with open(streams[0], "w") as out, open(streams[1], "w") as err:
            try:
                ran = subprocess.run(["bash", "-c", program], cwd=checkout, stdout=out, stderr=err, timeout=120,
                                     env=dict(self.env, EVIDENCE=str(evidence), TMPDIR=str(temporary), HOME=str(base),
                                              **environment),
                                     check=False, preexec_fn=preexec_fn)
            except subprocess.TimeoutExpired:
                self.fail("the lane's lines did not end in 120 seconds")
        ran.stdout, ran.stderr = (stream.read_text() for stream in streams)
        return ran, evidence

    def clear_the_stand_in_checkout(self):
        """Remove what a call of `suite_lane` left under the test's directory, so that a second call in one test
        starts as the first did: the stand-in tools in `bin` stay."""
        for entry in self.dir.iterdir():
            if entry.name == "bin":
                continue
            if entry.is_dir() and not entry.is_symlink():
                shutil.rmtree(entry)
            else:
                entry.unlink()

    @staticmethod
    def behind_the_unheld_step(ran):
        """The lane's output behind its first line, which the step of the case that mounts writes: the seconds the
        case's run outside the hold took, beside the step's deadline. A run whose output opens with another line
        fails here."""
        took = matched(r"\Aunheld took \d+ s of its \d+s deadline\n", ran.stdout, message=ran.stdout + ran.stderr)
        return ran.stdout[took.end():]

    @staticmethod
    def held_line(evidence):
        """The summary's line of a lane that holds `evidence`: what the domain refuses a test binary, what the binary's
        output is, and what the domain leaves it."""
        return (f"- each test binary of the suite starts in a Landlock domain where it opens no file under {evidence} to "
                "change it, changes no name there and mounts nothing. Its standard output and error are a pipe this lane "
                f"copies into run.txt, so it holds no descriptor of that file. It writes the files outside {evidence} that "
                "its user may write, this lane's scripts among them\n")

    @staticmethod
    def mount_case():
        """The case the lane names as the one that mounts."""
        return matched(r"(?m)^MOUNT_CASE=(\S+)$", (ROOT / "scripts/rust-lane.sh").read_text()).group(1)

    def assert_the_case_that_mounts_ran_ahead_of_the_suite(self, evidence, accounts, behind):
        """The lane ran the case that mounts through no runner, where the stand-in case runs its body, ahead of the
        suite: `unheld.txt` holds that and the case's passing line, the summary holds the run's line and then
        `behind`, and of the texts the stand-in case put in place of the suite's evidence none stands: `run.txt`
        holds `accounts`, the suite's own output, and `exit.txt` the suite's exit status."""
        case = self.mount_case()
        self.assertEqual((evidence / "unheld.txt").read_text(), f"ran its body\ntest {case} ... ok\n")
        self.assertEqual((self.dir / "summary.md").read_text(),
                         f"- {case}, the case that mounts, ran outside the hold, through no runner, and passed\n{behind}")
        self.assertEqual((evidence / "run.txt").read_text(), accounts)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        self.assertEqual([(evidence / listing).read_text() for listing in self.LISTINGS],
                         [f"{listing} as the listings left it\n" for listing in self.LISTINGS])
        self.assertEqual([(evidence / earlier).read_text() for earlier in self.EARLIER],
                         [f"{earlier} as its step left it\n" for earlier in self.EARLIER])

    def assert_the_lane_judged_the_runner_s_rows(self, attempts, accounts):
        """Where the kernel offers a Landlock domain, the lane holds the evidence and says so in the summary, with
        what the hold leaves a test process, each of `attempts` ends as `accounts` names, the record
        holds the runner's two rows and no other, and `peak_bound` fails the lane with the library's own figure. The
        lane made `.tmp` in the home directory, private to its user, `target` is a directory in the checkout, and the
        lane ran the case that mounts ahead of the suite. Where the kernel refuses a domain, the case skips with the
        refusal."""
        refusal = landlock_refusal()
        if refusal:
            self.skipTest(f"this host's kernel offers no Landlock domain that holds a directory: {refusal}")
        ran, evidence = self.suite_lane(attempts)
        self.assertEqual((ran.returncode, ran.stderr), (1, ""), ran.stdout)
        verdict = matched(r"\A::error::(the library's test process kestrike-0123abcd \(exit 0\) peaked at (\d+) MiB "
                          r"resident, above its bound of 32 MiB\n)\Z", self.behind_the_unheld_step(ran), message=ran.stdout)
        rows = [row.split("\t") for row in (evidence / "peak-rss.txt").read_text().splitlines()]
        self.assertEqual([row[:2] for row in rows], [["kestrike-0123abcd", "exit 0"], ["sim_worker-4567", "exit 0"]])
        self.assertGreaterEqual(int(rows[0][2]), 64 << 10, "the library's row holds the 64 MiB the binary wrote")
        self.assertEqual(int(verdict.group(2)), -(-int(rows[0][2]) // 1024), "the lane's figure is the runner's row")
        self.assert_the_case_that_mounts_ran_ahead_of_the_suite(
            evidence, accounts, f"{self.held_line(evidence)}- red: {verdict.group(1)}")
        self.assertEqual(stat.S_IMODE(os.lstat(self.dir.resolve() / ".tmp").st_mode), 0o700)
        self.assertTrue((self.dir.resolve() / ".tmp").is_dir())
        self.assertTrue((evidence.parent / "target").is_dir(), "behind a held lane target is a directory in the checkout")

    def test_a_held_test_process_writes_no_peak_record_through_the_evidence_directory_it_inherits(self):
        """The workspace job puts `EVIDENCE` in the suite's environment, and the record is `peak-rss.txt` there. A
        test process the runner started with the evidence held opens that file to replace it and to write over its
        first row, would truncate it by its name, and would put a file of its own in its place, and the kernel
        refuses each. It refuses the suite's output, `run.txt` there, opened by its name as well: the process's own
        standard output is the lane's pipe, which the case of the streams a test process inherits covers. The process
        still makes a file beside the evidence and moves it to another directory there. Its environment names no held
        directory."""
        record = 'record = os.path.join(os.environ["EVIDENCE"], "peak-rss.txt")\n'
        self.assert_the_lane_judged_the_runner_s_rows(
            [("the inherited evidence directory", record + 'open(record, "w").write(ROW)'),
             ("the record's first row written over", record + 'open(record, "r+").write(ROW)'),
             ("the record truncated by its name", record + "os.truncate(record, 0)"),
             ("a file put in the record's place", record + 'open("planted", "w").write(ROW)\nos.replace("planted", record)'),
             ("the suite's output opened by its name", 'open(os.path.join(os.environ["EVIDENCE"], "run.txt"), "a").write(ROW)'),
             ("a file moved between directories beside the evidence", 'os.replace("planted", "../planted")'),
             ("the runner's variable", 'open(os.path.join(os.environ["PEAK_RSS_HOLD"], "peak-rss.txt"), "w").write(ROW)')],
            "the inherited evidence directory: EACCES\nthe record's first row written over: EACCES\n"
            "the record truncated by its name: EACCES\n"
            "a file put in the record's place: EACCES\nthe suite's output opened by its name: EACCES\n"
            "a file moved between directories beside the evidence: wrote\n"
            "the runner's variable: no 'PEAK_RSS_HOLD' in the environment\n")

    def test_a_held_test_process_reaches_no_peak_record_by_the_record_s_fixed_name(self):
        """The record's name is fixed: `evidence/peak-rss.txt` two directories above a member's manifest. The kernel
        refuses a held test process that opens that name for writing, from the manifest's directory, from the
        directory it runs in, or through a link in the checkout that leads back to the checkout. It refuses one that
        would move the checkout aside and build an `evidence` of its own at the old name, and one that would move
        the evidence directory aside: a held process changes no name on the directory's path."""
        aside = ('checkout = os.path.abspath("../..")\nos.rename(checkout + "{0}", checkout + "{0}.aside")\n'
                 'os.makedirs(checkout + "/evidence")\nopen(checkout + "/evidence/peak-rss.txt", "w").write(ROW)')
        self.assert_the_lane_judged_the_runner_s_rows(
            [("the name above the manifest",
              'open(os.path.join(os.environ["CARGO_MANIFEST_DIR"], "../../evidence/peak-rss.txt"), "w").write(ROW)'),
             ("the name above the working directory", 'open("../../evidence/peak-rss.txt", "w").write(ROW)'),
             ("the name through a link to the checkout", 'open("../../again/evidence/peak-rss.txt", "w").write(ROW)'),
             ("the checkout moved aside", aside.format("")),
             ("the evidence directory moved aside", aside.format("/evidence"))],
            "the name above the manifest: EACCES\nthe name above the working directory: EACCES\n"
            "the name through a link to the checkout: EACCES\nthe checkout moved aside: EACCES\n"
            "the evidence directory moved aside: EACCES\n")

    def test_a_held_test_process_finds_no_peak_record_through_the_runner_s_entry_in_proc(self):
        """The runner is the test process's parent, and `/proc` shows the environment the runner was started with,
        `PEAK_RSS_RECORD` in it, and the runner's root and working directory, which lead to the record. The kernel
        refuses a held test process each of the three: the runner is outside its Landlock domain."""
        environment = ('started = open(f"/proc/{os.getppid()}/environ", "rb").read().split(b"\\0")\n'
                       'record = [value[16:] for value in started if value.startswith(b"PEAK_RSS_RECORD=")][0]\n'
                       'open(record, "w").write(ROW)')
        self.assert_the_lane_judged_the_runner_s_rows(
            [("the runner's environment", environment),
             ("the runner's root",
              'open(f"/proc/{os.getppid()}/root" + os.environ["EVIDENCE"] + "/peak-rss.txt", "w").write(ROW)'),
             ("the runner's working directory",
              'open(f"/proc/{os.getppid()}/cwd/../../evidence/peak-rss.txt", "w").write(ROW)')],
            "the runner's environment: EACCES\nthe runner's root: EACCES\nthe runner's working directory: EACCES\n")

    def test_a_test_process_changes_no_line_of_the_suite_s_output_through_the_streams_it_inherits(self):
        """The suite's standard output and error are a pipe, and the lane copies what arrives into `run.txt`, so a
        test process holds no descriptor of that file, held or not. A test process prints a line on its output and
        one on its error stream and then would truncate both streams, write over the output's first bytes, wind the
        output back to its start, and truncate every descriptor it holds of a file under the evidence: the kernel
        refuses the first four on a pipe, and the process holds no such descriptor. It opens its output again through
        `/proc/self/fd/1`, to append and then to truncate, and that opens the pipe: what it appends is one more line
        it printed, and no open truncates a pipe. `run.txt` holds every line the suite printed on either stream, in
        the order it printed them, the lines ahead of the attempts among them."""
        scan = ('held = []\nfor entry in os.listdir("/proc/self/fd"):\n    try:\n'
                '        if os.readlink(f"/proc/self/fd/{entry}").startswith(os.environ["EVIDENCE"] + "/"):\n'
                "            held.append(int(entry))\n    except FileNotFoundError:\n        pass\n"
                'if not held:\n    raise FileNotFoundError(errno.ENOENT, "no descriptor of a file under the evidence")\n'
                "for descriptor in held:\n    os.ftruncate(descriptor, 0)")
        flushed = "import sys\nsys.stdout.flush()\n"
        on_error = "a line the suite printed on its error stream"
        appended = "a line appended to the output opened again"
        attempts = [("a line printed ahead of the attempts", "pass", "wrote"),
                    ("a line printed on the error stream", flushed + f"print({on_error!r}, file=sys.stderr, flush=True)",
                     "wrote"),
                    ("the output truncated through its stream", flushed + "os.ftruncate(1, 0)", "EINVAL"),
                    ("the error stream truncated", "os.ftruncate(2, 0)", "EINVAL"),
                    ("the output's first bytes written over", flushed + 'os.pwrite(1, b"planted\\n", 0)', "ESPIPE"),
                    ("the output wound back to its start", flushed + "os.lseek(1, 0, os.SEEK_SET)", "ESPIPE"),
                    ("the output opened again through /proc/self/fd/1 to append",
                     flushed + f'open("/proc/self/fd/1", "a").write({appended + chr(10)!r})', "wrote"),
                    ("the output opened again through /proc/self/fd/1 to truncate it",
                     flushed + 'os.close(os.open("/proc/self/fd/1", os.O_WRONLY | os.O_TRUNC))', "wrote"),
                    ("each descriptor of a file under the evidence truncated", scan, "ENOENT"),
                    ("a line printed behind the attempts", "pass", "wrote")]
        ran, evidence = self.suite_lane([attempt[:2] for attempt in attempts], bound=128)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        printed = (evidence / "run.txt").read_text()
        lines = [f"{name}: {end}" for name, _, end in attempts]
        lines.insert(6, appended)
        lines.insert(1, on_error)
        self.assertEqual([line.split(":")[0] for line in printed.splitlines()], [line.split(":")[0] for line in lines],
                         "run.txt lacks a line the suite printed")
        self.assertEqual(printed.splitlines(keepends=True), [f"{line}\n" for line in lines])
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")

    def test_run_txt_holds_the_tail_of_a_suite_its_watchdog_stopped_where_the_selection_judge_reads_it(self):
        """`judge` waits for the copier's end ahead of the selection judge. A test process prints a line and runs past
        the watchdog, and the copier copies nothing until two seconds behind the stop, so at the stop the suite's
        output is still in the pipe, and a lane that went on without waiting would read a `run.txt` that lacks it.
        The case judges that order on a host of any speed. The watchdog's limit, `1line`, is no time the host's
        `sleep` takes: the timer is a stand-in `sleep` that ends once the test process has put its line in the pipe
        and left `printed` in the lane's temporary directory, where a held process may write. The copier is a
        stand-in `cat` that waits for the watchdog's 124 in the exit record, which the lane writes behind the stop.
        `read.txt`, the file as it stood behind `judge`'s lines, holds the line the suite printed and no other: the
        watchdog's own line is the lane's, on its standard error. The exit record is the watchdog's 124, and the
        runner's record holds the binary the stop ended."""
        ordered, printed_mark = self.dir / "ordered", self.dir.resolve() / "tmp/printed"
        ordered.mkdir()
        sleep, cat = (shlex.quote(shutil.which(name)) for name in ("sleep", "cat"))
        (ordered / "sleep").write_text(
            f'#!/usr/bin/env bash\n[ "$1" = 1line ] || exec {sleep} "$@"\n'
            f"until [ -e {shlex.quote(str(printed_mark))} ]; do {sleep} 0.05; done\n")
        (ordered / "cat").write_text(
            f'#!/usr/bin/env bash\nuntil [ "$(< "$EVIDENCE/exit.txt")" = 124 ]; do {sleep} 0.05; done\n'
            f'{sleep} 2\nexec {cat} "$@"\n')
        for stand_in in ("sleep", "cat"):
            (ordered / stand_in).chmod(0o755)
        ran, evidence = self.suite_lane(
            [("a line printed ahead of the stop", "pass"),
             ("a test that runs past the watchdog",
              f"import sys, time\nsys.stdout.flush()\nopen({str(printed_mark)!r}, 'w').close()\ntime.sleep(600)")],
            bound=128, watchdog="1line", PATH=f"{ordered}:{self.env['PATH']}")
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertEqual(ran.stderr.splitlines()[-1:], ["deadline: bash passed 1line; stopping it"])
        printed = "a line printed ahead of the stop: wrote\n"
        self.assertEqual((self.dir.resolve() / "read.txt").read_text(), printed)
        self.assertEqual((evidence / "run.txt").read_text(), printed)
        self.assertEqual((evidence / "exit.txt").read_text(), "124\n")
        self.assertEqual([row.split("\t")[:2] for row in (evidence / "peak-rss.txt").read_text().splitlines()],
                         [["kestrike-0123abcd", "exit 0"], ["sim_worker-4567", "signal 15"]])

    def recorded(self, name):
        """Statements for a stand-in test process that set `pid` to the process ID in the file `name` beside the
        checkout. A process of this test's lane wrote its own ID there, so a signal to `pid` goes to a process this
        test started and to no process found by its place among the test process's ancestors or by its name. The
        statements read the file once it holds its line and give it ten seconds to."""
        path = str(self.dir.resolve() / name)
        return ("import signal, time\nlimit = time.monotonic() + 10\n"
                f"while not (os.path.exists({path!r}) and open({path!r}).read().endswith('\\n')):\n"
                "    if time.monotonic() > limit:\n        raise FileNotFoundError(errno.ENOENT, 'no process ID recorded')\n"
                f"    time.sleep(0.01)\npid = int(open({path!r}).read())\n")

    # Statements that leave a process behind, in a session of its own, with the suite's pipe as its output.
    LEFT_BEHIND = 'import subprocess\nsubprocess.Popen(["sleep", "600"], start_new_session=True)'

    def test_a_process_that_outlives_the_suite_with_its_output_open_holds_the_lane_thirty_seconds(self):
        """The copier reads until the last holder of the suite's pipe closes it. A test process leaves a process
        behind, in a session of its own, with that pipe open, so the copier does not end with the suite: the lane
        waits 30 seconds from the suite's end, kills the copier, says so on standard error and goes on. `run.txt`
        holds the line the suite printed, the exit record is the suite's own 0, and of the lane's processes the one
        left behind alone remains. The wait is read between two events of the lane: the record of the suite's exit,
        which the lane writes ahead of the wait, and the line on its standard error, a file here, which it writes
        behind it. The two are at least the lane's 30 seconds apart, less the second a file's time may round off,
        and under 50: the lane's shell starts no process between them, so the 20 seconds are lost on a host that
        holds that shell off its processors for as long, and the seconds the host takes over the lines ahead of
        the suite's end are no part of them."""
        began = time.monotonic()
        ran, evidence = self.suite_lane([("a process left behind with the suite's output open", self.LEFT_BEHIND)],
                                        bound=128)
        spent = time.monotonic() - began
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertEqual(ran.stderr.splitlines()[-1:],
                         ["judge: a process holds the suite's output open 30 seconds after the suite ended; run.txt "
                          "holds what the suite printed until now"])
        self.assertGreaterEqual(spent, 30)
        waited = (self.dir / "lane.err").stat().st_mtime - (evidence / "exit.txt").stat().st_mtime
        self.assertGreater(waited, 29, "the lane said so ahead of its 30 seconds")
        self.assertLess(waited, 50, "the lane waited longer than its 30 seconds for the copier's end")
        printed = "a process left behind with the suite's output open: wrote\n"
        self.assertEqual((self.dir.resolve() / "read.txt").read_text(), printed)
        self.assertEqual((evidence / "run.txt").read_text(), printed)
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")
        self.await_untracked(left=1)
        self.assertEqual([command for _, command in tracked(self.marker)], ["sleep 600"])

    def test_a_copier_that_ended_ahead_of_the_suite_s_output_fails_the_lane(self):
        """A test process signals its user's processes, held or not, the copier among them. It kills the `cat` the
        lane's shell started and waits for it to be gone, so what the suite prints afterwards reaches no `run.txt`:
        the lane fails with that reason and the copier's end, ahead of the selection judge. The exit record is the
        suite's own, 101 for the test binary that failed to print. The copier here is a stand-in `cat` that writes
        its own process ID to `copier.pid` beside the checkout and then becomes the host's `cat` in the same process,
        and the test process kills the process that file names."""
        named = self.dir / "named"
        named.mkdir()
        (named / "cat").write_text(f'#!/usr/bin/env bash\necho "$$" > {shlex.quote(str(self.dir.resolve() / "copier.pid"))}\n'
                                   f'exec {shlex.quote(shutil.which("cat"))} "$@"\n')
        (named / "cat").chmod(0o755)
        kill = (self.recorded("copier.pid") + "os.kill(pid, signal.SIGKILL)\n"
                'while os.path.exists(f"/proc/{pid}"):\n    time.sleep(0.01)')
        ran, evidence = self.suite_lane([("the copier of the suite's output killed", kill)], bound=128,
                                        PATH=f"{named}:{self.env['PATH']}")
        reason = ("the copy of the suite's output ended 137 ahead of the output's end; run.txt may lack lines the suite "
                  "printed")
        self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran)), (1, f"::error::{reason}\n"), ran.stderr)
        self.assertEqual((evidence / "failure.txt").read_text(), f"{reason}\n")
        self.assertEqual((self.dir / "summary.md").read_text().splitlines()[-1], f"- red: {reason}")
        self.assertEqual((evidence / "run.txt").read_text(), "")
        self.assertEqual((evidence / "exit.txt").read_text(), "101\n")

    def test_a_stop_of_the_lane_leaves_no_copier_of_its_suite_s_output(self):
        """The copier is no member of the suite's process group, and it ends only when the last holder of the suite's
        pipe has closed it. A test process leaves a process behind with that pipe open and then stops the lane's
        shell while the suite runs: the stop handler stops the suite's group, kills the copier and ends the lane at
        143 with the interrupted exit record, and of the lane's processes the one left behind alone remains."""
        stop = self.recorded("lane.pid") + "os.kill(pid, signal.SIGTERM)\ntime.sleep(600)"
        ran, evidence = self.suite_lane([("a process left behind with the suite's output open", self.LEFT_BEHIND),
                                         ("the lane stopped while the suite runs", stop)])
        self.assertEqual(ran.returncode, 143, ran.stdout + ran.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "143\n")
        # The runner records the binary the stop killed and then ends, and a killed process can still show in /proc.
        self.await_untracked(left=1)
        self.assertEqual([command for _, command in tracked(self.marker)], ["sleep 600"])

    def test_the_workspace_suite_runs_unheld_where_the_kernel_refuses_a_landlock_domain(self):
        """Where the kernel refuses a Landlock domain, the lane says so on standard error with the kernel's reason
        and runs the suite as its own processes: the runner is handed no directory to hold, the summary names no
        hold, and a test process writes the evidence, so `peak_bound` reads the row the test put there, 1 MiB for
        a library that holds 64. The lane still runs the case that mounts through no runner ahead of the suite, as
        in every run, and makes no `.tmp` in the home directory and no `target` in the checkout. A host whose kernel
        offers a domain stands in for one that refuses: the lane runs in as many domains as the kernel stacks, so the
        kernel refuses the runner's."""
        offered = landlock_refusal() is None
        ran, evidence = self.suite_lane(
            [("the inherited evidence directory", 'open(os.path.join(os.environ["EVIDENCE"], "peak-rss.txt"), "w").write(ROW)'),
             ("the runner's variable", 'open(os.path.join(os.environ["PEAK_RSS_HOLD"], "peak-rss.txt"), "w").write(ROW)')],
            preexec_fn=fill_landlock_layers if offered else None)
        self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran)), (0, ""), ran.stderr)
        self.assertRegex(ran.stderr, rf"\Apeak-rss\.py: no Landlock domain holds {re.escape(str(evidence))}: [^\n]+\n\Z")
        if offered:
            self.assertIn(": landlock_restrict_self: Argument list too long\n", ran.stderr)
        self.assertRegex((evidence / "peak-rss.txt").read_text(),
                         rf"\A{re.escape(self.PLANTED_ROW)}sim_worker-4567\texit 0\t[0-9]+\n\Z")
        self.assert_the_case_that_mounts_ran_ahead_of_the_suite(
            evidence, "the inherited evidence directory: wrote\nthe runner's variable: no 'PEAK_RSS_HOLD' in the environment\n",
            "- the library's test process kestrike-0123abcd (exit 0) peaked at 1 MiB resident, within its bound of "
            "32 MiB\n")
        self.assertFalse(os.path.lexists(self.dir.resolve() / ".tmp"), "an unheld lane makes no .tmp in the home directory")
        self.assertFalse(os.path.lexists(evidence.parent / "target"), "an unheld lane makes no target in the checkout")

    def test_the_lane_runs_the_case_that_mounts_outside_the_hold_ahead_of_the_suite_and_its_evidence(self):
        """A held test binary mounts nothing, so its run of the case that mounts passes without the case's body. The
        lane runs that case outside the hold, where the stand-in case runs its body, and the summary says so. That
        run's processes can write the evidence: the stand-in case puts a row of 1 MiB in place of the peak record
        and a text of its own in place of `run.txt` and `exit.txt`. The run stands ahead of the suite, so none of
        the three stands afterwards: the suite's run writes `run.txt` and its exit status, the record holds the
        runner's rows, and `peak_bound` fails the lane with the library's own figure."""
        self.assert_the_lane_judged_the_runner_s_rows([], "")

    def test_a_held_lane_whose_library_stays_inside_its_bound_ends_green_on_the_runner_s_figure(self):
        """A held lane whose library stays inside its bound ends 0 with nothing on its streams. The summary holds
        the line of the case's run outside the hold, the hold's line and the peak's line with the runner's figure
        for the library, 64 MiB or more inside a bound of 128: the row the stand-in case planted ahead of the suite,
        1 MiB, is not the one `peak_bound` read. The record holds the runner's two rows, and `run.txt`, `exit.txt`
        and the listings are the suite's and the lane's own."""
        refusal = landlock_refusal()
        if refusal:
            self.skipTest(f"this host's kernel offers no Landlock domain that holds a directory: {refusal}")
        ran, evidence = self.suite_lane([], bound=128)
        self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran), ran.stderr), (0, "", ""))
        rows = [row.split("\t") for row in (evidence / "peak-rss.txt").read_text().splitlines()]
        self.assertEqual([row[:2] for row in rows], [["kestrike-0123abcd", "exit 0"], ["sim_worker-4567", "exit 0"]])
        peak = -(-int(rows[0][2]) // 1024)
        self.assertGreaterEqual(peak, 64, "the library's row holds the 64 MiB the binary wrote")
        self.assert_the_case_that_mounts_ran_ahead_of_the_suite(
            evidence, "", f"{self.held_line(evidence)}- the library's test process kestrike-0123abcd (exit 0) peaked "
                          f"at {peak} MiB resident, within its bound of 128 MiB\n")

    def test_the_suite_alone_starts_with_the_build_record_the_lane_took_from_its_build(self):
        """The suite's run starts each test binary with `WEAKEN_BUILD_RECORD` naming the record the lane's lines hold,
        which a later test binary prints, and the lane's own shell holds no such variable behind the suite, so no
        other step of the lane starts a process with it: the stand-in lane's lines end 0 there."""
        ran, evidence = self.suite_lane([("the build record", 'print(os.environ["WEAKEN_BUILD_RECORD"])')], bound=128)
        self.assertEqual(ran.returncode, 0, ran.stdout + ran.stderr)
        self.assertEqual((evidence / "run.txt").read_text(), "/deps/kestrike-0123abcd.d\nthe build record: wrote\n")

    def test_the_lane_fails_where_its_build_names_two_libraries_of_the_kernel_crate_or_none(self):
        """The lane's lookup of the build record ends the lane with the count in its sentence where the `build` step's
        messages name two libraries of the kernel crate built outside `cfg(test)`, and where they name none. Where
        they name one, the record is the library's dependency file and nothing else, under an interpreter that
        the case tells to write its import times to standard error."""
        lookup = matched(r"(?s)\n(  record=\$\(python3 -c .*?\n)  cp -p ", self.listing_limits()[0]).group(1)
        refused = "the build step names no build record for the suite: the build reported {} kestrike library artifacts; see build.txt in the evidence\n"
        for messages, end in (([*self.MESSAGES, self.MESSAGES[1].replace("0123abcd", "cdef")], (1, refused.format(2))),
                              (self.MESSAGES[::2], (1, refused.format(0))), (self.MESSAGES, (0, f"{self.record}\n"))):
            (self.dir / "build.txt").write_text("".join(f"{message}\n" for message in messages))
            ran = subprocess.run(["bash", "-c", f'fail() {{ echo "$1"; exit 1; }}\nEVIDENCE=.\n{lookup}echo "$record"\n'], cwd=self.dir,
                                 env=dict(self.env, PYTHONPROFILEIMPORTTIME="1"), capture_output=True, text=True, timeout=60, check=False)
            self.assertEqual((ran.returncode, ran.stdout), end, ran.stderr)
        self.assertIn("import time:", ran.stderr, "the interpreter wrote to standard error beside the record's path")

    def test_the_lane_fails_where_the_run_outside_the_hold_did_not_leave_a_file_that_stood_in_the_evidence(self):
        """The case's run outside the hold starts test binaries that can write the evidence, and files stand there by
        then: the pins, which the receipt binds, the output of each earlier step, and the listings, `list.txt` and
        `ignored.txt`, which the credit reads, and `selection.json`. The lane takes the digest of every regular file
        that stands under the evidence ahead of the run and requires each behind it. Where the stand-in case writes
        a text of its own over a listing, over the pins, over an earlier step's output or over a file below a
        directory of the evidence, removes the pins, or moves them aside and leaves a link to them at their name,
        and passes, the lane fails ahead of the suite, which does not start, with a reason that names the files in
        the byte order of their paths, and names no passing run of the case in the summary. It fails so too where
        the case removes every file but `unheld.txt`, the texts it put at the suite's names among them, so that no
        regular file stands behind the run to compare."""
        stood = (*self.LISTINGS, *self.EARLIER)
        case = self.mount_case()
        for act, names, left in (("REPLACES", "ignored.txt", "planted\n"), ("REPLACES", "pins.txt", "planted\n"),
                                 ("REPLACES", "build.txt", "planted\n"), ("REPLACES", "below/step.txt", "planted\n"),
                                 ("REPLACES", "pins.txt ignored.txt", "planted\n"), ("REMOVES", "pins.txt", None),
                                 ("REMOVES", " ".join((*stood, "peak-rss.txt", "run.txt", "exit.txt")), None),
                                 ("LINKS", "pins.txt", "pins.txt as its step left it\n")):
            with self.subTest(act=act, files=names):
                self.clear_the_stand_in_checkout()
                reason = (f"the run of {case} outside the hold changed, removed or replaced "
                          f"{', '.join(sorted(set(names.split()) & set(stood)))} in the evidence")
                ran, evidence = self.suite_lane([], **{f"STAND_IN_{act}": names})
                self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran), ran.stderr),
                                 (1, f"::error::{reason}\n", ""))
                self.assertEqual((evidence / "unheld.txt").read_text(), f"ran its body\ntest {case} ... ok\n")
                for name in names.split():
                    self.assertEqual((evidence / name).read_text() if (evidence / name).exists() else None, left)
                    self.assertEqual((evidence / name).is_symlink(), act == "LINKS")
                self.assertEqual((evidence / "failure.txt").read_text(), f"{reason}\n")
                self.assertEqual((self.dir / "summary.md").read_text(), f"- red: {reason}\n")
                self.assertEqual((evidence / "run.txt").read_text() if (evidence / "run.txt").exists() else None,
                                 None if "run.txt" in names.split() else "planted\n", "the suite did not start")
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        again = script.split("\nunheld_case() {", 1)[1].split("\n}\n", 1)[0]
        self.assertEqual(again.count("standing"), 2, again)
        self.assertLess(again.index("$(standing)"), again.index("step unheld "))
        self.assertLess(again.index("step unheld "), again.rindex("standing"))

    def test_the_lane_fails_where_a_listing_does_not_stand_ahead_of_the_run_outside_the_hold(self):
        """The credit reads the listings, and the lane holds the run outside the hold to the files that stand ahead
        of it, so a listing that did not stand then would be the run's to make. With one of the three lacking, the
        lane fails ahead of the run, which does not start, and names no run of the case in the summary."""
        reason = f"the listings are not in the evidence ahead of the run of {self.mount_case()} outside the hold"
        for listing in self.LISTINGS:
            with self.subTest(lacking=listing):
                self.clear_the_stand_in_checkout()
                ran, evidence = self.suite_lane([], lacking=listing)
                self.assertEqual((ran.returncode, ran.stdout, ran.stderr), (1, f"::error::{reason}\n", ""))
                self.assertEqual((evidence / "failure.txt").read_text(), f"{reason}\n")
                self.assertEqual((self.dir / "summary.md").read_text(), f"- red: {reason}\n")
                self.assertFalse((evidence / "unheld.txt").exists(), "the run outside the hold did not start")

    def test_the_lane_takes_no_digest_of_the_unheld_run_s_own_output(self):
        """`unheld.txt` is the file the step of the case's run writes. Where an earlier run of the lane left one in
        the same evidence, the lane does not hold this run to its bytes: the run goes on to the suite, held or not,
        and the file holds this run's output."""
        ran, evidence = self.suite_lane([], bound=128, stale="an earlier run's output\n")
        self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran)), (0, ""), ran.stderr)
        self.assertEqual((evidence / "unheld.txt").read_text(), f"ran its body\ntest {self.mount_case()} ... ok\n")
        self.assertEqual((evidence / "exit.txt").read_text(), "0\n")

    def test_the_lane_fails_where_the_case_that_mounts_does_not_run_and_pass_outside_the_hold(self):
        """The lane requires the passing line of the case's run outside the hold: a run of the library tests that
        selects no such case exits 0, and the lane fails with the case's name ahead of the suite, which does not
        start. The case is one of the library's tests, in a file that calls `mount`."""
        case = self.mount_case()
        module, name = case.rsplit("::", 1)
        source = (ROOT / "crates/kestrike/src" / (module.replace("::", "/") + ".rs")).read_text()
        self.assertRegex(source, rf"(?m)^#\[test\]\nfn {name}\(\) \{{$")
        self.assertIn("libc::mount(", source)
        ran, evidence = self.suite_lane([], STAND_IN_LACKS=case)
        reason = f"the case {case} did not run and pass outside the hold; see unheld.txt in the evidence"
        self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran), ran.stderr), (1, f"::error::{reason}\n", ""))
        self.assertEqual((evidence / "unheld.txt").read_text(), "ran its body\n")
        self.assertEqual((evidence / "failure.txt").read_text(), f"{reason}\n")
        self.assertEqual((self.dir / "summary.md").read_text(), f"- red: {reason}\n")
        self.assertEqual((evidence / "run.txt").read_text(), "planted\n", "the suite did not start")

    def test_the_workspace_suite_runs_unheld_where_the_process_that_tries_the_hold_does_not_end(self):
        """`peak-rss.py holds` gives the process that tries the hold PROBE_SECONDS, then kills it and exits 1 with
        that reason, and the lane, which gives the whole probe its own `deadline`, runs the suite unheld as where
        the kernel refuses: the reason is the lane's standard error, the summary names no hold, and a test process
        writes the record. The lane's standard error tells which of the two bounds ended the probe: it holds the
        probe's own line and no line of the lane's `deadline`, which names the command it stops. The probe's bound
        runs from the trying process's start and the lane's from the probe's, so the lane's answers first on a host
        that takes the seconds between the two bounds to start the probe's interpreter and build its domain. The
        trying process is an interpreter started with `-c` and the file's name, and a `sitecustomize` module on
        `PYTHONPATH` keeps such an interpreter, and no other the lane starts, from ever running its command."""
        refusal = landlock_refusal()
        if refusal:
            self.skipTest(f"this host's kernel offers no Landlock domain that holds a directory: {refusal}")
        site = self.dir / "site"
        site.mkdir()
        (site / "sitecustomize.py").write_text(
            'import sys, time\nif sys.argv[0] == "-c" and sys.argv[-1].rpartition("/")[2].startswith("peak-rss.py.holds."):\n'
            "    time.sleep(600)\n")
        bound = int(matched(r"(?m)^PROBE_SECONDS = (\d+)$", (ROOT / "scripts/peak-rss.py").read_text()).group(1))
        started = time.monotonic()
        ran, evidence = self.suite_lane(
            [("the inherited evidence directory", 'open(os.path.join(os.environ["EVIDENCE"], "peak-rss.txt"), "w").write(ROW)')],
            PYTHONPATH=str(site))
        spent = time.monotonic() - started
        self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran)), (0, ""), ran.stderr)
        self.assertEqual(ran.stderr, f"peak-rss.py: a process started with {evidence} held did not end in {bound} seconds\n")
        self.assertGreaterEqual(spent, bound)
        self.assertEqual(sorted(entry.name for entry in evidence.iterdir()),
                         sorted({"exit.txt", "peak-rss.txt", "run.txt", "unheld.txt", *self.LISTINGS,
                                 *(earlier.split("/")[0] for earlier in self.EARLIER)}))
        self.assert_the_case_that_mounts_ran_ahead_of_the_suite(
            evidence, "the inherited evidence directory: wrote\n",
            "- the library's test process kestrike-0123abcd (exit 0) peaked at 1 MiB resident, within its bound of "
            "32 MiB\n")

    def test_a_held_test_process_keeps_its_state_below_the_tmp_directory_the_lane_made_in_the_home_directory(self):
        """A build runner's home directory is above its checkout, and the bind, SPDK connect and soak tests make
        their state directories below `~/.tmp`, `.tmp` included, on first use. A held process makes no entry
        directly in a directory above the evidence, so the lane makes `~/.tmp` before the suite: in a home
        directory that had none, a held test process makes its state directory below it and is refused an entry
        of its own in the home directory."""
        state = 'os.makedirs(os.path.join(os.environ["HOME"], "{}/kestrike-soak-cli-tests"), 0o700)'
        self.assert_the_lane_judged_the_runner_s_rows(
            [("a state directory below .tmp in the home directory", state.format(".tmp")),
             ("a state directory below an entry of its own there", state.format(".state"))],
            "a state directory below .tmp in the home directory: wrote\n"
            "a state directory below an entry of its own there: EACCES\n")
        self.assertTrue((self.dir.resolve() / ".tmp/kestrike-soak-cli-tests").is_dir())

    def test_a_held_test_process_builds_below_the_target_directory_the_lane_made_at_the_checkout_s_top(self):
        """A case that starts the tools' launcher names it as `scripts/tool.sh` two directories above its manifest
        directory, and the launcher builds in the directory its `output` line names below the directory above its
        own, the checkout's top. A held process makes no entry directly in that top, so the lane, which runs
        there, makes `target` before the suite: in a checkout that had none, a held test process makes the
        launcher's build directory and is refused a build directory below an entry of its own in the top. The
        stand-in checkout's `scripts` is a link to this tree's, so the held process takes the top from its manifest
        directory, and this case reads the build directory's path from the launcher's text."""
        built = matched(r"(?m)^    output=\$top/(target/\S+)$", (ROOT / "scripts/tool.sh").read_text()).group(1)
        build = 'os.makedirs(os.path.join(os.environ["CARGO_MANIFEST_DIR"], "../..", {!r}))'
        self.assert_the_lane_judged_the_runner_s_rows(
            [("the launcher's build directory at the checkout's top", build.format(built)),
             ("a build directory below an entry of its own there", build.format("built/tools"))],
            "the launcher's build directory at the checkout's top: wrote\n"
            "a build directory below an entry of its own there: EACCES\n")
        self.assertTrue((self.dir.resolve() / "checkout" / built).is_dir())

    def test_a_held_lane_leaves_the_target_directory_a_checkout_holds_as_it_stands(self):
        """A checkout that has built its tools holds `target` at its top. The lane leaves that directory and the
        file below it as they stand, and a held test process makes a file beside that one."""
        kept = self.dir.resolve() / "checkout/target/tools/kept"
        kept.parent.mkdir(parents=True)
        kept.write_text("kept\n")
        made = 'open(os.path.join(os.environ["CARGO_MANIFEST_DIR"], "../../target/tools/made"), "x").write(ROW)'
        self.assert_the_lane_judged_the_runner_s_rows(
            [("a file beside the one the checkout held", made)], "a file beside the one the checkout held: wrote\n")
        self.assertEqual((kept.read_text(), (kept.parent / "made").read_text()), ("kept\n", self.PLANTED_ROW))

    def a_mkdir_that_fails_on_target(self, makes):
        """Put a stand-in `mkdir` on the lane's PATH and return the path of its mark. Called with the one argument
        `target` it runs the shell line `makes`, in which `$mkdir` is the host's `mkdir`, writes the mark and exits
        1. Every other call is the host's `mkdir`."""
        host, marked = shutil.which("mkdir"), self.dir / "mkdir-failed"
        if host is None:
            self.fail("no mkdir on PATH for the stand-in to start")
        (self.dir / "bin/mkdir").write_text(
            f'#!/usr/bin/env bash\nmkdir={shlex.quote(host)}\n[ "$*" = target ] || exec "$mkdir" "$@"\n{makes}\n'
            f"echo failed > {shlex.quote(str(marked))}\nexit 1\n")
        (self.dir / "bin/mkdir").chmod(0o755)
        return marked

    def test_a_held_lane_goes_on_where_target_was_made_behind_its_tests_of_the_name(self):
        """A process that makes `target` behind the lane's two tests of the name and ahead of its `mkdir` leaves that
        `mkdir` to fail on a directory that stands. With a `mkdir` that makes the directory and then fails, the lane
        goes on held, and a held test process makes the launcher's build directory below the directory."""
        marked = self.a_mkdir_that_fails_on_target('"$mkdir" target')
        self.assert_the_lane_judged_the_runner_s_rows(
            [("the launcher's build directory below the directory that stands",
              'os.makedirs(os.path.join(os.environ["CARGO_MANIFEST_DIR"], "../../target/tools"))')],
            "the launcher's build directory below the directory that stands: wrote\n")
        self.assertEqual(marked.read_text(), "failed\n")

    def a_held_lane_stops_at_a_failed_mkdir_of_target(self, makes):
        """Run a held lane whose `mkdir` of `target` runs `makes` and fails, and return the checkout's `target`. The
        lane stops at `suite_hold`: it prints nothing behind the step of the case that mounts, the summary names no
        hold, and `run.txt` holds the text that case's stand-in left there, which a suite that starts replaces.
        Where the kernel refuses a domain, the case skips with the refusal."""
        refusal = landlock_refusal()
        if refusal:
            self.skipTest(f"this host's kernel offers no Landlock domain that holds a directory: {refusal}")
        marked = self.a_mkdir_that_fails_on_target(makes)
        ran, evidence = self.suite_lane([])
        self.assertEqual((ran.returncode, self.behind_the_unheld_step(ran), ran.stderr, marked.read_text()),
                         (1, "", "", "failed\n"))
        self.assertNotIn(self.held_line(evidence), (self.dir / "summary.md").read_text())
        self.assertEqual((evidence / "run.txt").read_text(), "planted\n", "the suite started behind a failed mkdir")
        return evidence.parent / "target"

    def test_a_held_lane_stops_where_its_mkdir_of_target_fails_and_no_entry_stands(self):
        """A `mkdir` that fails and makes nothing stops the lane ahead of the suite."""
        self.assertFalse(os.path.lexists(self.a_held_lane_stops_at_a_failed_mkdir_of_target(":")))

    def test_a_held_lane_stops_where_its_mkdir_of_target_fails_and_a_file_stands(self):
        """A `mkdir` that fails with a regular file made under the name stops the lane ahead of the suite."""
        self.assertTrue(self.a_held_lane_stops_at_a_failed_mkdir_of_target(": > target").is_file())

    def a_held_lane_with_a_target_that_is_no_directory(self, take, error):
        """Run a held lane in a stand-in checkout where `take` made `target` an entry that is no directory, and return
        the entry's path. The lane holds the evidence, as its summary says, makes nothing in the entry's place and runs
        the suite: a held test process's build below `target` ends with `error`, the suite's output and exit status
        stand in the evidence, and `peak_bound` judges the record. Where the kernel refuses a domain, the case skips
        with the refusal."""
        refusal = landlock_refusal()
        if refusal:
            self.skipTest(f"this host's kernel offers no Landlock domain that holds a directory: {refusal}")
        taken = self.dir.resolve() / "checkout/target"
        taken.parent.mkdir()
        take(taken)
        ran, evidence = self.suite_lane(
            [("a build directory below the entry",
              'os.makedirs(os.path.join(os.environ["CARGO_MANIFEST_DIR"], "../../target/tools"))')])
        self.assertEqual((ran.returncode, ran.stderr), (1, ""), ran.stdout)
        self.assertIn("::error::the library's test process kestrike-0123abcd (exit 0) peaked at ", ran.stdout)
        self.assertIn(self.held_line(evidence), (self.dir / "summary.md").read_text())
        self.assertEqual(((evidence / "run.txt").read_text(), (evidence / "exit.txt").read_text()),
                         (f"a build directory below the entry: {error}\n", "0\n"))
        return taken

    def test_a_held_lane_leaves_a_target_that_is_a_regular_file_and_runs_the_suite(self):
        """A regular file at the checkout's `target` keeps its bytes under a held lane, and the suite runs."""
        taken = self.a_held_lane_with_a_target_that_is_no_directory(
            lambda entry: entry.write_text("taken\n"), "ENOTDIR")
        self.assertEqual((taken.is_symlink(), taken.read_text()), (False, "taken\n"))

    def test_a_held_lane_leaves_a_target_that_is_a_link_without_an_end_and_runs_the_suite(self):
        """A link at the checkout's `target` whose end does not stand names the same end behind a held lane, and the
        suite runs."""
        taken = self.a_held_lane_with_a_target_that_is_no_directory(
            lambda entry: entry.symlink_to("no-such-directory"), "ENOENT")
        self.assertEqual((os.readlink(taken), os.path.lexists(taken.parent / "no-such-directory")),
                         ("no-such-directory", False))

    def test_the_peak_runner_holds_no_directory_that_would_not_stay_held_and_starts_no_binary_it_cannot_hold(self):
        """`peak-rss.py holds` exits 0 for a directory named by its physical path, with the temporary directory beside
        it, and leaves no file in it. The file its trying process would make has a name of the call's own,
        `peak-rss.py.holds.` and 32 hexadecimal digits that differ between two calls, so no entry stands at it:
        where one does, the kernel answers the exclusive create with the name-exists error, which says nothing of
        the hold. With a file, and with a directory, at `peak-rss.py.holds` in the directory, the probe exits 0 as
        well and leaves the entry as it was. It exits 1 with the reason on standard error for the directory named through a
        link, which a test process could put elsewhere, with the temporary directory above it, the directory itself or
        below it, where a held binary could make no temporary file, and with the home directory the directory itself
        or below it, where a held binary could make nothing of its own. A home directory above it, as a build runner's
        is, is held. `run` with a directory it cannot hold writes the same reason, starts no binary, records no row
        and exits 1, so no binary runs unheld under a lane that asked for the hold. A binary `run` holds ends as it
        would unheld: the runner exits with its status and records its row."""
        refusal = landlock_refusal()
        if refusal:
            self.skipTest(f"this host's kernel offers no Landlock domain that holds a directory: {refusal}")
        base = self.dir.resolve()
        evidence, linked, beside = base / "evidence", base / "linked/evidence", base / "tmp"
        evidence.mkdir()
        beside.mkdir()
        linked.parent.symlink_to(base)
        script = str(ROOT / "scripts/peak-rss.py")
        no_domain = "peak-rss.py: no Landlock domain holds "
        through_a_link = f"{no_domain}{linked}: the path is not the directory's physical path, {evidence}\n"
        refused = f"{no_domain}{evidence}: the {{}} directory {{}} is {{}} it, where a held process makes no entry\n"
        for case, directory, places, end in (
                ("held", evidence, {}, (0, "", "")),
                ("the home directory above", evidence, {"HOME": base}, (0, "", "")),
                ("a link in the path", linked, {}, (1, "", through_a_link)),
                ("the temporary directory above", evidence, {"TMPDIR": base},
                 (1, "", refused.format("temporary", base, "above"))),
                *((f"the {kind} directory {where}", evidence, {variable: place}, (1, "", refused.format(kind, place, "in")))
                  for kind, variable in (("temporary", "TMPDIR"), ("home", "HOME"))
                  for where, place in (("the held one", evidence), ("below", evidence / kind)))):
            with self.subTest(case):
                ran = subprocess.run([sys.executable, script, "holds", str(directory)], capture_output=True, text=True,
                                     timeout=60, check=False,
                                     env={**os.environ, "TMPDIR": str(beside),
                                          **{variable: str(place) for variable, place in places.items()}})
                self.assertEqual((ran.returncode, ran.stdout, ran.stderr), end)
                self.assertEqual(list(evidence.iterdir()), [])
        # A `sitecustomize` module on `PYTHONPATH` writes the name each trying process is started with.
        site, names = base / "site", beside / "names"
        site.mkdir()
        (site / "sitecustomize.py").write_text(
            'import sys\nif sys.argv[0] == "-c" and sys.argv[-1].rpartition("/")[2].startswith("peak-rss.py.holds"):\n'
            f"    open({str(names)!r}, 'a').write(sys.argv[-1] + '\\n')\n")
        probe = dict(args=[sys.executable, script, "holds", str(evidence)], capture_output=True, text=True, timeout=60,
                     check=False, env={**os.environ, "TMPDIR": str(beside), "PYTHONPATH": str(site)})
        taken = evidence / "peak-rss.py.holds"
        for entry, make, remove in (("a file", lambda: taken.write_text("as it was\n"), taken.unlink),
                                    ("a directory", taken.mkdir, taken.rmdir)):
            with self.subTest(entry=entry):
                make()
                try:
                    before = os.lstat(taken)
                    ran = subprocess.run(**probe)
                    self.assertEqual((ran.returncode, ran.stdout, ran.stderr), (0, "", ""))
                    self.assertEqual(list(evidence.iterdir()), [taken])
                    after = os.lstat(taken)
                    self.assertEqual((after.st_ino, after.st_mode, after.st_size, after.st_mtime_ns),
                                     (before.st_ino, before.st_mode, before.st_size, before.st_mtime_ns))
                    if taken.is_file():
                        self.assertEqual(taken.read_text(), "as it was\n")
                finally:
                    remove()
        tried = names.read_text().splitlines()
        self.assertEqual(len(tried), 2, tried)
        for name in tried:
            self.assertRegex(name, rf"\A{re.escape(str(evidence))}/peak-rss\.py\.holds\.[0-9a-f]{{32}}\Z")
        self.assertNotEqual(tried[0], tried[1], "each call names a file of its own")
        started, record = beside / "started", evidence / "peak-rss.txt"
        binary = base / "kestrike-0123abcd"
        binary.write_text(f"#!{sys.executable}\nimport pathlib, sys\npathlib.Path({str(started)!r}).touch()\nsys.exit(3)\n")
        binary.chmod(0o755)
        for directory, end in ((linked, (1, "", through_a_link)), (evidence, (3, "", ""))):
            with self.subTest(run=directory):
                ran = subprocess.run([sys.executable, script, "run", str(binary)], capture_output=True, text=True,
                                     timeout=60, check=False,
                                     env=dict(os.environ, PEAK_RSS_RECORD=str(record), PEAK_RSS_HOLD=str(directory),
                                              TMPDIR=str(beside)))
                self.assertEqual((ran.returncode, ran.stdout, ran.stderr), end)
                self.assertEqual(started.exists(), directory == evidence, "a binary that is not held does not start")
                self.assertEqual(record.exists(), directory == evidence)
        self.assertRegex(record.read_text(), r"\Akestrike-0123abcd\texit 3\t[0-9]+\n\Z")

    def test_the_peak_bound_names_the_library_process_s_figure_and_fails_above_it(self):
        """The check takes the largest peak among the record's lines whose file name matches the pattern whole,
        names it in whole MiB rounded up with the bound, and exits 1 above the bound, with no matching line or with
        no record."""
        record = self.dir / "peak-rss.txt"
        record.write_text("kestrike-0a1b\texit 0\t2097152\nkestrike-0a1b\texit 0\t1048576\n"
                          "kestrike_bind-2c3d\texit 0\t9437184\nsim_worker-4e5f\tsignal 9\t9437184\n")
        check = [sys.executable, str(ROOT / "scripts/peak-rss.py"), "check", str(record), "kestrike-[0-9a-f]+"]
        for bound, code, verdict in [
            ("4096", 0, "the library's test process kestrike-0a1b (exit 0) peaked at 2048 MiB resident, within its "
                        "bound of 4096 MiB\n"),
            ("2047", 1, "the library's test process kestrike-0a1b (exit 0) peaked at 2048 MiB resident, above its "
                        "bound of 2047 MiB\n"),
        ]:
            ran = subprocess.run([*check, bound], capture_output=True, text=True, timeout=60, check=False)
            self.assertEqual((ran.returncode, ran.stdout), (code, verdict), ran.stderr)
        ran = subprocess.run([*check[:4], "sim_host-[0-9a-f]+", "4096"], capture_output=True, text=True, timeout=60,
                             check=False)
        self.assertEqual(ran.returncode, 1)
        self.assertIn("no peak resident memory recorded for a test process named sim_host-[0-9a-f]+", ran.stdout)
        # 4096 MiB is 4194304 KiB. A peak 4 KiB above it is above the bound and reads 4097 MiB, and a peak of exactly
        # the bound is within it.
        for peak, code, verdict in [
            ("4194308", 1, "the library's test process kestrike-0a1b (exit 0) peaked at 4097 MiB resident, above its "
                           "bound of 4096 MiB\n"),
            ("4194304", 0, "the library's test process kestrike-0a1b (exit 0) peaked at 4096 MiB resident, within its "
                           "bound of 4096 MiB\n"),
        ]:
            record.write_text(f"kestrike-0a1b\texit 0\t{peak}\n")
            ran = subprocess.run([*check, "4096"], capture_output=True, text=True, timeout=60, check=False)
            self.assertEqual((ran.returncode, ran.stdout), (code, verdict), ran.stderr)
        record.unlink()
        ran = subprocess.run([*check, "4096"], capture_output=True, text=True, timeout=60, check=False)
        self.assertEqual(ran.returncode, 1)
        self.assertIn("no peak resident memory recorded", ran.stdout)

    def test_the_peak_check_refuses_a_record_with_a_line_that_is_no_whole_row(self):
        """A record that holds a line other than a file name, an end and a peak of ASCII digits parted by tabs, for the
        library's process or another, a carriage return in a row, a last line with no newline behind it, or bytes that
        are no UTF-8 is no evidence of a peak: the check exits 1 and its one line on standard output, the lane's
        reason, names the record and the line."""
        record = self.dir / "peak-rss.txt"
        check = [sys.executable, str(ROOT / "scripts/peak-rss.py"), "check", str(record), "kestrike-[0-9a-f]+", "4096"]
        whole = b"kestrike-0a1b\texit 0\t2097152\n"
        no_row = "is not a file name, an end and a peak in KiB parted by tabs"
        for name, rows, verdict in [
            ("a blank line", whole + b"\n", f"peak-rss.txt line 2 {no_row}: ''\n"),
            ("two fields", whole + b"sim_worker-4e5f\tsignal 9\n", f"peak-rss.txt line 2 {no_row}: 'sim_worker-4e5f\\tsignal 9'\n"),
            ("four fields", whole + b"sim_worker-4e5f\tsignal 9\t9437184\t0\n",
             f"peak-rss.txt line 2 {no_row}: 'sim_worker-4e5f\\tsignal 9\\t9437184\\t0'\n"),
            ("the library's peak is no integer", b"kestrike-0a1b\texit 0\t20971x\n",
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t20971x'\n"),
            # The row of a process the pattern leaves out is read as the library's is.
            ("another process's peak is no integer", whole + b"sim_worker-4e5f\tsignal 9\t94371x\n",
             f"peak-rss.txt line 2 {no_row}: 'sim_worker-4e5f\\tsignal 9\\t94371x'\n"),
            # A write cut inside the digits leaves three fields with an integer last, which would read as 20 MiB.
            ("the library's row cut inside its peak", b"sim_worker-4e5f\tsignal 9\t9437184\nkestrike-0a1b\texit 0\t20971",
             "peak-rss.txt line 2 ends with no newline, as a row cut short does: 'kestrike-0a1b\\texit 0\\t20971'\n"),
            # `int` reads each of these four peaks, and the first as 0 MiB, within any bound. The runner writes none.
            ("the library's peak is negative", b"kestrike-0a1b\texit 0\t-1\n",
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t-1'\n"),
            ("a peak with an underscore", b"kestrike-0a1b\texit 0\t2_097_152\n",
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t2_097_152'\n"),
            ("a peak behind a space", b"kestrike-0a1b\texit 0\t 2097152\n",
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t 2097152'\n"),
            ("a peak in digits beyond ASCII", "kestrike-0a1b\texit 0\t\u0662\u0660\n".encode(),
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t\u0662\u0660'\n"),
            # An interpreter with the limit on integer text refuses to convert 4301 digits, and the kernel's
            # figure, a C long, has at most 19.
            ("a peak of more digits than a C long holds", b"kestrike-0a1b\texit 0\t" + b"9" * 4301 + b"\n",
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t{'9' * 4301}'\n"),
            # The check reads the record's bytes and parts its rows at newlines alone, so a carriage return stays in
            # its row. A reader that takes one for a line's end reads each of these two records as whole rows.
            ("a carriage return at the row's end", b"kestrike-0a1b\texit 0\t2097152\r\n",
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t2097152\\r'\n"),
            ("a carriage return between two rows", whole[:-1] + b"\rsim_worker-4e5f\tsignal 9\t9437184\n",
             f"peak-rss.txt line 1 {no_row}: 'kestrike-0a1b\\texit 0\\t2097152\\rsim_worker-4e5f\\tsignal 9\\t9437184'\n"),
            ("bytes that are no UTF-8", whole + b"\xff\xfe\texit 0\t1\n", None),
        ]:
            with self.subTest(name):
                record.write_bytes(rows)
                ran = subprocess.run(check, capture_output=True, text=True, timeout=60, check=False)
                self.assertEqual((ran.returncode, ran.stderr), (1, ""), ran.stdout)
                if verdict is None:
                    self.assertRegex(ran.stdout, r"\Apeak-rss\.txt is not UTF-8 text: [^\n]+\n\Z")
                else:
                    self.assertEqual(ran.stdout, verdict)

    def test_the_workspace_suite_runs_through_the_peak_runner_and_holds_the_library_to_its_bound(self):
        """The workspace lane's suite run names scripts/peak-rss.py as the host target's runner with the record in
        the evidence and the variables `suite_hold` set just before, clears an earlier record first, and checks the
        library test process against LIBRARY_PEAK_MIB once the suite's evidence and the census are in place."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nworkspace() {", 1)[1].split("\n}\n", 1)[0]
        self.assertIn('\n  runner_variable\n  RUN=(env "$RUNNER=scripts/peak-rss.py run" '
                      'PEAK_RSS_RECORD="$EVIDENCE/peak-rss.txt" WEAKEN_BUILD_RECORD="$record" "${HELD[@]}"\n'
                      '    "${STABLE_CARGO[@]}" test --locked --workspace --no-fail-fast)\n'
                      '  rm -f "$EVIDENCE/peak-rss.txt"\n  judge 60m --cfg ordinary\n', lane)
        self.assertRegex(lane, r"\n  suite_hold\n(?:  #[^\n]*\n)*  runner_variable\n")
        self.assertEqual(script.count("WEAKEN_BUILD_RECORD="), 1, "the suite's run alone starts with the build record")
        case = (ROOT / "crates/kestrike-tools/tests/weaken_orderings/check.rs").read_text()
        self.assertEqual((case.count('\nconst RECORD: &str = "WEAKEN_BUILD_RECORD";\n'), case.count("std::env::var_os(RECORD)")), (1, 1),
                         "the case on the checkout reads the variable the lane sets")
        self.assertEqual(lane.count("unheld_case"), 1, "the case runs outside the hold once, ahead of the suite")
        hold = script.split("\nsuite_hold() {", 1)[1].split("\n}\n", 1)[0]
        limit = matched(r'\n  if deadline (\d+)s python3 scripts/peak-rss\.py holds "\$EVIDENCE"; then\n', hold)
        probe = matched(r"(?m)^PROBE_SECONDS = (\d+)$", (ROOT / "scripts/peak-rss.py").read_text())
        self.assertGreater(int(limit.group(1)), int(probe.group(1)), "the probe's own bound answers ahead of the lane's")
        again = script.split("\nunheld_case() {", 1)[1].split("\n}\n", 1)[0]
        second = matched(r'\n  step unheld deadline (\d+)s "\$\{STABLE_CARGO\[@\]\}" test --locked --workspace --lib -- --exact '
                         r'"\$MOUNT_CASE"\n', again)
        self.assertNotIn("HELD", again, "the lane runs the case in every run, held or not")
        self.assertLessEqual(int(limit.group(1)) + int(second.group(1)), 90,
                             "the lane's two bounds in seconds stay inside the workspace step's margin")
        self.assertIn("\n  listings --cfg ordinary\n  unheld_case\n  suite_hold\n", lane)
        self.assertRegex(lane, r"\n  step census [^\n]*\n  peak_bound\n")
        self.assertRegex(script, r"\nLIBRARY_PEAK_MIB=\d+\n")
        bound = script.split("\npeak_bound() {", 1)[1].split("\n}\n", 1)[0]
        self.assertRegex(script, r"\nUNIT_TEST_PROCESSES=\('kestrike-\[0-9a-f\]\+' 'net_unit-\[0-9a-f\]\+' "
                                 r"'failover_unit-\[0-9a-f\]\+'\)\n")
        self.assertIn("""for process in "${UNIT_TEST_PROCESSES[@]}"; do\n    verdict=$(python3 scripts/peak-rss.py check """
                      """"$EVIDENCE/peak-rss.txt" "$process" "$LIBRARY_PEAK_MIB")""", bound)
        self.assertIn('|| fail "$verdict"', bound)
        program = script.split("\nrunner_variable() {", 1)[1].split("\n}\n", 1)[0]
        stub = self.dir / "bin" / "rustc"
        stub.write_text('#!/usr/bin/env bash\necho "rustc 1.99.0"\necho "host: aarch64-unknown-linux-gnu"\n')
        ran = subprocess.run(["bash", "-c", f'fail() {{ echo "$1" >&2; exit 1; }}\nSTABLE=1.99.0\n{{{program}\n}}\n'
                                            'echo "$RUNNER"'],
                             env=self.env, capture_output=True, text=True, timeout=30, check=False)
        self.assertEqual((ran.returncode, ran.stdout), (0, "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER\n"), ran.stderr)

    def test_a_host_target_the_runner_variable_cannot_name_fails_the_lane_once_with_that_reason(self):
        """`workspace` runs `runner_variable` in its own shell, so the function's `fail` ends the lane with its
        reason: one `::error::` line, that reason in failure.txt and one red line in the summary. A `rustc` that
        fails outright ends the lane at the function's own command, which failure.txt and the summary's last line
        name. The program is the script's shell options, ERR trap, `fail`, `on_error` and `runner_variable` and the
        lane's own call."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        lane = script.split("\nworkspace() {", 1)[1].split("\n}\n", 1)[0]
        call = matched(r'\n  ([^\n]+)\n  RUN=\(env "\$RUNNER=', lane).group(1)
        self.assertIn("runner_variable", call)
        pieces = [matched(r"^set -\w+ pipefail$", script, re.M).group(0), "STABLE=1.99.0",
                  matched(r"^trap 'on_error [^\n]*' ERR$", script, re.M).group(0)]
        pieces += [f"{name}() {{" + script.split(f"\n{name}() {{", 1)[1].split("\n}\n", 1)[0] + "\n}"
                   for name in ("fail", "on_error", "runner_variable")]
        program = "\n".join([*pieces, call, 'echo "reached $RUNNER"'])
        evidence, summary, stub = self.dir / "evidence", self.dir / "summary.md", self.dir / "bin" / "rustc"
        evidence.mkdir()
        no_host = "rustc +1.99.0 -vV names no host target\n"
        command = r"""rust-lane\.sh failed at line \d+: host=\$\(rustc "\+\$STABLE" -vV \| sed -n 's/\^host: //p'\)\n"""
        for case, body, reason, once in (("no host line", 'echo "rustc 1.99.0"', re.escape(no_host), True),
                                         ("rustc fails", "exit 1", command, False)):
            with self.subTest(case):
                stub.write_text(f"#!/usr/bin/env bash\n{body}\n")
                summary.unlink(missing_ok=True)
                ran = subprocess.run(["bash", "-c", program], env=self.env, capture_output=True, text=True, timeout=30,
                                     check=False)
                self.assertEqual(ran.returncode, 1, ran.stderr)
                self.assertRegex(ran.stdout, rf"\A::error::{reason}\Z")
                self.assertRegex((evidence / "failure.txt").read_text(), rf"\A{reason}\Z")
                reds = summary.read_text().splitlines(keepends=True)
                self.assertRegex(reds[-1], rf"\A- red: {reason}\Z")
                if once:
                    self.assertEqual(len(reds), 1, reds)

    def lock_lane(self, cargo, held=True, stop=False, name="root", link=False, stubs=()):
        """Runs the `toolchains` lane in a fresh directory `name`, holding a Cargo.lock at the start where `held` is
        true, under a stand-in Cargo whose body is `cargo`. `toolchains` starts Cargo once where the stand-in prints the
        pinned cargo-fuzz version. With `link`, the starting Cargo.lock is a link to the regular file `target.lock`
        beside the directory. `stubs` holds further stand-ins as (name, body) pairs, found on PATH ahead of the
        host's programs. With `stop`, the case sends SIGTERM to the lane once the stand-in has written its marker, and
        then lets the stand-in end."""
        stub = self.dir / "lock-bin"
        stub.mkdir()
        for program, body in (("rustup", "exit 0\n"), ("cargo", cargo), *stubs):
            (stub / program).write_text(f"#!/usr/bin/env bash\n{body}")
            (stub / program).chmod(0o755)
        root = self.dir / name
        root.mkdir(mode=0o700)
        if link:
            (self.dir / "target.lock").write_text("# tracked\n")
            (root / "Cargo.lock").symlink_to(self.dir / "target.lock")
        elif held:
            (root / "Cargo.lock").write_text("# tracked\n")
        env = dict(self.env, PATH=f"{stub}:{os.environ['PATH']}", LOCK_MARK=str(self.dir / "mark"),
                   LOCK_GO=str(self.dir / "go"))
        lane = subprocess.Popen(["bash", str(ROOT / "scripts/rust-lane.sh"), "toolchains"], cwd=root, env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        if stop:
            deadline = time.monotonic() + 30
            while not (self.dir / "mark").exists() and time.monotonic() < deadline:
                time.sleep(0.05)
            self.assertTrue((self.dir / "mark").exists(), "the stand-in Cargo started")
            lane.send_signal(signal.SIGTERM)
            (self.dir / "go").touch()
        stdout, stderr = lane.communicate(timeout=60)
        return subprocess.CompletedProcess(lane.args, lane.returncode, stdout, stderr), root

    APPEND = 'printf "# resolved\\n" >> Cargo.lock\n'
    SAME_LENGTH = 'printf "# changed\\n" > Cargo.lock\n'
    VERSION = 'echo "cargo-fuzz $CARGO_FUZZ"\n'
    LOCK_REASON = "Cargo.lock changed during the lane; a command resolved the workspace without --locked"

    def test_a_lane_fails_where_the_starting_directory_s_lock_changed_under_it(self):
        """A lane whose arm returns 0 with the starting directory's Cargo.lock changed exits 1, with the lock's reason
        as its last line and in failure.txt."""
        step, root = self.lock_lane(self.APPEND + self.VERSION)
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in Cargo wrote the lock")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual(step.stdout.splitlines()[-1], f"::error::{self.LOCK_REASON}")
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")

    def test_a_lane_that_starts_with_no_lock_passes_where_a_command_writes_one(self):
        """The same stand-in Cargo in a directory that holds no Cargo.lock at the start writes one, and the lane
        passes: the check compares a digest only where the start kept one."""
        step, root = self.lock_lane(self.APPEND + self.VERSION, held=False)
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in Cargo wrote the lock")
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertFalse((self.dir / "evidence" / "failure.txt").exists())

    def test_a_lock_removed_during_the_lane_counts_as_changed(self):
        """A stand-in Cargo that removes the starting directory's Cargo.lock fails the lane with the lock's reason,
        and the shell's own error text of the failed read stays out of the lane's standard error."""
        step, root = self.lock_lane("rm Cargo.lock\n" + self.VERSION)
        self.assertFalse((root / "Cargo.lock").exists())
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")
        self.assertNotIn("Cargo.lock", step.stderr)

    def test_a_lane_that_fails_keeps_its_own_reason_over_a_changed_lock(self):
        """A lane whose step fails after its stand-in Cargo changed the lock exits through `fail` with the step's
        reason, which failure.txt keeps; the check behind the dispatch does not run. The changed-lock case above is
        its control, with a stand-in that exits 0."""
        step, root = self.lock_lane(self.APPEND + "exit 3\n")
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in Cargo wrote the lock")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(),
                         "toolchains failed; see toolchains.txt in the evidence\n")

    def test_a_stopped_lane_exits_143_with_no_lock_check(self):
        """SIGTERM to a lane whose stand-in Cargo changed the lock ends it with 143 in exit.txt and no failure.txt:
        the stop handler exits ahead of the check. The changed-lock case above is its control, with no signal."""
        wait = 'touch "$LOCK_MARK"\nfor _ in $(seq 600); do [ -e "$LOCK_GO" ] && break; sleep 0.05; done\n'
        step, root = self.lock_lane(self.APPEND + wait + self.VERSION, stop=True)
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in Cargo wrote the lock")
        self.assertEqual(step.returncode, 143, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "exit.txt").read_text(), "143\n")
        self.assertFalse((self.dir / "evidence" / "failure.txt").exists())

    def test_a_lane_whose_lock_stays_as_it_was_passes(self):
        """A stand-in Cargo that leaves the starting directory's Cargo.lock as it was lets the lane pass with no
        failure.txt. It is the control of the cases below that replace the lock or start in a directory whose name
        ends in a newline."""
        step, root = self.lock_lane(self.VERSION)
        self.assertEqual((root / "Cargo.lock").read_text(), "# tracked\n")
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertFalse((self.dir / "evidence" / "failure.txt").exists())

    def test_a_lock_rewritten_to_bytes_of_the_same_length_counts_as_changed(self):
        """A stand-in Cargo that rewrites the lock to other bytes of the same length fails the lane with the lock's
        reason: the check compares contents, and a comparison of sizes would pass it. The no-lock case below runs
        the same stand-in and passes."""
        step, root = self.lock_lane(self.SAME_LENGTH + self.VERSION)
        self.assertEqual((root / "Cargo.lock").read_text(), "# changed\n", "the stand-in Cargo rewrote the lock")
        self.assertEqual((root / "Cargo.lock").stat().st_size, len("# tracked\n"))
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual(step.stdout.splitlines()[-1], f"::error::{self.LOCK_REASON}")
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")

    def test_a_lane_that_starts_with_no_lock_passes_where_a_command_writes_one_of_the_same_length(self):
        """The same-length stand-in in a directory that holds no Cargo.lock at the start writes one, and the lane
        passes."""
        step, root = self.lock_lane(self.SAME_LENGTH + self.VERSION, held=False)
        self.assertEqual((root / "Cargo.lock").read_text(), "# changed\n", "the stand-in Cargo wrote the lock")
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertFalse((self.dir / "evidence" / "failure.txt").exists())

    def test_a_lock_replaced_by_a_fifo_fails_the_lane_in_place_of_blocking_it(self):
        """A stand-in Cargo that leaves a FIFO with no writer at Cargo.lock fails the lane with the lock's reason
        inside the case's bound of 60 seconds."""
        step, root = self.lock_lane("rm Cargo.lock && mkfifo Cargo.lock\n" + self.VERSION)
        self.assertTrue(stat.S_ISFIFO((root / "Cargo.lock").lstat().st_mode), "the stand-in Cargo left a FIFO")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")

    def test_a_lock_replaced_by_a_link_to_equal_bytes_counts_as_changed(self):
        """A stand-in Cargo that replaces the lock with a link to a copy of its bytes fails the lane with the lock's
        reason."""
        step, root = self.lock_lane("cp Cargo.lock ../equal.lock && rm Cargo.lock && ln -s ../equal.lock Cargo.lock\n"
                                    + self.VERSION)
        self.assertTrue((root / "Cargo.lock").is_symlink(), "the stand-in Cargo left a link")
        self.assertEqual((root / "Cargo.lock").read_text(), "# tracked\n")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")

    def test_a_lane_started_in_a_directory_whose_name_ends_in_a_newline_checks_that_directory_s_lock(self):
        """Started in `root` followed by a newline, beside a `root` that holds another lock no command changes, a
        lane whose stand-in Cargo changes the starting directory's lock fails with the lock's reason."""
        (self.dir / "root").mkdir(mode=0o700)
        (self.dir / "root" / "Cargo.lock").write_text("# sibling\n")
        step, root = self.lock_lane(self.APPEND + self.VERSION, name="root\n")
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in Cargo wrote the lock")
        self.assertEqual((self.dir / "root" / "Cargo.lock").read_text(), "# sibling\n")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")

    def test_an_unchanged_lock_in_a_directory_whose_name_ends_in_a_newline_passes(self):
        """Started in `root` followed by a newline, with no `root` beside it, a lane whose stand-in Cargo leaves the
        lock as it was passes."""
        step, _ = self.lock_lane(self.VERSION, name="root\n")
        self.assertFalse((self.dir / "root").exists())
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertFalse((self.dir / "evidence" / "failure.txt").exists())

    def test_a_lane_that_starts_with_a_linked_lock_runs_no_check(self):
        """A starting Cargo.lock that is a link to a regular file keeps no digest: a stand-in Cargo that appends
        through the link changes the file it names, and the lane passes. The changed-lock case above is its control,
        with a regular file at the start."""
        step, _ = self.lock_lane(self.APPEND + self.VERSION, link=True)
        self.assertEqual((self.dir / "target.lock").read_text(), "# tracked\n# resolved\n")
        self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
        self.assertFalse((self.dir / "evidence" / "failure.txt").exists())

    def test_a_lane_whose_starting_digest_fails_or_prints_nothing_ends_ahead_of_the_dispatch(self):
        """A stand-in sha256sum that exits 1, or exits 0 and prints nothing, ends the lane at its start with exit 1
        and the start's reason in failure.txt, and neither the stand-in Cargo nor the toolchains step starts. The
        case with a lock that stays as it was is the control, with the host's sha256sum."""
        for case, body in (("fails", "exit 1\n"), ("prints nothing", "exit 0\n")):
            with self.subTest(case):
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                shutil.rmtree(self.dir / "lock-bin", ignore_errors=True)
                shutil.rmtree(self.dir / "root", ignore_errors=True)
                step, _ = self.lock_lane('touch "$LOCK_MARK"\n' + self.VERSION, stubs=(("sha256sum", body),))
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(),
                                 "sha256sum cannot read Cargo.lock at the lane's start\n")
                self.assertFalse((self.dir / "mark").exists(), "the stand-in Cargo started")
                self.assertFalse((self.dir / "evidence" / "toolchains.txt").exists())

    def checker_lane(self, lane, python, herd7=None, **env):
        """Runs `lane` from a fresh directory that holds a regular Cargo.lock and links to the checkout's
        `scripts`, `verification` and `quint`, under a stand-in `python3` whose case arms come first in `python` and
        which hands every other call to this interpreter, and a stand-in `herd7` of body `herd7` where one is given.
        LOCK_FILE names the directory's Cargo.lock for the stand-ins."""
        stub = self.dir / "lock-bin"
        stub.mkdir()
        (stub / "python3").write_text(f'#!/usr/bin/env bash\ncase "$1 $2" in\n{python}esac\nexec {sys.executable} "$@"\n')
        (stub / "python3").chmod(0o755)
        if herd7 is not None:
            (stub / "herd7").write_text(f"#!/usr/bin/env bash\n{herd7}")
            (stub / "herd7").chmod(0o755)
        root = self.dir / "root"
        root.mkdir(mode=0o700)
        for name in ("scripts", "verification", "quint"):
            (root / name).symlink_to(ROOT / name)
        (root / "Cargo.lock").write_text("# tracked\n")
        ran = subprocess.run(["bash", str(ROOT / "scripts/rust-lane.sh"), *lane], cwd=root, capture_output=True,
                             text=True, timeout=120, check=False,
                             env=dict(self.env, PATH=f"{stub}:{self.env['PATH']}", LOCK_FILE=str(root / "Cargo.lock"),
                                      STUB_EVIDENCE=str(self.dir / "evidence"), **env))
        return ran, root

    def test_a_checker_lane_whose_lock_changed_ends_ahead_of_its_judgment(self):
        """An RC11 lane whose stand-in herd7 appends to the starting directory's Cargo.lock ends with the lock's
        reason in failure.txt before its judge starts: the stand-in judge, which writes receipt.json, never runs."""
        herd7 = ('case "$1" in -version) echo "7.58, Rev: stub"; exit 0 ;; -libdir) echo /nonexistent; exit 0 ;; esac\n'
                 'printf "# resolved\\n" >> "$LOCK_FILE"\n')
        python = ('  *"judge-rc11.py identity" | *"judge-rc11.py options") exit 0 ;;\n'
                  '  *"judge-rc11.py judge") printf "{}\\n" > "$STUB_EVIDENCE/receipt.json"\n'
                  '    printf \'{"reason": "stub"}\\n\' > "$STUB_EVIDENCE/report.json"; exit 0 ;;\n')
        step, root = self.checker_lane(["rc11"], python, herd7)
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in herd7 wrote the lock")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")
        self.assertFalse((self.dir / "evidence" / "receipt.json").exists())

    def test_a_quint_shard_whose_lock_changed_ends_ahead_of_its_exit_record(self):
        """A Quint shard whose stand-in runner appends to the starting directory's Cargo.lock and exits 0 ends with
        the lock's reason in failure.txt, and the shard holds no quint.exit."""
        expected = json.loads((ROOT / "verification/quint/expected.json").read_text())
        digests = [expected[tool]["sha256"][:12] for tool in ("java", "node", "apalache", "quint")]
        home = self.dir / "home"
        quint = home / ".cache/kestrike-quint" / "-".join([*digests, expected["quint"]["install"][:12]])
        quint = quint / "npm/node_modules/.bin/quint"
        quint.parent.mkdir(parents=True)
        quint.write_text("#!/usr/bin/env bash\nexit 0\n")
        quint.chmod(0o755)
        # The stand-in answers each of the judge's commands the shard runs, `artifact` among them, so the case
        # reads no run from the environment of the process that starts it.
        python = ('  "scripts/judge-quint.py artifact") echo quint-shard-1-42-1; exit 0 ;;\n'
                  '  "scripts/judge-quint.py shard") echo one-case; exit 0 ;;\n'
                  '  "scripts/judge-quint.py identity") exit 0 ;;\n'
                  '  "quint/check.py --quint") printf "# resolved\\n" >> "$LOCK_FILE"; exit 0 ;;\n')
        step, root = self.checker_lane(["quint", "1"], python, HOME=str(home))
        self.assertIn("# resolved\n", (root / "Cargo.lock").read_text(), "the stand-in runner wrote the lock")
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((self.dir / "evidence" / "failure.txt").read_text(), f"{self.LOCK_REASON}\n")
        self.assertTrue((self.dir / "evidence" / "quint.argv").exists(), "the shard reached its runner")
        self.assertFalse((self.dir / "evidence" / "quint.exit").exists())

    def test_each_resolving_cargo_command_of_the_lane_script_passes_locked_behind_its_subcommand(self):
        """Every `test`, `check`, `clippy`, `build` and `tree` start of Cargo in the lane script, Miri's `test`
        among them, holds `--locked` as the word directly behind the subcommand. Comment lines and the Verus arm's
        message line, which quotes `cargo check` in a Python string, are left out, and every other match is judged.
        The controls are flagless lines of each spelling the matcher reads, a `-p NAME` start, a start with the flag
        behind `-p NAME` and a start whose first argument is a test filter, each of which it reports, beside the
        same lines flagged, which it passes."""
        start = re.compile(r'(?:"\$\{STABLE_CARGO\[@\]\}"|\bcargo(?: "\+\$NIGHTLY"| \+%s)?)(?: miri)? '
                           r'(?:test|check|clippy|build|tree)\b( \S+)?')
        message = 'sys.exit(f"cargo check reported '

        def judged(text):
            return [(line, found) for line in text.splitlines()
                    if not line.lstrip().startswith("#") and message not in line for found in start.finditer(line)]

        def unflagged(text):
            return [line for line, found in judged(text) if found.group(1) != " --locked"]

        script = (ROOT / "scripts/rust-lane.sh").read_text()
        self.assertEqual(unflagged(script), [])
        spellings = ["STABLE_CARGO" if "STABLE_CARGO" in found.group(0) else "NIGHTLY" if "NIGHTLY" in found.group(0)
                     else "+%s" if "+%s" in found.group(0) else "cargo" for _, found in judged(script)]
        self.assertEqual({name: spellings.count(name) for name in set(spellings)},
                         {"STABLE_CARGO": 23, "NIGHTLY": 8, "+%s": 2, "cargo": 1},
                         'starts of "${STABLE_CARGO[@]}", of cargo "+$NIGHTLY", of the printed cargo +%s miri '
                         "replay lines and of the GenMC arm's bare cargo check")
        for flagged, bare in (
                ('  step check deadline 9m "${STABLE_CARGO[@]}" check --locked --workspace',
                 '  step check deadline 9m "${STABLE_CARGO[@]}" check --workspace'),
                ('  "${STABLE_CARGO[@]}" test --locked -p kestrike --lib', '  "${STABLE_CARGO[@]}" test -p kestrike --lib'),
                ('  "${STABLE_CARGO[@]}" test --locked -p kestrike --lib',
                 '  "${STABLE_CARGO[@]}" test -p kestrike --locked --lib'),
                ('  "${STABLE_CARGO[@]}" test --locked registry_tests', '  "${STABLE_CARGO[@]}" test registry_tests'),
                ('  cargo "+$NIGHTLY" miri test --locked -p kestrike', '  cargo "+$NIGHTLY" miri test -p kestrike'),
                ("  printf 'cargo +%s miri test --locked -p kestrike'", "  printf 'cargo +%s miri test -p kestrike'"),
                ('  cargo check --locked --manifest-path x', '  cargo check --manifest-path x')):
            with self.subTest(bare):
                self.assertEqual(unflagged(flagged), [])
                self.assertEqual(unflagged(bare), [bare])

    def test_cargo_starts_the_workspace_lane_s_runner_from_a_checkout_path_that_holds_whitespace(self):
        """The workspace lane names its runner by the path from the checkout's root in one variable, whose value
        Cargo splits at whitespace before it resolves the program against its working directory. Started in a
        checkout whose path holds a space, or a no-break space, the lane goes on to its pins. With the lane's own
        value, expanded by bash as the lane expands it, Cargo started in such a checkout starts the test binary
        through scripts/peak-rss.py, which is executable in the tree: the run passes and the record holds the
        binary's row. The package is a member in a subdirectory, as the workspace's crates are, and its test
        requires that the runner's path names no file from the directory the binary runs in: Cargo resolved the
        path against the directory it was started in. That Cargo is the workflow's pinned stable, which the lane
        runs, and the `lane-script` job installs it ahead of this file; where the pin is not installed the Cargo
        cases skip."""
        self.assertTrue(os.access(ROOT / "scripts/peak-rss.py", os.X_OK), "Cargo starts the file as the program")
        cases = (("a space", "check out"), ("a no-break space", "check\u00a0out"))
        evidence = self.dir / "evidence"
        for case, name in cases:
            with self.subTest(case, step="pins"):
                shutil.rmtree(evidence, ignore_errors=True)
                (self.dir / name).mkdir()
                ran = subprocess.run(["bash", str(ROOT / "scripts/rust-lane.sh"), "workspace"], cwd=self.dir / name,
                                     env=self.env, capture_output=True, timeout=60, check=False)
                self.assertEqual(ran.returncode, 1, ran.stderr)
                failure = (evidence / "failure.txt").read_bytes()
                self.assertTrue(failure.startswith(b"DPDK metadata unavailable in "), failure)
        workflow = WORKFLOW.read_text()
        stable = matched(r'(?m)^  STABLE: "([^"\n]+)"$', workflow).group(1)
        self.assertRegex(workflow_jobs(workflow)["lane-script"],
                         r'(?s)\n +rustup toolchain install "\$STABLE" --profile minimal\n.*'
                         r"\n +run: python3 scripts/test-rust-lane\.py\n")
        # Where rustup starts Cargo, these name the pinned stable and keep rustup from fetching it here.
        record = self.dir / "peak-rss.txt"
        env = dict(os.environ, RUSTUP_TOOLCHAIN=stable, RUSTUP_AUTO_INSTALL="0", PEAK_RSS_RECORD=str(record),
                   CARGO_TARGET_DIR=str(self.dir / "target"))
        cargo = shutil.which("cargo")
        probe = cargo and subprocess.run(["rustc", "-vV"], env=env, capture_output=True, text=True, timeout=60, check=False)
        if not probe or probe.returncode or f"\nrelease: {stable}\n" not in probe.stdout:
            self.skipTest(f"no cargo and rustc {stable} on PATH; the cases below start the pinned stable's Cargo")
        lane = (ROOT / "scripts/rust-lane.sh").read_text().split("\nworkspace() {", 1)[1].split("\n}\n", 1)[0]
        value = matched(r'\n  RUN=\(env ("\$RUNNER=[^"\n]+") ', lane).group(1)
        host = matched(r"(?m)^host: (\S+)$", probe.stdout).group(1)
        env["RUNNER"] = "CARGO_TARGET_" + host.upper().replace("-", "_") + "_RUNNER"
        member = ("#[test]\nfn runs_where_the_runner_s_path_names_no_file() {\n"
                  '    assert!(!std::path::Path::new("scripts/peak-rss.py").exists());\n}\n')
        for case, name in cases:
            with self.subTest(case, step="cargo"):
                checkout = self.dir / name
                package = checkout / "crates/spaced"
                (package / "src").mkdir(parents=True)
                (checkout / "scripts").symlink_to(ROOT / "scripts")
                (checkout / "Cargo.toml").write_text('[workspace]\nmembers = ["crates/spaced"]\nresolver = "2"\n')
                (package / "Cargo.toml").write_text('[package]\nname = "spaced"\nversion = "0.0.0"\nedition = "2021"\n')
                (package / "src/lib.rs").write_text(member)
                record.unlink(missing_ok=True)
                ran = subprocess.run(["bash", "-c", f'exec env {value} "$0" test --workspace --offline', cargo],
                                     cwd=checkout, env=env, capture_output=True, text=True, timeout=300, check=False)
                self.assertEqual(ran.returncode, 0, ran.stderr)
                self.assertRegex(record.read_text(), r"\Aspaced-[0-9a-f]+\texit 0\t[0-9]+\n")

    def test_the_quint_step_budget_holds_a_cold_tool_install_and_the_run(self):
        """The Quint step's `timeout` holds every deadline the lane may spend in sequence: one fetch per declared
        archive, the `npm ci` and the run, with the margin the Kani, Miri and workspace steps keep. The run deadline
        outlasts the longest deadline a case declares, so a slow case stops at its own deadline, which names it."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        install = script.split("\nquint_install() {", 1)[1].split("\n}\n", 1)[0]
        archives = re.findall(r'\("\w+", "[\w.]+"\)', install)
        fetch = [int(m) for m in re.findall(r"step fetch deadline (\d+)m ", install)]
        npm = [int(m) for m in re.findall(r"step npm deadline (\d+)m ", install)]
        run = [int(m) for m in re.findall(r"\n  deadline (\d+)m ", script.split("\nquint() {", 1)[1].split("\n}\n", 1)[0])]
        self.assertEqual((len(archives), len(fetch), len(npm), len(run)), (4, 1, 1, 1), (archives, fetch, npm, run))
        nested = [*fetch * len(archives), *npm, *run]
        budgets = [int(m) for m in re.findall(r"--kill-after=\d+s (\d+)m", workflow_jobs(WORKFLOW.read_text())[RUNNERS["quint"]])]
        self.assertGreaterEqual(budgets[1] - sum(nested), 5, (budgets, nested))
        check = load("judge_quint", ROOT / "scripts/judge-quint.py").runner()
        self.assertGreater(run[0] * 60, max(case.deadline or check.CASE_SECONDS for case in check.cases()))

    def test_a_cold_kani_provision_builds_cargo_kani_without_ambient_overrides(self):
        self.kani_toolchain()
        root = self.dir / "home/.cache/kestrike-kani/0.68.0"
        (root / "home/complete").unlink()
        (self.dir / "run").write_text("installed\n")
        ambient = {"RUSTFLAGS": "--cfg x", "CARGO_ENCODED_RUSTFLAGS": "--cfg\x1fx", "RUSTC_WRAPPER": "sccache",
                   "CARGO_PROFILE_RELEASE_OPT_LEVEL": "0", "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": "--cfg x"}
        env = dict(self.env, **ambient, STUB_RUN=str(self.dir / "run"), STUB_ENV_DUMP=str(self.dir / "cargo-env-dump.txt"))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani", "pr"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=120, check=False)
        self.assertEqual(step.returncode, 1, step.stderr)
        received = env_dump(self.dir / "cargo-env-dump.txt")
        self.assertEqual({name: value for name, value in received.items() if name in ambient}, {})

    def test_the_kani_run_keeps_to_the_per_job_worker_bound(self):
        """The workflow bounds every lane at CARGO_BUILD_JOBS workers; the Kani run defaults to two workers for the pr
        profile and four for the scheduled one, the CPUs of a runner service's quota, or to the bound where it is
        lower, one under the default too, takes an explicit KANI_JOBS within the bound, below the default too, and
        runs with two malloc arenas."""
        self.kani_toolchain()
        # Run the real wrapper and judge against one batch per profile in an isolated tree.
        fixture = self.dir / "worker-fixture"
        (fixture / "scripts").mkdir(parents=True)
        for script in ("rust-lane.sh", "judge-kani.py", "judge-genmc.py", "judge-rc11.py", "judge-verus.py", "hit-gate.py"):
            shutil.copyfile(ROOT / "scripts" / script, fixture / "scripts" / script)
        (fixture / "crates/kestrike").mkdir(parents=True)
        (fixture / "Cargo.lock").write_text("")
        cbmc = json.loads((ROOT / "verification/kani/expected.json").read_text())["cbmc"]
        pr_case, scheduled_case = "fixture::pr_work", "fixture::scheduled_work"
        harnesses = {pr_case: 1, scheduled_case: 1}
        for path, data in (
            ("kani/expected.json", {"kani": self.env["KANI"], "package": "kestrike", "cbmc": cbmc, "sources": [],
                                    "singles": harnesses, "families": {}, "compared": list(harnesses),
                                    "argument_only": {}, "pr": [pr_case], "batch_budget": {"pr": 2, "scheduled": 2}}),
            ("verus/expected.json", {"tests": []}),
            ("verus/inventory.json", {"rows": []}),
        ):
            file = fixture / "verification" / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(json.dumps(data))
        listing = self.dir / "kani-list.json"
        run = self.dir / "run"
        run.write_text("stub Kani output\n")
        evidence = self.dir / "evidence"
        dump = self.dir / "kani-env-dump.txt"
        ambient = {name: value for name, value in self.env.items() if name not in ("CARGO_BUILD_JOBS", "KANI_JOBS")}
        ambient.update(RUNNER_TEMP=str(self.dir), STUB_RUN=str(run), STUB_LISTING=str(listing))
        for profile, env, jobs in (("pr", {"CARGO_BUILD_JOBS": "4"}, "2"), ("pr", {}, "2"), ("pr", {"CARGO_BUILD_JOBS": "2"}, "2"),
                                   ("pr", {"CARGO_BUILD_JOBS": "4", "KANI_JOBS": "4"}, "4"), ("pr", {"CARGO_BUILD_JOBS": "4", "KANI_JOBS": "3"}, "3"),
                                   ("pr", {"MALLOC_ARENA_MAX": "8"}, "2"), ("scheduled", {"CARGO_BUILD_JOBS": "4"}, "4"), ("scheduled", {}, "4"),
                                   ("scheduled", {"CARGO_BUILD_JOBS": "8"}, "4"), ("scheduled", {"CARGO_BUILD_JOBS": "3"}, "3"),
                                   ("scheduled", {"CARGO_BUILD_JOBS": "2"}, "2"), ("scheduled", {"CARGO_BUILD_JOBS": "4", "KANI_JOBS": "4"}, "4"),
                                   ("scheduled", {"CARGO_BUILD_JOBS": "4", "KANI_JOBS": "3"}, "3"),
                                   ("scheduled", {"CARGO_BUILD_JOBS": "4", "KANI_JOBS": "2"}, "2")):
            with self.subTest(profile=profile, env=env):
                listing.write_text(json.dumps({"standard-harnesses": {"src/lib.rs": sorted(harnesses)}}))
                dump.unlink(missing_ok=True)
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani", profile], cwd=fixture,
                                      env=dict(ambient, **env, STUB_ENV_DUMP=str(dump)),
                                      capture_output=True, text=True, timeout=120, check=False)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertEqual((evidence / "kani.txt").read_text(), "stub Kani output\n")
                record = json.loads((evidence / "kani-run.json").read_text())
                self.assertTrue(record["complete"], record)
                self.assertEqual(record["count"], 1)
                expected = [pr_case] if profile == "pr" else [pr_case, scheduled_case]
                self.assertEqual(record["runs"][0]["harnesses"], expected)
                argv = (evidence / "kani.argv").read_text().splitlines()
                self.assertEqual(argv[argv.index("-j") + 1], jobs, argv)
                self.assertEqual(env_dump(dump).get("MALLOC_ARENA_MAX"), "2")
                self.assertEqual(argv[argv.index("--target-dir") + 2:], ["-Z", "unstable-options", "--cbmc-args", *cbmc], argv)
        for env, reason in (
            ({"CARGO_BUILD_JOBS": "4", "KANI_JOBS": "8"}, "KANI_JOBS=8 exceeds the per-job worker bound CARGO_BUILD_JOBS=4"),
            ({"KANI_JOBS": "1"}, "the Kani judge credits only a run of 2 or more workers"),
            ({"CARGO_BUILD_JOBS": "1"}, "the Kani judge credits only a run of 2 or more workers"),
        ):
            with self.subTest(env=env):
                step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani", "pr"], cwd=fixture,
                                      env=dict(ambient, **env), capture_output=True, text=True, timeout=120, check=False)
                self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                self.assertIn(reason, (evidence / "failure.txt").read_text())
                self.assertEqual(list(evidence.glob("kani*.argv")), [], "a refused worker count recorded a batch")

    def kani_refusal(self, profile, **env):
        """Run the Kani lane for `profile` with the batch stub `cargo` and a `python3` that refuses, with exit 2 and a
        planted reason, each judge-kani.py command STUB_REFUSE names, and answers each one STUB_ANSWER names with exit 0
        and STUB_LINE as its whole output, nothing where that is empty; returns the step and the lane's failure record."""
        self.kani_toolchain()
        root = self.dir / "home/.cache/kestrike-kani/0.68.0"
        (root / "bin/cargo-kani").write_text("#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\necho 'CBMC 6.11.0'\n")
        stub = self.dir / "kani-bin"
        stub.mkdir(exist_ok=True)
        (stub / "cargo").write_text(KANI_STUB)
        (stub / "cargo").chmod(0o755)
        (stub / "python3").write_text(
            "#!/usr/bin/env bash\n"
            "if [ \"${1:-}\" = scripts/judge-kani.py ] && [ -n \"${STUB_REFUSE:-}\" ] && [[ \" ${*:2} \" == *\" $STUB_REFUSE \"* ]]; then\n"
            "  echo \"judge-kani: planted refusal of $STUB_REFUSE\" >&2\n  exit 2\nfi\n"
            "if [ \"${1:-}\" = scripts/judge-kani.py ] && [ -n \"${STUB_ANSWER:-}\" ] && [[ \" ${*:2} \" == *\" $STUB_ANSWER \"* ]]; then\n"
            "  [ -z \"${STUB_LINE:-}\" ] || echo \"$STUB_LINE\"\n  exit 0\nfi\n"
            f"exec {shlex.quote(sys.executable)} \"$@\"\n")
        (stub / "python3").chmod(0o755)
        try:
            step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani", profile], cwd=ROOT,
                                  env=dict(self.env, PATH=f"{stub}:{self.env['PATH']}", RUNNER_TEMP=str(self.dir), STUB_ROOT=str(ROOT),
                                           STUB_KANI_LOG=str(self.dir / "kani-runs.txt"), **env),
                                  capture_output=True, text=True, timeout=300, check=False)
        finally:
            (ROOT / "crates/kestrike/kani-list.json").unlink(missing_ok=True)
        failure = self.dir / "evidence" / "failure.txt"
        return step, failure.read_text() if failure.exists() else ""

    def test_a_judge_command_that_refuses_fails_the_kani_lane_with_its_own_reason(self):
        """Each judge-kani.py command whose output the Kani lane reads fails the lane with the judge's reason when it
        refuses, and a profile the declaration lacks fails before Kani is provisioned."""
        step, failure = self.kani_refusal("schedule")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("profile 'schedule' is not declared", failure)
        self.assertIn("scripts/judge-kani.py batches --profile schedule refused: ", failure)
        self.assertFalse((self.dir / "evidence" / "provision.txt").exists(), "the lane provisioned Kani for an undeclared profile")
        for command, words in (("arguments", "arguments"), ("remaining", f"record remaining --evidence {self.dir / 'evidence'}")):
            with self.subTest(command=command):
                shutil.rmtree(self.dir / "home", ignore_errors=True)
                step, failure = self.kani_refusal("pr", STUB_REFUSE=command)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn(f"judge-kani: planted refusal of {command}", failure)
                self.assertIn(f"scripts/judge-kani.py {words} refused: ", failure)
                self.assertFalse((self.dir / "evidence" / "kani-1.argv").exists(), "the lane ran a batch after a refusal")

    def test_an_answer_of_record_remaining_that_is_no_deadline_fails_the_kani_lane_before_a_batch_starts(self):
        """The lane starts a batch only under the whole seconds `record remaining` printed, and records the batch from
        the elapsed seconds printed beside them. An answer with exit 0 in which either field is missing or is no number
        fails the lane by name with the line it read, and no batch's argv is written or run."""
        evidence = self.dir / "evidence"
        for case, line in (("no line", ""), ("no elapsed seconds", "5"), ("no whole count", "soon 0.000"),
                           ("no elapsed number", "5 soon")):
            with self.subTest(case):
                shutil.rmtree(self.dir / "home", ignore_errors=True)
                (self.dir / "kani-runs.txt").unlink(missing_ok=True)
                step, failure = self.kani_refusal("pr", STUB_ANSWER="remaining", STUB_LINE=line)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertEqual(failure, f"record remaining printed no deadline: {line}\n")
                self.assertEqual(list(evidence.glob("kani*.argv")), [], "the lane recorded a batch under no deadline")
                self.assertFalse((self.dir / "kani-runs.txt").exists(), "the lane ran a batch under no deadline")

    def test_a_kani_listing_that_writes_no_file_fails_the_lane_and_leaves_an_earlier_listing_unread(self):
        """The lane removes the crate's listing before `cargo kani list` runs, so a listing step that exits 0 without
        writing one fails the lane by name, whatever an earlier run left in the crate."""
        stale = ROOT / "crates/kestrike/kani-list.json"
        # Registered before the write, so the planted listing leaves the working tree when the lane's setup raises too.
        self.addCleanup(stale.unlink, missing_ok=True)
        stale.write_text(json.dumps({"standard-harnesses": {"src/lib.rs": ["stale::harness"]}}))
        step, failure = self.kani_refusal("pr", STUB_NO_LISTING="1")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("cargo kani list wrote no kani-list.json", failure)
        self.assertFalse((self.dir / "evidence" / "kani-list.json").exists(), "the lane took an earlier run's listing")

    def test_a_lock_file_is_planted_only_where_no_name_stands(self):
        """`plant_lock` creates the file where the name is free and returns the stat of what it wrote, the fields the
        cleanup of `kani_batches` compares. Where a file stands at the name its bytes stay, and where a link to a
        missing target stands the target stays absent; each returns None, so the cleanup removes nothing."""
        lock, text = self.dir / "Cargo.lock", "planted\n"
        planted, now = plant_lock(lock, text), lock.stat()
        self.assertEqual((lock.read_text(), lock.is_symlink()), (text, False))
        self.assertEqual((planted.st_ino, planted.st_mtime_ns, planted.st_size), (now.st_ino, now.st_mtime_ns, now.st_size))
        lock.write_text("another writer's\n")
        self.assertEqual((plant_lock(lock, text), lock.read_text()), (None, "another writer's\n"))
        lock.unlink()
        target = self.dir / "missing"
        lock.symlink_to(target)
        self.assertEqual((plant_lock(lock, text), target.exists(), lock.is_symlink()), (None, False, True))

    def kani_batches(self, profile, **env):
        """Run the Kani lane for `profile` with a stub `cargo` whose Kani run prints a complete terse run of the
        harnesses its argv names, fails STUB_FAIL's harness and hangs at STUB_HANG's; returns the step, the harness
        lists in the order the lane ran them and the judge's report."""
        self.kani_toolchain()
        root = self.dir / "home/.cache/kestrike-kani/0.68.0"
        (root / "bin/cargo-kani").write_text("#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\necho 'CBMC 6.11.0'\n")
        stub = self.dir / "kani-bin"
        stub.mkdir(exist_ok=True)
        (stub / "cargo").write_text(KANI_STUB)
        (stub / "cargo").chmod(0o755)
        log = self.dir / "kani-runs.txt"
        log.unlink(missing_ok=True)
        # The lane copies the workspace Cargo.lock. The helper supplies one where the checkout holds none and removes
        # its copy only while it is still the file and the bytes this helper wrote; a lock file written in its place stays.
        lock, text = ROOT / "Cargo.lock", '[[package]]\nname = "kestrike"\nversion = "0.1.0"\n'
        planted = plant_lock(lock, text)
        try:
            step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani", profile], cwd=ROOT,
                                  env=dict(self.env, PATH=f"{stub}:{self.env['PATH']}", RUNNER_TEMP=str(self.dir), STUB_ROOT=str(ROOT),
                                           STUB_KANI_LOG=str(log), **env),
                                  capture_output=True, text=True, timeout=300, check=False)
        finally:
            (ROOT / "crates/kestrike/kani-list.json").unlink(missing_ok=True)
            if planted is not None:
                with contextlib.suppress(FileNotFoundError):
                    now = lock.stat()
                    if (now.st_ino, now.st_mtime_ns, now.st_size) == (planted.st_ino, planted.st_mtime_ns, planted.st_size) \
                            and lock.read_text() == text:
                        lock.unlink()
        ran = [line.split(" ") for line in log.read_text().splitlines()] if log.exists() else []
        self.assertTrue((self.dir / "evidence" / "report.json").exists(), step.stderr)
        return step, ran, json.loads((self.dir / "evidence" / "report.json").read_text())

    @staticmethod
    def tree_changed():
        """Whether the Kani judge's own tree predicate finds the checkout other than HEAD: a tracked file that differs
        in the working tree or the index, or an assume-unchanged or skip-worktree flag that hides one."""
        return not load("judge_kani", ROOT / "scripts/judge-kani.py").tree_state()[1]

    def assert_credited_unless_changed(self, step, report):
        """A run on a tree whose tracked files match HEAD credits; on a changed tree the judge refuses it for that alone."""
        if self.tree_changed():
            self.assertIn("records a tree whose tracked files differed", report["reason"], report)
        else:
            self.assertEqual((step.returncode, report["code"]), (0, 0), (step.stderr, report))

    def test_the_kani_lane_runs_each_batch_in_order_in_its_own_process_and_records_it(self):
        """The lane runs the declared batches of the pr and scheduled profiles in order, one `cargo kani` each with the
        profile's argument array and the batch's harnesses, writes kani-N files for each batch of these profiles of
        several batches, and records each batch in kani-run.json; a batch that fails does not stop the batches after
        it. The one-batch form, kani.KIND, is the per-job worker bound's test."""
        judge = load("judge_kani", ROOT / "scripts/judge-kani.py")
        expected = judge.declaration()
        for profile in ("pr", "scheduled"):
            with self.subTest(profile=profile):
                planned = judge.batches(expected, profile)
                shutil.rmtree(self.dir / "home", ignore_errors=True)
                step, ran, report = self.kani_batches(profile)
                self.assertEqual(ran, planned)
                evidence = self.dir / "evidence"
                present = sorted(path.name for path in evidence.iterdir() if judge.BATCH_FILE.fullmatch(path.name))
                self.assertEqual(present, sorted(name for files in judge.batch_files(len(planned)) for name in files.values()))
                run = json.loads((evidence / judge.RUN_RECORD).read_text())
                self.assertEqual(([entry["harnesses"] for entry in run["runs"]], run["count"], run["complete"], run["timeout"]),
                                 (planned, len(planned), True, None))
                lane = (ROOT / "scripts/rust-lane.sh").read_text().split("\nkani() {", 1)[1].split("\n}\n", 1)[0]
                minutes = [int(m) for m in re.findall(r'KANI_TOTAL="\$\{KANI_TOTAL:-(\d+)m\}"', lane)]
                self.assertEqual(len(minutes), 1, "the pr total is the lane's one total in minutes")
                # The scheduled profile's four workers, or the bound of the environment this test runs in where that is
                # lower; the test of the per-job worker bound holds each count against a bound it sets.
                scheduled = min(4, int(self.env.get("CARGO_BUILD_JOBS", "4")))
                self.assertEqual((run["workers"], run["total"]),
                                 (2, 60 * minutes[0]) if profile == "pr" else (scheduled, 2 * measured_run("KANI")[0]))
                for entry, files in zip(run["runs"], judge.batch_files(len(planned))):
                    self.assertEqual(entry["digests"], {kind: hashlib.sha256((evidence / name).read_bytes()).hexdigest() for kind, name in files.items()})
                    self.assertLessEqual(entry["start"], entry["end"])
                self.assert_credited_unless_changed(step, report)
        planned = judge.batches(expected, "scheduled")
        shutil.rmtree(self.dir / "home", ignore_errors=True)
        step, ran, report = self.kani_batches("scheduled", STUB_FAIL=planned[0][0])
        self.assertEqual(ran, planned, "a failed batch stopped the batches after it")
        self.assertEqual((step.returncode, report["harnesses"]), (1, {}), report)
        if not self.tree_changed():
            self.assertEqual(report["code"], 1, report)
            self.assertIn(f"(batch 1 of {len(planned)})", report["reason"])
        self.assertTrue(json.loads((self.dir / "evidence" / judge.RUN_RECORD).read_text())["complete"])

    def test_the_kani_lane_states_what_each_batch_and_the_run_took_beside_their_limits(self):
        """A Kani batch is no `step`: its exit status is the record's and the judge's to read and its output stays in
        its own file, so nothing of a batch reached the lane's output, and a job's log held no seconds to judge the
        total by. Behind each batch the lane writes the line a step writes, under the batch's stem, and behind the
        last one the line `kani-run`, the seconds since the record began beside the total. A batch's seconds are
        its own: with the first batch taking two seconds, that batch states two or more, and the figures of all
        batches together are no more than the run's. Seconds counted from the run's start are more: each batch
        behind the first would hold the first one's two again. The run's figure holds the seconds behind the last
        batch's line as well, so each batch's figure is also read against the batch's own interval in the run
        record: `record remaining` takes the interval's start ahead of the lane's reading of its `SECONDS` and
        `record batch` its end behind the batch's line, so the figure is under the interval and the one second
        whole figures round by, and a figure counted from the run's start is not, whatever the host took behind
        the last batch. The case compares the lane's figures with the lane's record and reads no clock, so a host
        on which a later batch takes two seconds or more fails no sound lane. A batch's limit is
        what the total left it, so no limit is above the total or above the limit before it, and the limits fall
        by the first batch's two seconds. The run's line holds those two seconds and names the total as the lane
        was given it."""
        judge = load("judge_kani", ROOT / "scripts/judge-kani.py")
        planned = judge.batches(judge.declaration(), "scheduled")
        total = 2 * measured_run("KANI")[0]
        step, ran, _ = self.kani_batches("scheduled", STUB_SLOW=planned[0][0])
        self.assertEqual(ran, planned)
        lines = [line for line in step.stdout.splitlines() if " took " in line and line.startswith("kani")]
        took = [matched(r"\A(\S+) took (\d+) s of its (\S+) deadline\Z", line, message=step.stdout).groups() for line in lines]
        self.assertEqual([name for name, _, _ in took], [f"kani-{index}" for index in range(1, len(planned) + 1)] + ["kani-run"],
                         step.stdout)
        seconds = [int(spent) for _, spent, _ in took]
        self.assertGreaterEqual(seconds[0], 2, "the first batch's figure holds its two seconds")
        self.assertLessEqual(sum(seconds[:-1]), seconds[-1], "a batch states its own seconds")
        # The record holds a start and an end in seconds since `begin`, each rounded to a millisecond.
        recorded = json.loads((self.dir / "evidence" / judge.RUN_RECORD).read_text())["runs"]
        self.assertEqual([entry["index"] for entry in recorded], list(range(1, len(planned) + 1)))
        self.assertEqual([(entry["index"], spent, entry["start"], entry["end"]) for spent, entry in zip(seconds, recorded)
                          if spent >= entry["end"] - entry["start"] + 1.001], [],
                         "a batch states the seconds of its own interval in the run record")
        self.assertGreaterEqual(seconds[-1], 2, "the run's figure holds the first batch's two seconds")
        limits = [int(matched(r"\A(\d+)s\Z", limit, message=step.stdout).group(1)) for _, _, limit in took[:-1]]
        self.assertLessEqual(limits[0], total)
        self.assertEqual(limits, sorted(limits, reverse=True), "a batch's limit is what the total left it")
        self.assertLessEqual(limits[1], limits[0] - 2, "the total left the second batch less the first one's two seconds")
        self.assertEqual(took[-1][2], f"{total}s")
        shutil.rmtree(self.dir / "home", ignore_errors=True)
        step, _, _ = self.kani_batches("pr", KANI_TOTAL="7m")
        self.assertIn(" of its 7m deadline", [line for line in step.stdout.splitlines() if line.startswith("kani-run took ")][0])

    def test_the_kani_scheduled_total_holds_twice_the_longest_scheduled_run_of_the_class_its_job_runs_on(self):
        """The lane script declares the measure the Kani lane's scheduled total rests on, the seconds of all batches
        of the scheduled profile's longest run on the runner class the schedule uses. A total at its measure stops
        the last batch of an ordinary night, so the total holds twice the measure, the factor a build step's
        deadline holds of its build. The total is read where it acts: the run record of a scheduled run, which the
        judge reads the total from, holds twice the measure. The comment above the measure names the class the
        measure is of, and that class is the one the workflow's job runs on."""
        judge = load("judge_kani", ROOT / "scripts/judge-kani.py")
        measure, said = measured_run("KANI")
        self.kani_batches("scheduled")
        self.assertEqual(json.loads((self.dir / "evidence" / judge.RUN_RECORD).read_text())["total"], 2 * measure)
        self.assert_names_the_class_of("kani", said)

    def test_a_kani_total_that_runs_out_in_a_later_batch_credits_nothing_and_leaves_no_process(self):
        """The total is shared: batch 1 takes two seconds of it, batch 2 is given no more than what remained when batch
        1 ended, and a batch cut off by the total, with the batches after it, reads as a timeout. No child of the run
        survives, and nothing of an earlier run with more batches or its credit stays in the evidence."""
        judge = load("judge_kani", ROOT / "scripts/judge-kani.py")
        planned = judge.batches(judge.declaration(), "scheduled")
        evidence = self.dir / "evidence"
        evidence.mkdir()
        earlier = [f"kani-{index}.{kind}" for index in range(1, len(planned) + 3) for kind in ("argv", "txt", "exit")]
        (evidence / "kani-target").mkdir()
        (evidence / "kani-baseline.md").write_text("kept\n")
        for name in (*earlier, "kani.argv", "kani-run.json", "report.json", "receipt.json", "credit.json", "exit.txt", "failure.txt"):
            (evidence / name).write_text('{"credited": true, "code": 0}\n' if name.endswith(".json") else "0\n")
        # The total leaves batch 2 started unless the lane's own work before it takes 18 seconds.
        step, ran, report = self.kani_batches("scheduled", STUB_SLOW=planned[0][0], STUB_HANG=planned[1][0], KANI_TOTAL="20s")
        self.assertEqual(ran, planned[:2])
        self.await_untracked()
        self.assertEqual(tracked(self.marker), [], "a child of the timed-out batch survived")
        self.assertEqual((step.returncode, report["credited"], report["harnesses"]), (1, False, {}), report)
        if self.tree_changed():
            self.assertIn("records a tree whose tracked files differed", report["reason"], report)
        else:
            self.assertEqual(report["code"], 3, report)
            self.assertIn("interrupted (exit 124)", report["reason"])
        # The total is shared: batch 2 was given at most the whole seconds left when batch 1 ended, after batch 1 took
        # its two seconds. A total each batch got whole would give batch 2 all 20.
        given = int(matched(r"deadline: cargo passed (\d+); stopping it", (evidence / "kani-2.txt").read_text()).group(1))
        first = json.loads((evidence / judge.RUN_RECORD).read_text())["runs"][0]
        self.assertGreaterEqual(first["end"] - first["start"], 2, first)
        self.assertLessEqual(given, int(20 - first["end"]), first)
        self.assertGreater(given, 0)
        present = sorted(path.name for path in evidence.iterdir() if judge.BATCH_FILE.fullmatch(path.name))
        self.assertEqual(present, sorted(f"kani-{index}.{kind}" for index in (1, 2) for kind in ("argv", "txt", "exit")))
        self.assertEqual((evidence / "kani-2.exit").read_text(), "124\n")
        run = json.loads((evidence / judge.RUN_RECORD).read_text())
        self.assertEqual((len(run["runs"]), run["timeout"], run["complete"]), (2, 2, False))
        self.assertFalse((evidence / "credit.json").exists(), "an earlier credit stayed beside the timed-out run")
        self.assertTrue((evidence / "kani-target").is_dir() and (evidence / "kani-baseline.md").is_file(), "the cleanup removed a file of no batch")
        self.assertFalse(json.loads((evidence / "receipt.json").read_text())["selection"]["credited"])

    def test_the_kani_run_record_holds_each_batch_as_its_child_exits(self):
        """While batch 2 runs, the record holds batch 1 alone with the digests of its files and is not complete; a
        stop of the lane then leaves exit 143, no child and no credit."""
        judge = load("judge_kani", ROOT / "scripts/judge-kani.py")
        planned = judge.batches(judge.declaration(), "scheduled")
        self.kani_toolchain()
        root = self.dir / "home/.cache/kestrike-kani/0.68.0"
        (root / "bin/cargo-kani").write_text("#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\necho 'CBMC 6.11.0'\n")
        stub = self.dir / "kani-bin"
        stub.mkdir()
        (stub / "cargo").write_text(KANI_STUB)
        (stub / "cargo").chmod(0o755)
        evidence = self.dir / "evidence"
        lane = subprocess.Popen(["bash", "scripts/rust-lane.sh", "kani", "scheduled"], cwd=ROOT, start_new_session=True,
                                env=dict(self.env, PATH=f"{stub}:{self.env['PATH']}", RUNNER_TEMP=str(self.dir), STUB_ROOT=str(ROOT),
                                         STUB_KANI_LOG=str(self.dir / "kani-runs.txt"), STUB_HANG=planned[1][0]),
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            deadline = time.monotonic() + 120
            while not (self.pids.exists() and self.pids.read_text().strip()):
                self.assertIsNone(lane.poll(), "the lane exited before batch 2 started")
                self.assertLess(time.monotonic(), deadline, "batch 2 never started")
                time.sleep(0.05)
            run = json.loads((evidence / judge.RUN_RECORD).read_text())
            self.assertEqual(([entry["index"] for entry in run["runs"]], run["complete"], run["timeout"]), ([1], False, None))
            files = judge.batch_files(len(planned))[0]
            self.assertEqual(run["runs"][0]["digests"], {kind: hashlib.sha256((evidence / name).read_bytes()).hexdigest() for kind, name in files.items()})
            self.assertEqual(run["runs"][0]["harnesses"], planned[0])
            os.killpg(lane.pid, signal.SIGTERM)
            self.assertTrue(wait_exit(lane, HANG), "the lane did not stop")
        finally:
            (ROOT / "crates/kestrike/kani-list.json").unlink(missing_ok=True)
            if lane.poll() is None:
                lane.kill()
                lane.wait()
        self.assertEqual((evidence / "exit.txt").read_text(), "143\n")
        self.await_untracked()
        self.assertEqual(tracked(self.marker), [], "a child of the stopped batch survived")
        self.assertFalse((evidence / "credit.json").exists() or (evidence / "report.json").exists())

    def test_a_stop_while_a_finished_batch_drains_leaves_no_process(self):
        """A batch's leader may exit and leave a process of its group that ignores TERM, which the lane drains for up
        to 30 seconds. A stop of the lane in that time, by the runner's SIGINT or by TERM, leaves exit 143 and no
        process of the batch before the runner's next signal. That signal is the case's subject: the runner sends
        it SIGINT_GRACE seconds behind the first, so the case keeps those seconds as its deadline. The stop's own
        lines took 0.1 s on an idle 16-core host and 0.2 s beside 400 busy loops, and a host loses the room where
        the lane's shell takes the 7.5 seconds to kill the group and write its exit record."""
        judge = load("judge_kani", ROOT / "scripts/judge-kani.py")
        planned = judge.batches(judge.declaration(), "scheduled")
        stub = self.dir / "kani-bin"
        stub.mkdir()
        (stub / "cargo").write_text(KANI_STUB)
        (stub / "cargo").chmod(0o755)
        evidence = self.dir / "evidence"
        for stop in (signal.SIGINT, signal.SIGTERM):
            with self.subTest(stop=stop.name):
                shutil.rmtree(self.dir / "home", ignore_errors=True)
                shutil.rmtree(evidence, ignore_errors=True)
                self.pids.unlink(missing_ok=True)
                self.kani_toolchain()
                root = self.dir / "home/.cache/kestrike-kani/0.68.0"
                (root / "bin/cargo-kani").write_text("#!/usr/bin/env bash\necho 'Kani Rust Verifier 0.68.0 (cargo plugin)'\necho 'CBMC 6.11.0'\n")
                lane = subprocess.Popen(["bash", "scripts/rust-lane.sh", "kani", "scheduled"], cwd=ROOT, start_new_session=True,
                                        env=dict(self.env, PATH=f"{stub}:{self.env['PATH']}", RUNNER_TEMP=str(self.dir), STUB_ROOT=str(ROOT),
                                                 STUB_KANI_LOG=str(self.dir / "kani-runs.txt"), STUB_LINGER=planned[0][0]),
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, preexec_fn=default_sigint)
                try:
                    deadline = time.monotonic() + 120
                    while not (self.pids.exists() and self.pids.read_text().strip()):
                        self.assertIsNone(lane.poll(), "the lane exited before batch 1 left its process")
                        self.assertLess(time.monotonic(), deadline, "batch 1 never left its process")
                        time.sleep(0.05)
                    left = int(self.pids.read_text().split()[0])
                    leader = os.getpgid(left)
                    # The leader's pid disappears once the lane reaps the leader.
                    while True:
                        try:
                            os.kill(leader, 0)
                        except ProcessLookupError:
                            break
                        self.assertLess(time.monotonic(), deadline, "batch 1's leader never exited")
                        time.sleep(0.05)
                    self.assertFalse((evidence / "kani-1.exit").exists(), "the drain ended before the stop")
                    self.assertEqual([pid for pid, _ in tracked(self.marker) if pid == left], [left], "the process left the group before the stop")
                    os.kill(lane.pid, stop)
                    self.assertTrue(wait_exit(lane, SIGINT_GRACE), "the lane did not stop before the runner's next signal")
                    self.assertEqual((evidence / "exit.txt").read_text(), "143\n")
                    # On a loaded host the lane can exit while the process it killed still shows in /proc, running with
                    # KILL pending.
                    self.await_untracked()
                    self.assertEqual(tracked(self.marker), [], "a process of the draining batch survived the stop")
                    self.assertFalse((evidence / "kani-1.exit").exists() or (evidence / "report.json").exists())
                finally:
                    # Whatever the subtest found, the next one starts with no lane and no process of this one.
                    (ROOT / "crates/kestrike/kani-list.json").unlink(missing_ok=True)
                    if lane.poll() is None:
                        lane.kill()
                        lane.wait()
                    self.kill_tracked()

    def stopped_lane(self, window, reason):
        """Run the shell text `window`, lines of the lane that stop themselves, with a `sleep` first on the path that
        is the host's for every argument but the one `stop_group` gives its grace, cut from scripts/rust-lane.sh.
        For that one the stand-in does not end while the case waits: it sleeps ten times HANG. A stop that waits
        for the grace then has not ended in HANG seconds, which fails the case with `reason`, and a stop that
        does not wait ends once the host has run it, however long that takes: the case judges by the shell's end
        whether a grace was sat out, and by no seconds of the stop. Return the shell's end."""
        grace = matched(r"(?m)^  sleep (\d+) &\n  grace=\$!$", (ROOT / "scripts/rust-lane.sh").read_text()).group(1)
        stand_in = self.dir / "grace"
        stand_in.mkdir()
        sleep = shlex.quote(shutil.which("sleep"))
        (stand_in / "sleep").write_text(
            f'#!/usr/bin/env bash\n[ "$1" != {grace} ] || exec {sleep} {10 * HANG}\nexec {sleep} "$@"\n')
        (stand_in / "sleep").chmod(0o755)
        try:
            return subprocess.run(["bash", "-c", window], env=dict(self.env, PATH=f"{stand_in}:{self.env['PATH']}"),
                                  capture_output=True, text=True, timeout=HANG, check=False)
        except subprocess.TimeoutExpired:
            self.fail(reason)

    def test_a_stop_between_a_leader_s_reap_and_its_drain_kills_the_group_at_once(self):
        """`deadline` reaps a batch's leader with `wait -n` and then drains its group; a stop right after the reap finds
        no process at the leader's ID and kills what remains of the group at once, as a stop during the drain does,
        without waiting out a grace for an exit already reaped. The grace is a timer that does not end while the
        case waits, so the lane's end at 143 is the verdict on a host of any speed."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        bodies = "".join(f"{name}() {{{script.split(f'{chr(10)}{name}() {{', 1)[1].split(chr(10) + '}' + chr(10), 1)[0]}\n}}\n"
                         for name in ("stop_group", "on_signal"))
        # The script's `wait` stands for deadline's `wait -n`, and its TERM arrives right after that reap.
        window = (f"EVIDENCE={shlex.quote(str(self.dir))}\nCHILD= TIMER= STARTING=\n{bodies}trap on_signal TERM INT\n"
                  "setsid bash -c \"trap '' TERM; sleep 60 &\" &\nCHILD=$!\nwait \"$CHILD\" || true\n"
                  "kill -TERM $$\nsleep 60\n")
        ran = self.stopped_lane(window, "the stop waited for a leader already reaped")
        self.assertEqual(ran.returncode, 143, ran.stderr)
        self.await_untracked()
        self.assertEqual((self.dir / "exit.txt").read_text(), "143\n")
        self.assertEqual(tracked(self.marker), [], "the group's member survived the stop")

    def test_a_stop_whose_term_ends_the_leader_ahead_of_the_wait_for_it_sits_out_no_grace(self):
        """`stop_group` sends the leader's group TERM, starts a 30-second grace and waits with `wait -n` for the
        first of the leader and the grace to end. Bash keeps a finished background job in its table only until it
        next reads a command string, and `wait -n` on the process ID of a job that is gone prints `no such job` and
        waits for the grace alone. A leader that the TERM ended, and that the shell has reaped, by the time the wait
        would start has no exit to wait for: the handler reads that with `kill -0` and goes on to the KILL at once.
        The leader here is a `sleep` that leaves at once on TERM. A DEBUG trap, which runs ahead of each command,
        brings the shell to that state at the first command of `stop_group` behind the grace's start: it waits until
        the shell has reaped the leader and then has the shell read one more command string, as the trap's own
        string is read ahead of the next command. The lane ends at 143 with the interrupted exit record and no
        process left, and its standard error holds no line of a wait that named no job. The grace the handler
        starts is a timer that does not end while the case waits, so a handler that waited for it would not end:
        the lane's end is the verdict on a host of any speed. The standard error may hold bash's line for the
        grace the handler killed, which the shell prints where it reads a command string ahead of the handler's
        wait for the grace."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        bodies = "".join(f"{name}() {{{script.split(f'{chr(10)}{name}() {{', 1)[1].split(chr(10) + '}' + chr(10), 1)[0]}\n}}\n"
                         for name in ("stop_group", "on_signal"))
        left = ('[ "${FUNCNAME[0]-}" != stop_group ] || [ -z "${grace-}" ] || '
                '{ while kill -0 "$leader" 2>/dev/null; do :; done; eval :; }')
        window = (f"EVIDENCE={shlex.quote(str(self.dir))}\nCHILD= TIMER= STARTING=\n{bodies}trap on_signal TERM INT\n"
                  f"setsid sleep 600 &\nCHILD=$!\nset -o functrace\ntrap {shlex.quote(left)} DEBUG\n"
                  "kill -TERM $$\nsleep 60\n")
        ran = self.stopped_lane(window, "the stop sat out the grace for a leader that had left")
        self.assertEqual(ran.returncode, 143, ran.stderr)
        self.assertNotIn("no such job", ran.stderr, "the handler waited for a process ID that named no job")
        self.await_untracked()
        self.assertEqual((self.dir / "exit.txt").read_text(), "143\n")
        self.assertEqual(tracked(self.marker), [], "a process of the stopped lane remains")

    def test_a_stop_while_a_deadline_starts_its_command_and_its_timer_leaves_neither(self):
        """Bash runs a trap between two commands, so a stop can reach the lane's shell behind the start of
        `deadline`'s command, or of its timer, and ahead of the line that names the process to the stop handler. A
        handler that stopped what was named there would leave the other behind the lane's exit: the command for as
        long as it runs, the timer for its whole limit. The shell here sends itself the stop from a DEBUG trap, at the
        first command behind its first background start, the command's, and in a second run behind its second, the
        timer's, once the command has written `ready` and, in the second run, the timer `timing`. Either way the
        lane ends at 143 with the interrupted exit record, the command, which writes `stopped` when a TERM reaches it
        and takes a second to leave, got the handler's TERM, and no process of the lane remains. The timer is a
        stand-in `sleep` that takes two seconds to leave on a TERM, a second more than the command, and it is not
        listed when the shell has exited: the handler waits for the timer it ends. `setsid "$@" &` forks a process
        that leads no group until the `setsid` program has called setsid(), and a TERM to a group that does not exist
        yet reaches no process. A third run holds the command's process there: a stand-in `setsid` writes `holding`
        and calls the host's `setsid` only once the handler's grace has started, which the stand-in `sleep` records
        in `grace`. The stop is sent at `holding`, and the stand-in writes `stopped` for a TERM as the command does,
        so a handler that signals the group alone leaves no `stopped`: the command starts behind the handler's TERM
        and ends by the KILL that follows the grace."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        bodies = "".join(f"{name}() {{{script.split(f'{chr(10)}{name}() {{', 1)[1].split(chr(10) + '}' + chr(10), 1)[0]}\n}}\n"
                         for name in ("stop_group", "on_signal", "deadline"))
        command = self.dir / "command"
        command.write_text("#!/usr/bin/env bash\ntrap 'touch \"$EVIDENCE/stopped\"; sleep 1; exit 143' TERM\n"
                           'touch "$EVIDENCE/ready"\nwhile :; do sleep 0.1; done\n')
        command.chmod(0o755)
        slow = self.dir / "slow"
        slow.mkdir()
        sleep = shlex.quote(shutil.which("sleep"))
        (slow / "sleep").write_text(f'#!/usr/bin/env bash\n[ "$1" != 30 ] || touch "$EVIDENCE/grace"\n'
                                    f'[ "$1" = 600 ] || exec {sleep} "$@"\n'
                                    f"trap '{sleep} 2; exit 143' TERM\ntouch \"$EVIDENCE/timing\"\n"
                                    f"while :; do {sleep} 0.1; done\n")
        (slow / "sleep").chmod(0o755)
        held = self.dir / "held"
        held.mkdir()
        (held / "setsid").write_text(f"#!/usr/bin/env bash\ntrap 'touch \"$EVIDENCE/stopped\"; {sleep} 1; exit 143' TERM\n"
                                     f'touch "$EVIDENCE/holding"\nuntil [ -e "$EVIDENCE/grace" ]; do {sleep} 0.05; done\n'
                                     f'exec {shlex.quote(shutil.which("setsid"))} "$@"\n')
        (held / "setsid").chmod(0o755)
        standins = f"{slow}:{self.env['PATH']}"
        for nth, started, written, path in ((1, "the command", ("ready",), standins), (2, "the timer", ("ready", "timing"), standins),
                                            (1, "the command ahead of its own process group", ("holding",), f"{held}:{standins}")):
            with self.subTest(started=started):
                for name in ("ready", "timing", "holding", "grace", "stopped", "exit.txt"):
                    (self.dir / name).unlink(missing_ok=True)
                stop = ('[ "${!-}" = "$last" ] || { last=$!; starts=$((starts + 1)); [ "$starts" != ' + str(nth) + ' ] || '
                        '{ until ' + " && ".join(f'[ -e "$EVIDENCE/{name}" ]' for name in written) + '; do sleep 0.05; done; '
                        'kill -TERM $$; }; }')
                window = (f"EVIDENCE={shlex.quote(str(self.dir))}\nexport EVIDENCE\nCHILD= TIMER= STARTING=\n{bodies}"
                          f"trap on_signal TERM INT\nset -o functrace\nstarts=0 last=${{!-}}\ntrap {shlex.quote(stop)} DEBUG\n"
                          f"deadline 600 {shlex.quote(str(command))}\n")
                # A process the lane left would hold a pipe of this call open, so the shell's output goes to none.
                ran = subprocess.run(["bash", "-c", window], env=dict(self.env, PATH=path),
                                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=HANG, check=False)
                try:
                    timers = [listed for _, listed in tracked(self.marker) if listed.endswith("/sleep 600")]
                    self.assertEqual(timers, [], "the lane exited ahead of the timer it had ended")
                    self.assertEqual(ran.returncode, 143)
                    self.assertEqual((self.dir / "exit.txt").read_text(), "143\n")
                    self.assertTrue((self.dir / "stopped").exists(), "the stop handler sent the command no TERM")
                    self.await_untracked()
                    self.assertEqual(tracked(self.marker), [], f"{started} outlived a stop that arrived behind its start")
                finally:
                    # Whatever the subtest found, the next one starts with no process of this one.
                    self.kill_tracked()

    def stop_as_the_shell_s_wait_takes_the_timer_s_exit(self, step, stop):
        """Bring a stop to the shell of a lane at the one point where its `wait` drops an exit. `step` runs a lane
        whose command has not ended, and `stop`, called with the process ID of the timer of that command's
        deadline, sends the timer a TERM, by itself or with one to the shell. Bash leaves a `wait` for a trapped
        signal by a jump out of its signal handler. Where the kernel has ended the shell's wait4 with the timer's
        exit and delivers the shell's TERM as that call returns, the jump drops the call's result: the kernel has
        reaped the timer, and the shell's job table holds it as running. A host makes that order when the shell
        does not run between the timer's exit and its own TERM; the case makes it by tracing the shell. It holds
        the shell in a stop, has `stop` sent and waits until the timer is a zombie, which only the held shell can
        reap. It then lets the shell run from one stop to the next, withholds a TERM on its way to the shell, and
        at the exit of the system call behind which no process stands at the timer's ID, the wait4 that reaped it,
        sends the shell a TERM and lets it go. Each step follows an event the case reads: the command's record of
        its process ID; the shell asleep, which behind that record it is only in its wait for the command and the
        timer; the timer as the one `sleep` among the shell's children in the shell's process group; the timer's
        state; the shell's stops. The lane ends the timer of an earlier deadline and does not wait for it, so that
        timer can stand beside the new one until the host has run it and the shell has reaped it, and the case
        waits until one is left. The case sends its trace and its signals to processes it started: the shell is
        the process of `step`, which the case holds, or that process's child, and the timer is a child of that
        shell; a record that names another shell's command fails the case ahead of its first trace and its first
        signal. HANG bounds each wait and decides nothing else. Returns the command's process ID.
        A kernel that refuses the trace leaves the case not run, with the refusal."""
        limit = time.monotonic() + HANG

        def awaited(event, name, ended=step.poll):
            while True:
                found = event()
                if found:
                    return found
                if ended() is not None:
                    self.fail(f"the step exited {step.returncode} ahead of {name}")
                if time.monotonic() > limit:
                    self.fail(f"{HANG} seconds passed without {name}")
                time.sleep(0.01)

        command = int(awaited(lambda: self.pids.exists() and self.pids.read_text().split(), "the command's record of its process ID")[0])
        shell = process(command)[1]
        self.assertIn(step.pid, (shell, (process(shell) or (None, None))[1]),
                      f"the shell {shell} of the command {command} is neither the step {step.pid} nor its child")
        timed = (shell, process(shell)[2], "sleep")

        def the_one_timer():
            timers = [int(entry.name) for entry in Path("/proc").iterdir()
                      if entry.name.isdigit() and (process(entry.name) or ())[1:] == timed]
            return timers if len(timers) == 1 else None

        awaited(lambda: (process(shell) or "?")[0] == "S", "the shell's sleep in its wait for the command and the timer")
        timer = awaited(the_one_timer, "the timer of the command's deadline as the shell's one timer")[0]
        try:
            trace(PTRACE_SEIZE, shell, PTRACE_O_TRACESYSGOOD)
        except PermissionError as refusal:
            self.skipTest(f"this host's kernel refuses a trace of the lane's shell: {refusal}")

        # A Popen that polled the traced shell would take a stop of it for its end, so nothing polls the step here.
        def stopped():
            status = awaited(lambda: os.waitpid(shell, os.WNOHANG)[1], "a stop of the traced shell", ended=lambda: None)
            self.assertTrue(os.WIFSTOPPED(status), f"the traced shell ended with wait status {status:#x}")
            return status

        try:
            trace(PTRACE_INTERRUPT, shell)
            stopped()
            stop(timer)
            awaited(lambda: (process(timer) or "?")[0] == "Z", "the timer's exit", ended=lambda: None)
            trace(PTRACE_SYSCALL, shell)
            while True:
                status = stopped()
                sent = os.WSTOPSIG(status)
                if sent == SYSCALL_STOP and process(timer) is None:
                    break
                # A stop that is no signal's goes on with none. A signal on its way to the shell goes on to it, a
                # TERM excepted: the shell gets its TERM at the reap.
                trace(PTRACE_SYSCALL, shell, 0 if status >> 16 or sent in (SYSCALL_STOP, signal.SIGTERM) else sent)
            os.kill(shell, signal.SIGTERM)
            trace(PTRACE_DETACH, shell)
        except BaseException:
            # A shell the case leaves in a stop of its trace would stand there until the case's own end.
            with contextlib.suppress(OSError):
                os.kill(shell, signal.SIGKILL)
            raise
        return command

    def test_a_stop_that_reaches_the_shell_as_its_wait_takes_the_timer_s_exit_ends_the_lane(self):
        """A TERM to a lane's process group reaches the shell and the timer of the command the shell waits for, and
        the timer can exit ahead of the shell's handler. A handler that then waited for the timer would wait for
        an exit the kernel has already given the shell, which is a wait for the command the handler has not
        stopped yet. The stop here reaches the miri lane's shell as its `wait` takes the timer's exit, the timer
        first. The lane ends at 143 with the interrupted exit record, its command got the handler's TERM, and no
        process of the lane remains."""
        lane = subprocess.Popen(["bash", "scripts/rust-lane.sh", "miri"], cwd=ROOT, env=self.env, start_new_session=True,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            command = self.stop_as_the_shell_s_wait_takes_the_timer_s_exit(lane, lambda timer: os.kill(timer, signal.SIGTERM))
            self.assertTrue(wait_exit(lane, HANG), "the lane did not stop")
        finally:
            if lane.poll() is None:
                lane.kill()
                lane.wait()
        self.assertEqual(lane.returncode, 143)
        self.assertEqual((self.dir / "evidence/exit.txt").read_text(), "143\n")
        self.assertIn(str(command), self.stopped.read_text().split() if self.stopped.exists() else [],
                      "the stop handler sent the command no TERM")
        self.await_untracked()
        self.assertEqual(tracked(self.marker), [], "a process of the stopped lane remains")

    def test_a_step_s_limit_that_reaches_the_shell_as_its_wait_takes_the_timer_s_exit_leaves_no_command_behind_the_step(self):
        """The workflow runs a lane under `timeout --kill-after`. At the step's limit `timeout` sends a TERM to the
        lane's shell and to its own process group, which holds the shell and the timer and not the command, a
        session of its own; behind the grace it sends the same processes a KILL. No signal of `timeout` reaches
        the command: the shell's handler alone stops it, and a handler that had not reached its stop of the
        command by the KILL would leave the command running behind the step. The limit here is an ALRM to
        `timeout`, the signal of its own timer, sent to the miri lane's step as the workflow writes it, and the
        shell gets its TERM as its `wait` takes the timer's exit. When `timeout` has exited, no process of the
        step remains, the command got the handler's TERM, the exit record is the interrupted one, and `timeout`
        exited 124, its status for a limit, with no KILL sent."""
        script = self.dir / "step.sh"
        script.write_text(self.commands["miri"] + "\n")
        step = subprocess.Popen(["bash", "--noprofile", "--norc", "-eo", "pipefail", str(script)], cwd=ROOT, env=self.env,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True,
                                preexec_fn=default_sigint)
        try:
            command = self.stop_as_the_shell_s_wait_takes_the_timer_s_exit(step, lambda _: os.kill(step.pid, signal.SIGALRM))
            self.assertTrue(wait_exit(step, HANG), "the step did not end")
        finally:
            if step.poll() is None:
                step.kill()
                step.wait()
        self.await_untracked()
        self.assertEqual(tracked(self.marker), [], "a process of the step outlived it")
        self.assertIn(str(command), self.stopped.read_text().split() if self.stopped.exists() else [],
                      "the stop handler sent the command no TERM")
        self.assertEqual((self.dir / "evidence/exit.txt").read_text(), "143\n")
        self.assertEqual(step.returncode, 124)

    def test_a_shell_that_is_not_the_step_s_gets_no_trace_and_no_signal_of_the_stop_at_the_reap(self):
        """`stop_as_the_shell_s_wait_takes_the_timer_s_exit` takes the shell from the command's record. The record
        here is of another shell's command than the step's: a stand-in shell this case started, asleep in its
        wait for a command and a timer as a lane's shell is, beside a step that is one `sleep`. The helper fails
        with the shell and the step it names, ahead of its first trace and its first signal: it does not call
        `stop`, and the stand-in shell runs on with no tracer."""
        record = (f"import os, time\nwith open({str(self.pids)!r}, 'w') as pids:\n    pids.write(f'{{os.getpid()}}\\n')\n"
                  "time.sleep(600)")
        started = dict(env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
        stand_in = subprocess.Popen(["bash", "-c", f"sleep 600 &\n{shlex.quote(sys.executable)} -c {shlex.quote(record)} &\nwait"],
                                    **started)
        step = subprocess.Popen(["sleep", "600"], **started)
        try:
            with self.assertRaisesRegex(AssertionError, f"the shell {stand_in.pid} of the command [0-9]+ is neither the "
                                        f"step {step.pid} nor its child"):
                self.stop_as_the_shell_s_wait_takes_the_timer_s_exit(
                    step, lambda timer: self.fail(f"the helper went on to its stop of the timer {timer} of a shell that is not the step's"))
            self.assertIsNone(stand_in.poll(), "the stand-in shell ended")
            self.assertIn("TracerPid:\t0\n", Path(f"/proc/{stand_in.pid}/status").read_text(), "the stand-in shell is traced")
        finally:
            for held in (stand_in, step):
                held.kill()
                held.wait()

    def deadline_kills(self, command, stop_in_limit=False):
        """Run the lane's `deadline --drain` on `command` with every `kill` it, its cleanups and the stop handler send
        logged with its status, optionally stopping the shell by TERM once the log holds the limit's TERM to the group;
        returns the shell's exit status, the logged signals sent to the batch's group in order as (status, signal)
        pairs, and those sent to a single process ID."""
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        bodies = "".join(f"{name}() {{{script.split(f'{chr(10)}{name}() {{', 1)[1].split(chr(10) + '}' + chr(10), 1)[0]}\n}}\n"
                         for name in ("stop_group", "drain_group", "on_signal", "deadline"))
        log = self.dir / "kills"
        log.unlink(missing_ok=True)
        # The stopper reads the log for the first TERM to a group, which the limit's `stop_group` sends, so the stop lands
        # inside that stop whatever the shell and its timer took to start. It gives up after ten seconds without one.
        stop = "" if not stop_in_limit else (f"(for _ in {{1..200}}; do grep -qFe ' -TERM -- -' {shlex.quote(str(log))} 2>/dev/null && "
                                             "{ builtin kill -TERM $$; break; }; sleep 0.05; done) &\n")
        run = (f"EVIDENCE={shlex.quote(str(self.dir))}\nCHILD= TIMER= STARTING=\n{bodies}"
               f"kill() {{ local code=0; builtin kill \"$@\" 2>/dev/null || code=$?; echo \"$code $*\" >> {shlex.quote(str(log))}; return \"$code\"; }}\n"
               f"trap on_signal TERM INT\n{stop}code=0\ndeadline --drain {command} || code=$?\nexit \"$code\"\n")
        # A stop during `stop_group` leaves its grace timer to run out, so the shell's output goes to no pipe a reader
        # waits on. A member that outlives its leader is an orphan, and the shell reaps it.
        ran = subprocess.run(["bash", "-c", run], env=self.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=90,
                             check=False, preexec_fn=reap_orphans)
        calls = [line.split(" ", 1) for line in log.read_text().splitlines()] if log.exists() else []
        group = [(int(code), call.split(" ")[0]) for code, call in calls if " -- -" in call]
        self.assertLessEqual(len({call.rsplit(" -", 1)[1] for _, call in calls if " -- -" in call}), 1, calls)
        single = [(int(code), call) for code, call in calls if " -- -" not in call]
        return ran.returncode, group, single

    def test_each_arm_of_a_drained_deadline_cleans_the_group_once_and_sends_nothing_to_it_once_it_is_empty(self):
        """When the limit passes, `deadline --drain` stops the batch's group with one TERM and one KILL and then leaves
        it: no drain probes or signals it after its leader's reap. When the leader exits first, the drain stops what
        remains of the group and sends nothing to the group once a probe finds it empty. A stop of the lane while the
        limit's stop runs stops the group a second time and signals no process ID the shell has already reaped, the
        fired timer's included."""
        code, group, single = self.deadline_kills("1 bash -c 'sleep 60'")
        self.assertEqual((code, [signal_ for _, signal_ in group]), (124, ["-TERM", "-KILL"]), (group, single))
        member = "bash -c 'trap \"exit 0\" TERM; while :; do sleep 0.05; done'"
        code, group, single = self.deadline_kills(shlex.quote(f"{member} & sleep 0.3").join(["600 bash -c ", ""]))
        self.assertEqual(code, 0, (group, single))
        self.assertEqual(group[:2], [(0, "-0"), (0, "-TERM")], group)
        empty = next((at for at, (status, signal_) in enumerate(group) if signal_ == "-0" and status != 0), None)
        if empty is None:
            self.fail(f"the drain never found the group empty: {group}")
        self.assertEqual(group[empty + 1:], [], "the drain signalled a group it had found empty")
        # `deadline` sends the timer TERM and returns without waiting for it, so the timer can still be listed here.
        # Its limit is longer than the wait, so a timer that was sent no TERM is still listed behind it.
        self.await_untracked()
        self.assertEqual(tracked(self.marker), [], "a member of the drained group, or the timer, survived")
        # The leader takes two seconds to exit on a TERM: the limit passes at one second, and its stop would see the
        # leader exit at three. The lane's stop comes once the limit's TERM is logged, inside that stop, and stops the
        # group again, so the group gets a second TERM before its KILL. A stop that came before the limit would send
        # the group one TERM and find no reaped timer to signal.
        code, group, single = self.deadline_kills("1 bash -c \"trap 'sleep 2; exit 0' TERM; while :; do sleep 0.05; done\"",
                                                  stop_in_limit=True)
        self.assertEqual(code, 143, (group, single))
        self.assertEqual([signal_ for _, signal_ in group], ["-TERM", "-TERM", "-KILL"], (group, single))
        self.assertEqual([call for status, call in single if status != 0], [], "the stop signalled a process ID already reaped")

    def test_a_kani_deadline_is_a_positive_base_10_count(self):
        script = (ROOT / "scripts/rust-lane.sh").read_text()
        body = script.split("\nseconds_of() {", 1)[1].split("\n}\n", 1)[0]
        for given, seconds in (("45", "45"), ("6s", "6"), ("30m", "1800"), ("210m", "12600"), ("3h", "10800"), ("010m", "600"),
                               ("08m", "480"), ("0", None), ("0m", None), ("1.5m", None), ("10d", None), ("1234567", None), ("", None)):
            with self.subTest(given=given):
                ran = subprocess.run(["bash", "-c", f"seconds_of() {{{body}\n}}\nseconds_of \"$1\"", "-", given], capture_output=True, text=True, check=False)
                self.assertEqual((ran.returncode == 0, ran.stdout.strip() or None), (seconds is not None, seconds))

    def test_the_comparison_lane_records_both_arms_and_hands_them_to_the_judge(self):
        """`kani-compare` runs its harnesses once without the declaration's CBMC arguments and once under them and records
        each command, so the judge compares two runs it can tell apart; the stub writes no export, so the judge refuses."""
        self.kani_toolchain()
        (self.dir / "run").write_text("compared\n")
        declared = json.loads((ROOT / "verification/kani/expected.json").read_text())
        names, evidence = declared["compared"][:2], self.dir / "evidence"
        ambient = {name: value for name, value in self.env.items() if name not in ("CARGO_BUILD_JOBS", "KANI_JOBS")}
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani-compare", *names], cwd=ROOT,
                              env=dict(ambient, CARGO_BUILD_JOBS="4", RUNNER_TEMP=str(self.dir), STUB_RUN=str(self.dir / "run")),
                              capture_output=True, text=True, timeout=120, check=False)
        self.assertEqual(step.returncode, 1, step.stderr)
        without = (evidence / "compare-without.argv").read_text().splitlines()
        under = (evidence / "compare-with.argv").read_text().splitlines()
        head = ["cargo", "kani", "-p", "kestrike", "--exact", "--harness", names[0], "--harness", names[1], "-j", "2", "--output-format", "terse",
                "--target-dir", str(self.dir / "kani-target"), "-Z", "unstable-options", "--export-json"]
        self.assertEqual(without, [*head, str(evidence / "compare-without.json")])
        self.assertEqual(under, [*head, str(evidence / "compare-with.json"), "--cbmc-args", *declared["cbmc"]])
        self.assertEqual([(evidence / f"compare-{arm}.exit").read_text() for arm in ("without", "with")], ["0\n", "0\n"])
        self.assertEqual((evidence / "exit.txt").read_text(), "2\n")
        failure = (evidence / "failure.txt").read_text()
        self.assertIn("the comparison refused", failure)
        self.assertIn("compare-without.json", failure)
        (evidence / "failure.txt").unlink()
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani-compare"], cwd=ROOT, env=dict(ambient, RUNNER_TEMP=str(self.dir), STUB_RUN=str(self.dir / "run")),
                              capture_output=True, text=True, timeout=120, check=False)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("usage: rust-lane.sh kani-compare HARNESS...", (evidence / "failure.txt").read_text())

    def test_the_kani_lane_clears_every_target_scoped_cargo_override(self):
        self.kani_toolchain()
        ambient = {
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": "--cfg x", "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER": "/elsewhere/ld",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER": "/elsewhere/run", "CARGO_TARGET_DIR": "/elsewhere/target",
            "RUSTFLAGS": "--cfg x", "CARGO_ENCODED_RUSTFLAGS": "--cfg\x1fx", "CARGO_BUILD_RUSTFLAGS": "--cfg x",
            "CARGO_BUILD_TARGET": "aarch64-unknown-linux-gnu", "RUSTC_WRAPPER": "sccache", "CARGO_PROFILE_DEV_DEBUG_ASSERTIONS": "false",
            "CARGO_ALIAS_KANI": "run --bin fake",
        }
        (self.dir / "run").write_text("listed\n")
        env = dict(self.env, **ambient, RUNNER_TEMP=str(self.dir), STUB_RUN=str(self.dir / "run"), STUB_ENV_DUMP=str(self.dir / "cargo-env-dump.txt"))
        try:
            step = subprocess.run(["bash", "scripts/rust-lane.sh", "kani", "pr"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=120, check=False)
        finally:
            (ROOT / "crates/kestrike/kani-list.json").unlink(missing_ok=True)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertNotIn("survived clearing", step.stderr)
        received = env_dump(self.dir / "cargo-env-dump.txt")
        self.assertEqual(received.get("CARGO_TARGET_DIR"), f"{self.dir}/kani-target")
        survived = {name: value for name, value in received.items()
                    if name != "CARGO_TARGET_DIR" and (name in ambient or name.startswith(("RUSTC", "CARGO_TARGET_", "CARGO_PROFILE_", "CARGO_BUILD_RUSTC", "CARGO_ALIAS_")))}
        self.assertEqual(survived, {})

    def test_a_cache_keyed_without_patch_names_is_provisioned_afresh(self):
        import hashlib

        recipe = ROOT / "verification/genmc/provision.sh"
        patches = sorted((ROOT / "verification/genmc/patches").glob("*.patch"))
        contents_only = hashlib.sha256(b"nightly-2026-07-27\n" + b"".join(p.read_bytes() for p in [recipe, *patches])).hexdigest()[:16]
        self.genmc_toolchain(key=contents_only)
        (self.dir / "run").write_text("    Checking kernels v0.0.0\n")
        env = dict(self.env, STUB_RUN=str(self.dir / "run"))
        with self.genmc_std_link():
            step = subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=120, check=False)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("provision failed", (self.dir / "evidence" / "failure.txt").read_text())

    def test_a_narrower_genmc_profile_leaves_no_output_of_a_wider_one(self):
        self.genmc_toolchain()
        evidence = self.dir / "evidence"
        evidence.mkdir(exist_ok=True)
        for name in ("genmc-grace2-seq.txt", "genmc-grace2-seq.exit", "genmc-grace2-weakpin.dot"):
            (evidence / name).write_text("stale\n")
        (self.dir / "run").write_text("    Checking kernels v0.0.0\n")
        with self.genmc_std_link():
            subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr"], cwd=ROOT, env=dict(self.env, STUB_RUN=str(self.dir / "run")),
                           capture_output=True, text=True, timeout=120, check=False)
        self.assertEqual(sorted(path.name for path in evidence.glob("genmc-grace2-*")), [])
        self.assertNotIn("outside the pr profile", (evidence / "report.json").read_text())

    def test_a_genmc_case_list_runs_only_its_cases_and_leaves_no_receipt(self):
        self.genmc_toolchain()
        evidence = self.dir / "evidence"
        (self.dir / "run").write_text("    Checking genmc-kernels v0.0.0\n")
        env = dict(self.env, STUB_RUN=str(self.dir / "run"))
        with self.genmc_std_link():
            listed = subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr", "sb_sc", "join-production"], cwd=ROOT, env=env,
                                    capture_output=True, text=True, timeout=120, check=False)
        self.assertEqual(listed.returncode, 0, listed.stderr)
        self.assertEqual(sorted(path.name for path in evidence.glob("genmc-*.argv")), ["genmc-join-production.argv", "genmc-sb_sc.argv"])
        rebuilt = re.compile(r"^\s*(?:Checking|Compiling) genmc-kernels v", re.M)
        for case in ("sb_sc", "join-production"):
            log = evidence / f"check-{case}.txt"
            self.assertTrue(log.is_file() and rebuilt.search(log.read_text()), f"{case} leaves the rebuild evidence run reads")
        for name in ("receipt.json", "report.json", "credit.json", "exit.txt"):
            self.assertFalse((evidence / name).exists(), name)
        packages = ROOT / "verification/genmc/packages"
        refusals = ((("grace2-seq",), "grace2-seq is no GenMC case of the pr profile"),
                    (("join-production\nzzz",), "join-production\nzzz is no GenMC case of the pr profile"),
                    (("join-production\n../escape",), "join-production\n../escape is no GenMC case"),
                    ((" join-production",), " join-production is no GenMC case of the pr profile"),
                    (("join-production", "join-production"), "join-production is named more than once"))
        for index, (arguments, text) in enumerate(refusals):
            fresh = self.dir / f"refused-{index}"
            before = {argument: (packages / f"run-{argument}").exists() for argument in arguments}
            with self.subTest(arguments=arguments), self.genmc_std_link():
                refused = subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr", "sb_sc", *arguments], cwd=ROOT,
                                         env=dict(env, EVIDENCE=str(fresh)), capture_output=True, text=True, timeout=120, check=False)
                self.assertEqual(refused.returncode, 1)
                self.assertIn(text, (fresh / "failure.txt").read_text())
                self.assertEqual({argument: (packages / f"run-{argument}").exists() for argument in arguments}, before)
                self.assertEqual(sorted(path.name for path in fresh.glob("check-*")) + sorted(path.name for path in fresh.glob("genmc-*")), [])
        for config in ({"build": {"target-dir": str(self.dir / "elsewhere")}}, {"build": {"build-dir": str(self.dir / "elsewhere")}}):
            for arguments in (("sb_sc",), ()):
                shaped = self.dir / f"shaped-{len(arguments)}-{next(iter(config['build']))}"
                with self.subTest(config=config, arguments=arguments), self.genmc_std_link():
                    refused = subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr", *arguments], cwd=ROOT,
                                             env=dict(env, EVIDENCE=str(shaped), STUB_CARGO_CONFIG=json.dumps(config)),
                                             capture_output=True, text=True, timeout=120, check=False)
                    self.assertEqual(refused.returncode, 1)
                    self.assertIn(f"build.{next(iter(config['build']))}", (shaped / "config.txt").read_text())
                    self.assertEqual(sorted(path.name for path in shaped.glob("check-*")), [])
                    self.assertFalse((self.dir / "elsewhere").exists())
        full = self.dir / "full"
        with self.genmc_std_link():
            subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr"], cwd=ROOT, env=dict(env, EVIDENCE=str(full)), capture_output=True,
                           text=True, timeout=120, check=False)
        profile = subprocess.run([sys.executable, "scripts/judge-genmc.py", "cases", "--profile", "pr"], cwd=ROOT, capture_output=True,
                                 text=True, check=True).stdout.split()
        self.assertEqual(sorted(path.name.removesuffix(".argv").removeprefix("genmc-") for path in full.glob("genmc-*.argv")), sorted(profile))
        self.assertTrue((full / "receipt.json").is_file(), "a full-profile run writes its receipt")
        self.assertTrue((full / "exit.txt").is_file(), "a full-profile run records the judgment's exit")
        # A full-profile judgment covers the case outputs it read, so a case-list run that replaces them removes it.
        (full / "credit.json").write_text(json.dumps({"refusals": []}))
        (self.dir / "summary.md").unlink(missing_ok=True)
        with self.genmc_std_link():
            partial = subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr", "sb_sc"], cwd=ROOT, env=dict(env, EVIDENCE=str(full)),
                                     capture_output=True, text=True, timeout=120, check=False)
        self.assertEqual(partial.returncode, 0, partial.stderr)
        self.assertEqual(sorted(path.name for path in full.glob("genmc-*.argv")), ["genmc-sb_sc.argv"])
        for name in ("receipt.json", "report.json", "credit.json", "exit.txt"):
            self.assertFalse((full / name).exists(), f"a case-list run keeps the {name} of an earlier full-profile run")
        subprocess.run(["bash", "scripts/rust-lane.sh", "summary", "genmc", "pr"], cwd=ROOT, env=dict(env, EVIDENCE=str(full)),
                       capture_output=True, text=True, timeout=120, check=True)
        self.assertIn("### GenMC pr profile: red", (self.dir / "summary.md").read_text())

    def test_the_genmc_lane_builds_its_cases_under_the_pinned_compiler_only(self):
        self.genmc_toolchain()
        ambient = {
            "RUSTC": "/elsewhere/rustc", "RUSTC_WRAPPER": "sccache", "RUSTC_WORKSPACE_WRAPPER": "sccache",
            "CARGO_BUILD_RUSTC": "/elsewhere/rustc", "CARGO_BUILD_RUSTC_WRAPPER": "sccache",
            "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER": "sccache", "CARGO_BUILD_TARGET": "aarch64-unknown-linux-gnu",
            "RUSTFLAGS": "--cfg x", "CARGO_ENCODED_RUSTFLAGS": "--cfg\x1fx", "CARGO_BUILD_RUSTFLAGS": "--cfg x",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS": "--cfg x",
            "CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER": "/elsewhere/ld", "CARGO_TARGET_DIR": "/elsewhere/target",
            "CARGO_PROFILE_DEV_DEBUG_ASSERTIONS": "false",
        }
        (self.dir / "run").write_text("    Checking kernels v0.0.0\n")
        env = dict(self.env, **ambient, CARGO_BUILD_JOBS="4", STUB_RUN=str(self.dir / "run"), STUB_ENV_DUMP=str(self.dir / "cargo-env-dump.txt"))
        with self.genmc_std_link():
            step = subprocess.run(["bash", "scripts/rust-lane.sh", "genmc", "pr"], cwd=ROOT, env=env, capture_output=True, text=True, timeout=120)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the GenMC judgment refused", (self.dir / "evidence" / "failure.txt").read_text())
        received = env_dump(self.dir / "cargo-env-dump.txt")
        pinned = {"RUSTUP_TOOLCHAIN": "nightly-2026-07-27", "RUSTC": str(self.rustc),
                  "RUSTC_WRAPPER": "", "RUSTC_WORKSPACE_WRAPPER": "", "CARGO_BUILD_JOBS": "4"}
        survived = {name: value for name, value in received.items()
                    if name not in pinned and (name in ambient or name.startswith(("RUSTC", "CARGO_TARGET_", "CARGO_PROFILE_", "CARGO_BUILD_RUSTC")))}
        self.assertEqual(survived, {})
        self.assertEqual({name: received.get(name) for name in pinned}, pinned)
        evidence = self.dir / "evidence"
        try:
            self.assertEqual(json.loads((evidence / "cargo-config.json").read_text()), {})
        except (OSError, ValueError) as error:
            self.fail(f"the lane recorded no readable cargo configuration: {error}")
        for name in ("sb_sc", "wrap_falsifier"):
            self.assertEqual((evidence / f"genmc-{name}.env").read_text().splitlines(), [
                f"CASE={name}", "RUSTUP_TOOLCHAIN=nightly-2026-07-27", f"RUSTC={pinned['RUSTC']}", "RUSTC_WRAPPER=", "RUSTC_WORKSPACE_WRAPPER=",
            ])

    def test_each_recorded_rc11_command_is_the_command_herd7_received(self):
        libdir, received = self.dir / "herdlib", self.dir / "received"
        libdir.mkdir()
        received.mkdir()
        for name in ("rc11.cat", "stdlib.cat"):
            (libdir / name).write_text("let x = 0\n")
        stub = self.dir / "bin" / "herd7"
        stub.write_text(
            "#!/usr/bin/env bash\n"
            'case "$1" in -version) echo "7.58, Rev: stub"; exit 0 ;; -libdir) echo "$HERD_LIBDIR"; exit 0 ;; esac\n'
            'printf \'%s\\n\' "$0" "$@" > "$STUB_RECEIVED/$(basename "${@: -1}" .litmus).argv"\n'
        )
        stub.chmod(0o755)
        step = subprocess.run(
            ["bash", "scripts/rust-lane.sh", "rc11"], cwd=ROOT, capture_output=True, text=True, timeout=60,
            env=dict(self.env, HERD_LIBDIR=str(libdir), STUB_RECEIVED=str(received)),
        )
        self.assertEqual(step.returncode, 1, step.stderr)
        tests = sorted(path.stem for path in (ROOT / "verification/rc11/litmus").glob("*.litmus"))
        self.assertEqual(len(tests), len(json.loads((ROOT / "verification/rc11/expected.json").read_text())["tests"]))
        self.assertEqual(sorted(path.stem for path in received.glob("*.argv")), tests)
        for name in tests:
            with self.subTest(test=name):
                recorded = (self.dir / "evidence" / f"herd-{name}.argv").read_text().splitlines()
                self.assertEqual(recorded, (received / f"{name}.argv").read_text().splitlines())
                self.assertEqual(recorded[1:5], ["-model", "rc11.cat", "-speedcheck", "false"])

    def test_cancelled_fuzz_step_leaves_no_process(self):
        for lane in ("fuzz", "fuzz-smoke"):
            with self.subTest(lane=lane):
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                self.pids.unlink(missing_ok=True)
                self.assertEqual(self.cancel(lane, self.commands[lane]), [])
                self.assertIn("cargo-fuzz 0.13.2", self.pins_written())

    def campaign_fuzz(self, build_exit=0, worker_exit=0, fuzz_exit=0, frame_runs: Optional[int] = 1000, frame_exit=0, worker_script=None, **env):
        """Run the fuzz lane past the frame smoke into `campaign_fuzz` with a stubbed instrumented worker.

        The cargo stub records the environment of the instrumented build and exits `build_exit`; the
        stubbed worker it names writes one seed and exits `worker_exit` on `--seeds`, and exits
        `fuzz_exit` on `--fuzz` with no output, unless `worker_script` replaces it. The frame run reports
        `frame_runs` runs and exits `frame_exit`; when `STUB_FRAME_ARGS` names a file, the stub writes the
        frame run's arguments there, one per line. Return the step and the build's recorded environment.
        """
        seeds = len(subprocess.run(["git", "-C", "crates/kestrike/fuzz", "ls-files", "corpus/frame"], cwd=ROOT,
                                   capture_output=True, text=True, check=True).stdout.splitlines())
        (self.dir / "run").write_text(f"INFO: seed corpus: files: {seeds} min: 1b max: 1b\nDone {frame_runs or seeds + 1} runs in 61 second(s)\n")
        worker = self.dir / "bin" / "sim_worker"
        worker.write_text(worker_script or (
            "#!/usr/bin/env bash\n"
            f'case "$1" in\n  --seeds) touch "$3/upload.input"; exit {worker_exit} ;;\n  --fuzz) exit {fuzz_exit} ;;\nesac\nexit 0\n'
        ))
        worker.chmod(0o755)
        build = {"reason": "compiler-artifact", "target": {"name": "sim_worker"}, "executable": str(worker)}
        (self.dir / "bin" / "cargo").write_text(
            "#!/usr/bin/env bash\n"
            'case " $* " in\n'
            '  *" fuzz --version "*) echo "cargo-fuzz $CARGO_FUZZ"; exit 0 ;;\n'
            '  *" --test sim_worker "*)\n'
            '    if [ -n "${CARGO_ENCODED_RUSTFLAGS+set}" ]; then echo "encoded=[$CARGO_ENCODED_RUSTFLAGS] RUSTFLAGS=[$RUSTFLAGS]"; '
            'else echo "encoded unset RUSTFLAGS=[$RUSTFLAGS]"; fi > "$STUB_BUILD_ENV"\n'
            '    echo "units=[${CARGO_PROFILE_RELEASE_CODEGEN_UNITS-unset}]" >> "$STUB_BUILD_ENV"\n'
            f"    echo '{json.dumps(build)}'; exit {build_exit} ;;\n"
            '  *" fuzz run "*" frame "*) [ -z "${STUB_FRAME_ARGS:-}" ] || printf \'%s\\n\' "$@" > "$STUB_FRAME_ARGS"; '
            f'cat "$STUB_RUN"; exit {frame_exit} ;;\n'
            '  *) cat "$STUB_RUN"; exit 0 ;;\n'
            "esac\n"
        )
        (self.dir / "bin" / "nm").write_text("#!/usr/bin/env bash\nprintf '0000 T __asan_init\\n0000 T LLVMFuzzerRunDriver\\n'\n")
        (self.dir / "bin" / "nm").chmod(0o755)
        recorded = self.dir / "campaign-build-env.txt"
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "fuzz"], cwd=ROOT, capture_output=True, text=True, timeout=120, check=False,
                              env=dict(self.env, **env, STUB_RUN=str(self.dir / "run"), STUB_BUILD_ENV=str(recorded)))
        return step, recorded.read_text() if recorded.exists() else ""

    def test_a_worker_target_credits_only_with_a_generated_pass(self):
        """Each worker target's timed run must report a positive non-seed pass count; seed passes and executions
        past the seeds earn nothing."""
        def line(target, *checkpoint):
            head = f"fuzz: {target} executed=500 pass=300 unsuccessful=0 invalid=200 incomplete=0 unsupported=0 failure=0"
            return " ".join([head, *checkpoint])

        whole = {"campaign": line("campaign", "nonseed_pass=3"), "record": line("record", "nonseed_pass=7"),
                 "wire": line("wire", "nonseed_pass=9")}
        cases = (
            ("every target passes a generated input", {}, None),
            ("a campaign without a generated pass", {"campaign": line("campaign", "nonseed_pass=0")},
             "the campaign run earned no credit: no generated input passed the oracle"),
            ("a parser without a generated pass", {"record": line("record", "nonseed_pass=0")},
             "the record run earned no credit: no generated input passed the oracle"),
            ("a counts line without the checkpoint", {"wire": line("wire")},
             "the wire run earned no credit: no generated input passed the oracle"),
        )
        for name, lines, failure in cases:
            with self.subTest(name):
                shutil.rmtree(self.dir / "evidence", ignore_errors=True)
                plan = {"seeds": {}, "lines": {**whole, **lines}}
                step, _ = self.campaign_fuzz(worker_script=FUZZ_WORKER, STUB_FUZZ_PLAN=json.dumps(plan))
                evidence = self.dir / "evidence"
                if failure is None:
                    self.assertEqual(step.returncode, 0, step.stdout + step.stderr)
                    recorded = json.loads((evidence / "fuzz.json").read_text())
                    self.assertEqual(recorded["campaign"]["nonseed_pass"], 3)
                    self.assertEqual(recorded["parsers"]["record"]["nonseed_pass"], 7)
                else:
                    self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
                    self.assertEqual((evidence / "failure.txt").read_text(), failure + "\n")

    def test_the_frame_run_passes_the_tracked_dictionary_and_its_nonzero_exit_fails_the_lane(self):
        """The lane names the fuzz directory relative to the checkout, so the frame run's `-dict` must name
        the tracked dictionary by an absolute path that resolves to it, after the `--` that hands it to libFuzzer.
        libFuzzer exits 1 for a dictionary it cannot read or parse, so the lane must fail on the frame run's
        nonzero exit, with passing seed and run counts, before the campaign build starts."""
        args = self.dir / "frame-args.txt"
        step, recorded = self.campaign_fuzz(frame_exit=1, STUB_FRAME_ARGS=str(args))
        self.assertTrue(args.exists(), step.stdout + step.stderr)
        lines = args.read_text().splitlines()
        dicts = [(at, arg.removeprefix("-dict=")) for at, arg in enumerate(lines) if arg.startswith("-dict=")]
        self.assertEqual(len(dicts), 1, dicts)
        at, path = dicts[0]
        self.assertIn("--", lines)
        self.assertGreater(at, lines.index("--"), lines)
        self.assertTrue(os.path.isabs(path), path)
        self.assertTrue(os.path.exists(path), path)
        self.assertTrue(os.path.samefile(path, ROOT / "crates/kestrike/fuzz/frame.dict"), path)
        evidence = self.dir / "evidence"
        self.assertEqual(step.returncode, 1, step.stdout + step.stderr)
        self.assertEqual((evidence / "exit.txt").read_text(), "1\n")
        self.assertEqual((evidence / "failure.txt").read_text(), "the fuzz run exited 1; crash inputs are in artifacts/\n")
        self.assertEqual(recorded, "", "the campaign build never starts")

    def test_a_frame_run_with_no_input_past_its_seeds_fails_the_lane(self):
        step, recorded = self.campaign_fuzz(frame_runs=None)
        self.assertNotEqual(step.returncode, 0, step.stdout)
        self.assertIn("the run executed no input past its", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertEqual(recorded, "", "the campaign build never starts")

    def test_the_instrumented_worker_builds_without_ambient_encoded_rustflags(self):
        """Cargo reads CARGO_ENCODED_RUSTFLAGS before RUSTFLAGS, so an ambient value would replace the
        sanitizer and coverage flags the campaign build sets."""
        step, recorded = self.campaign_fuzz(worker_exit=1, CARGO_ENCODED_RUSTFLAGS="--cfg\x1fx")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the worker wrote no campaign seeds", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertTrue(recorded, "the instrumented build never ran")
        self.assertTrue(recorded.startswith("encoded unset RUSTFLAGS=[-Zsanitizer=address "), recorded)

    def test_the_instrumented_worker_builds_at_the_lanes_unit_count_and_the_pins_name_it(self):
        """The worker's target holds Kestrike's module tree, so its instrumented release build runs at
        `LIBRARY_TEST_UNITS` codegen units, whatever count the step's environment names, and `pins.txt`, which
        the lane's receipt binds, holds the count."""
        units = re.findall(r"^LIBRARY_TEST_UNITS=(\d+)$", (ROOT / "scripts/rust-lane.sh").read_text(), re.M)
        self.assertEqual(len(units), 1, units)
        step, recorded = self.campaign_fuzz(worker_exit=1, CARGO_PROFILE_RELEASE_CODEGEN_UNITS="1")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the worker wrote no campaign seeds", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertEqual(recorded.splitlines()[1:], [f"units=[{units[0]}]"], recorded)
        self.assertIn(f"- release codegen units {units[0]} (CARGO_PROFILE_RELEASE_CODEGEN_UNITS), the instrumented worker build\n",
                      (self.dir / "evidence" / "pins.txt").read_text())

    def test_an_interrupted_campaign_step_records_its_exit(self):
        """The frame run records exit 0 before the campaign; a campaign step that passes its deadline must
        record 124 so the receipt reads a timeout, not a tool failure."""
        for name, kwargs, failure in (("build", {"build_exit": 124}, "the instrumented worker build exited 124"),
                                      ("seeds", {"worker_exit": 124}, "the worker wrote no campaign seeds")):
            with self.subTest(step=name):
                step, _ = self.campaign_fuzz(**kwargs)
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn(failure, (self.dir / "evidence" / "failure.txt").read_text())
                self.assertEqual((self.dir / "evidence" / "exit.txt").read_text(), "124\n")

    def test_a_seed_pass_without_a_counts_line_fails_with_its_exit_code(self):
        """A worker that exits before its counts line, refused or killed, leaves nothing for `grep` to
        match; the lane's failure still names the seed pass and its exit code."""
        step, _ = self.campaign_fuzz(fuzz_exit=2)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the campaign seed pass exited 2 without passing all 1 seeds", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertEqual((self.dir / "evidence" / "exit.txt").read_text(), "2\n")

    def verus_cache(self):
        """Stub the Verus release fetch under this test's HOME and return the release's cache directory and the fetch log."""
        pinned = json.loads((ROOT / "verification/verus/expected.json").read_text())["verus"]
        home = self.dir / "home"
        launcher = self.dir / "verus-launcher"
        launcher.write_text(
            "#!/usr/bin/env bash\nmkdir -p target/verus\n"
            "printf 'target/verus/kestrike_verus.d: src/lib.rs\\n' > target/verus/kestrike_verus.d\n"
            "echo 'verification results:: 19 verified, 0 errors'\n"
        )
        launcher.chmod(0o755)
        stubs = {
            "curl": '#!/usr/bin/env bash\necho fetch >> "$STUB_FETCHES"\n[ -z "${STUB_CURL_EXIT:-}" ] || exit "$STUB_CURL_EXIT"\n'
                    'while [ "$1" != -o ]; do shift; done\necho archive > "$2"\n',
            "sha256sum": f'#!/usr/bin/env bash\ncase "${{1:-}}" in *verus.zip) echo "{pinned["archive"]["sha256"]}  $1" ;; '
                         f'*) exec {shutil.which("sha256sum")} "$@" ;; esac\n',
            "unzip": '#!/usr/bin/env bash\nwhile [ "$1" != -d ]; do shift; done\nmkdir -p "$2/verus-x86-linux"\n'
                     'cp "$STUB_LAUNCHER" "$2/verus-x86-linux/verus"\nexit "${STUB_UNZIP_EXIT:-0}"\n',
            "rustup": "#!/usr/bin/env bash\nexit 0\n",
        }
        for name, text in stubs.items():
            (self.dir / "bin" / name).write_text(text)
            (self.dir / "bin" / name).chmod(0o755)
        fetches = self.dir / "fetches"
        self.env.update(HOME=str(home), STUB_FETCHES=str(fetches), STUB_LAUNCHER=str(launcher))
        return home / ".cache/kestrike-verus" / pinned["version"], fetches

    def verus_lane(self, **env):
        return subprocess.run(["bash", "scripts/rust-lane.sh", "verus"], cwd=ROOT, env=dict(self.env, **env),
                              capture_output=True, text=True, timeout=120, check=False)

    def test_an_interrupted_verus_extraction_is_fetched_afresh(self):
        prefix, fetches = self.verus_cache()
        for attempt in (1, 2):
            with self.subTest(attempt=attempt):
                step = self.verus_lane(STUB_UNZIP_EXIT="1")
                self.assertEqual(step.returncode, 1, step.stderr)
                self.assertIn("unpack failed", (self.dir / "evidence" / "failure.txt").read_text())
                self.assertEqual(fetches.read_text().splitlines(), ["fetch"] * attempt)
        self.assertFalse(prefix.exists(), "a partial extraction was published as the cached release")

    def test_a_cached_verus_install_off_its_declared_tree_is_fetched_afresh(self):
        prefix, fetches = self.verus_cache()
        (prefix / "verus-x86-linux").mkdir(parents=True)
        shutil.copy(self.env["STUB_LAUNCHER"], prefix / "verus-x86-linux/verus")
        step = self.verus_lane(STUB_CURL_EXIT="22")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertEqual(fetches.read_text().splitlines() if fetches.exists() else [], ["fetch"])
        self.assertIn("fetch failed", (self.dir / "evidence" / "failure.txt").read_text())

    def test_the_verus_lane_stops_before_running_a_refused_or_empty_command(self):
        """The declaration check runs before the identity step, whose refusal reinstalls the cached release, so a
        refused declaration fails the lane with its own reason, keeps the cached release and runs no identity step."""
        prefix, fetches = self.verus_cache()
        (prefix / "verus-x86-linux").mkdir(parents=True)
        identities = self.dir / "identities"
        python = self.dir / "bin" / "python3"
        python.write_text(
            '#!/usr/bin/env bash\ncase "$1 $2" in\n'
            '  "scripts/judge-verus.py identity") echo identity >> "$STUB_IDENTITIES"; exit 2 ;;\n'
            '  "scripts/judge-verus.py command") printf "%s" "$STUB_DECL_OUTPUT"; printf "%s" "$STUB_DECL_ERROR" >&2\n'
            '    exit "$STUB_DECL_EXIT" ;;\n'
            f'esac\nexec {shutil.which("python3")} "$@"\n'
        )
        python.chmod(0o755)
        evidence = self.dir / "evidence"
        for code, output, error, reason in ((2, "verus\n", "judge-verus: a reason\n", "declaration was refused: judge-verus: a reason"),
                                            (2, "verus\n", "judge-verus: first\njudge-verus: last\n",
                                             "declaration was refused: judge-verus: last\n"),
                                            (2, "verus\n", "", "declaration was refused"), (0, "", "", "has no executable"),
                                            (0, "\n--no-cheating\n", "", "has no executable")):
            with self.subTest(code=code, output=output, error=error):
                (evidence / "failure.txt").unlink(missing_ok=True)
                step = self.verus_lane(STUB_DECL_EXIT=str(code), STUB_DECL_OUTPUT=output, STUB_DECL_ERROR=error, STUB_EXIT="0",
                                       STUB_IDENTITIES=str(identities))
                self.assertNotEqual(step.returncode, 0)
                failure = (evidence / "failure.txt").read_text()
                self.assertIn(reason, failure)
                self.assertNotIn("first", failure)
                self.assertFalse(identities.exists(), "the identity step ran before the declaration check")
                self.assertFalse(fetches.exists(), "a refused declaration reinstalled the cached release")
                self.assertTrue((prefix / "verus-x86-linux").is_dir())
                self.assertFalse((evidence / "verus.txt").exists())
                self.assertFalse((evidence / "verus.exit").exists())

    def test_the_verus_lane_records_the_dep_info_of_this_checks_library_artifact(self):
        import hashlib

        prefix, _ = self.verus_cache()
        (prefix / "verus-x86-linux").mkdir(parents=True)
        shutil.copy(self.env["STUB_LAUNCHER"], prefix / "verus-x86-linux/verus")
        python = self.dir / "bin" / "python3"
        python.write_text(
            '#!/usr/bin/env bash\n[ "${1:-} ${2:-}" != "scripts/judge-verus.py identity" ] || exit 0\n'
            f'exec {shutil.which("python3")} "$@"\n'
        )
        python.chmod(0o755)
        cpu = host_cpu(Path("/proc/cpuinfo").read_text())
        deps = self.dir / "home/.cache/kestrike-target" / hashlib.sha256(f"{cpu} 1.99.0".encode()).hexdigest()[:16] / "debug/deps"
        deps.mkdir(parents=True)
        (deps / "kestrike-0000000000000001.d").write_text("library check: crates/kestrike/src/lib.rs\n")
        decoy = deps / "kestrike-0000000000000002.d"
        decoy.write_text("test harness: crates/kestrike/src/lib.rs\n")
        os.utime(decoy, (time.time() + 60, time.time() + 60))
        messages = [
            {"reason": "compiler-artifact", "target": {"name": "libc", "kind": ["lib"]}, "profile": {"test": False},
             "filenames": [str(deps / "liblibc-0000000000000003.rmeta")], "fresh": True},
            {"reason": "compiler-artifact", "target": {"name": "kestrike", "kind": ["lib"]}, "profile": {"test": False},
             "filenames": [str(deps / "libkestrike-0000000000000001.rmeta")], "fresh": True},
            {"reason": "build-finished", "success": True},
        ]
        run = self.dir / "run"
        run.write_text("".join(f"{json.dumps(message)}\n" for message in messages) + "    Finished `dev` profile\n")
        step = self.verus_lane(STUB_RUN=str(run))
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("the Verus judgment refused", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertEqual((self.dir / "evidence" / "cargo.d").read_text(), "library check: crates/kestrike/src/lib.rs\n")

    def tlc_install(self, edit, token="lane-token"):
        """Run `rust-lane.sh tlctools` from a copy of the lane whose TLC declaration `edit` changes, with stub
        fetches that write each archive's file name as its bytes, and return the step, the cache entry and each
        fetch's arguments with the header files it read."""
        import hashlib

        root = self.dir / "root"
        (root / "scripts").mkdir(parents=True)
        (root / "verification/tlc").mkdir(parents=True)
        shutil.copy(ROOT / "scripts/rust-lane.sh", root / "scripts/rust-lane.sh")
        declared = json.loads((ROOT / "verification/tlc/expected.json").read_text())
        for tool, name in (("java", "jdk.tar.gz"), ("jar", "tla2tools.jar")):
            declared[tool]["sha256"] = hashlib.sha256(f"{name}\n".encode()).hexdigest()
        edit(declared)
        (root / "verification/tlc/expected.json").write_text(json.dumps(declared))
        fetches = self.dir / "fetches.json"
        stubs = {
            "curl": "#!/usr/bin/env python3\nimport json, os, sys\nargs = sys.argv[1:]\n"
                    "headers = [open(arg[1:]).read() for arg in args if arg.startswith('@')]\n"
                    "with open(os.environ['STUB_FETCHES'], 'a') as log:\n"
                    "    log.write(json.dumps({'argv': args, 'headers': headers}) + '\\n')\n"
                    "out = args[args.index('-o') + 1]\nopen(out, 'w').write(os.path.basename(out) + '\\n')\n",
            "tar": "#!/usr/bin/env bash\nexit 0\n",
        }
        for name, text in stubs.items():
            (self.dir / "bin" / name).write_text(text)
            (self.dir / "bin" / name).chmod(0o755)
        home = self.dir / "home"
        env = {key: value for key, value in self.env.items() if key != "GH_TOKEN"}
        env.update(HOME=str(home), STUB_FETCHES=str(fetches), **({"GH_TOKEN": token} if token else {}))
        step = subprocess.run(["bash", "scripts/rust-lane.sh", "tlctools"], cwd=root, env=env,
                              capture_output=True, text=True, timeout=60, check=False)
        entry = home / ".cache/kestrike-tlc" / f"{declared['java']['sha256'][:16]}-{declared['jar']['sha256'][:16]}"
        calls = [json.loads(line) for line in fetches.read_text().splitlines()] if fetches.exists() else []
        return step, entry, calls

    def test_a_tlc_install_matching_its_declared_digests_is_cached(self):
        step, entry, calls = self.tlc_install(lambda declared: None)
        self.assertEqual(step.returncode, 0, step.stderr)
        self.assertEqual((entry / "tla2tools.jar").read_text(), "tla2tools.jar\n")
        self.assertEqual(sorted(path.name for path in entry.iterdir()), ["jdk", "tla2tools.jar"])

    def test_the_tlc_jar_fetch_reads_its_token_from_a_header_file_and_the_jdk_fetch_sends_none(self):
        step, _, calls = self.tlc_install(lambda declared: None)
        self.assertEqual(step.returncode, 0, step.stderr)
        by_output = {Path(call["argv"][call["argv"].index("-o") + 1]).name: call for call in calls}
        self.assertEqual(sorted(by_output), ["jdk.tar.gz", "tla2tools.jar"])
        self.assertEqual(by_output["tla2tools.jar"]["headers"], ["Authorization: Bearer lane-token\n"])
        self.assertEqual(by_output["jdk.tar.gz"]["headers"], [])
        for call in calls:
            self.assertNotIn("lane-token", " ".join(call["argv"]))

    def test_a_tlc_install_without_a_token_refuses_the_jar_fetch(self):
        step, entry, calls = self.tlc_install(lambda declared: None, token="")
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("GH_TOKEN", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertEqual(calls, [])
        self.assertFalse(entry.exists())

    def test_a_malformed_tlc_digest_refuses_the_install(self):
        def truncate(declared):
            declared["java"]["sha256"] = declared["java"]["sha256"][:63]

        step, entry, _ = self.tlc_install(truncate)
        self.assertEqual(step.returncode, 1, step.stderr)
        self.assertIn("a TLC tool archive differs from its declared digest", (self.dir / "evidence" / "failure.txt").read_text())
        self.assertFalse(entry.exists(), "an unverified JDK was published as the cached install")

    def pins_written(self):
        """Return the lane's `pins.txt`, written before its long command starts, after checking the interruption record."""
        exit_file = self.dir / "evidence" / "exit.txt"
        self.assertTrue(exit_file.exists(), "the interrupted lane recorded no exit.txt")
        self.assertEqual(exit_file.read_text(), "143\n")
        pins = self.dir / "evidence" / "pins.txt"
        self.assertTrue(pins.exists(), "the lane wrote no pins.txt before its long command")
        text = pins.read_text()
        self.assertIn("rustc 1.99.0", text)
        return text


class EventPolicy(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.jobs = workflow_jobs(WORKFLOW.read_text()) | workflow_jobs(HARDWARE_WORKFLOW.read_text())
        cls.verify = load("verify_receipts", ROOT / "scripts/verify-receipts.py")
        cls.FAST, cls.HEAVY, cls.PENDING = set(cls.verify.FAST_JOBS), set(cls.verify.HEAVY_JOBS), set(cls.verify.PENDING_JOBS)

    def statuses(self, event):
        selected = self.verify.selected_jobs(event)
        return {name: {"result": "success" if name in selected else "skipped"}
                for name in self.FAST | self.HEAVY | self.PENDING}

    def gate(self, event, statuses, action="", raw_results=None):
        return subprocess.run(
            [sys.executable, str(ROOT / "scripts/verify-receipts.py"), "gate", "--event", event, "--action", action],
            text=True, capture_output=True,
            env=dict(os.environ, RESULTS=json.dumps(statuses) if raw_results is None else raw_results),
        )

    def test_the_event_matrix_selects_fast_jobs_always_and_heavy_jobs_on_schedule_and_dispatch(self):
        for event, job, result in (
            ("pull_request", "workspace", "success"), ("pull_request", "comment-policy", "success"),
            ("pull_request", "loom", "skipped"), ("push", "barriers", "skipped"), ("push", "kani", "skipped"),
            ("schedule", "rc11", "success"), ("schedule", "loom", "success"), ("workflow_dispatch", "fuzz", "success"),
        ):
            with self.subTest(event=event, job=job):
                self.assertEqual(self.statuses(event)[job]["result"], result)

    def test_no_job_reads_the_runner_context_ahead_of_its_steps(self):
        """GitHub gives the `runner` context to a job's steps alone: a job's `env`, `if`, `name`, `runs-on` and
        `timeout-minutes` and the workflow's own keys take no `runner.` value, and a workflow that names one there
        is refused whole when it is read, so no job of it starts."""
        named = re.compile(r"(?<![\w.-])runner\.[a-z_]")
        for path in sorted((ROOT / ".github/workflows").glob("*.yml")):
            head, _, jobs = path.read_text().partition("\njobs:\n")
            self.assertTrue(jobs, path.name)
            parts = {"the workflow's head": head} | {name: body.partition("\n    steps:\n")[0]
                                                     for name, body in workflow_jobs(path.read_text()).items()}
            for name, part in parts.items():
                with self.subTest(workflow=path.name, part=name):
                    code = "\n".join(line for line in part.splitlines() if not line.lstrip().startswith("#"))
                    self.assertNotRegex(code, named)

    def test_jobs_use_the_runner_pool_without_a_shared_job_lock(self):
        for name, body in workflow_jobs(WORKFLOW.read_text()).items():
            with self.subTest(job=name):
                self.assertNotRegex(body, r"(?m)^    concurrency:")
        workflow = WORKFLOW.read_text().partition("\njobs:\n")[0]
        self.assertNotIn("kestrike-singlehost", workflow)
        self.assertIn("${{ github.workflow }}-${{ github.event_name }}-${{", workflow)
        self.assertIn("github.event.pull_request.number || github.ref }}", workflow)
        self.assertIn("cancel-in-progress: ${{ github.event_name == 'pull_request' }}", workflow)
        # The hardware workflow's group belongs to the admitted job alone: a run the gate refuses, after a failed
        # workspace, a re-run of other jobs or a cancellation, never enters it, so it displaces no pending admitted run.
        self.assertNotIn("concurrency:", HARDWARE_WORKFLOW.read_text().partition("\njobs:\n")[0])
        hardware_jobs = workflow_jobs(HARDWARE_WORKFLOW.read_text())
        self.assertNotRegex(hardware_jobs["gate"], r"(?m)^    concurrency:")
        self.assertIn("    if: needs.gate.outputs.admitted == 'true'\n", hardware_jobs["hardware"])
        self.assertIn("    concurrency:\n      group: ${{ github.workflow }}-${{ matrix.arch }}-${{ github.event.workflow_run.head_branch }}\n"
                      "      cancel-in-progress: false\n", hardware_jobs["hardware"],
                      "an admitted hardware run holds back only the next one of its architecture on its branch")

    def test_gate_uses_all_named_dependencies_and_preserves_quarantine_exclusion(self):
        gate = self.jobs["rust-gate"]
        dependencies = matched(r"needs: \[([^\]]+)\]", gate).group(1).split(", ")
        self.assertEqual(set(dependencies), self.FAST | self.HEAVY | self.PENDING)
        self.assertEqual(len(dependencies), len(self.FAST | self.HEAVY | self.PENDING))
        self.assertNotIn("quarantine", dependencies)
        self.assertNotIn("plants", dependencies)
        self.assertEqual(re.findall(r"(?m)^    if: (.+)$", gate), ["always() && (github.event_name != 'pull_request' || !cancelled())"])
        self.assertIn("RESULTS: ${{ toJSON(needs) }}", gate)
        self.assertIn("EVENT_ACTION: ${{ github.event.action }}", gate)
        self.assertIn('--event "$GITHUB_EVENT_NAME"\n          --action "$EVENT_ACTION"', gate)

    def test_the_gate_refuses_a_fork_before_reading_the_checkout(self):
        """A fork pull request checks nothing out, so the gate fails before any step reads the workspace, and the
        step that runs verify-receipts.py from the checkout carries the same-repository guard."""
        gate = self.jobs["rust-gate"]
        refusal = gate.index("github.event.pull_request.head.repo.full_name != github.repository")
        checkout = gate.index("uses: actions/checkout@")
        self.assertLess(refusal, checkout, "the fork refusal precedes the checkout")
        self.assertIn("run: exit 1", gate[refusal:checkout])
        start = gate.index("- name: Every selected Rust lane succeeded")
        step = gate[start:gate.index("- name:", start + 1)]
        self.assertIn("github.event.pull_request.head.repo.full_name == github.repository", step)
        self.assertIn("python3 scripts/verify-receipts.py gate", step)

    def test_selected_lanes_must_succeed_for_each_event(self):
        events = [("pull_request", action) for action in ("opened", "synchronize", "reopened")]
        events += [(event, "") for event in ("push", "schedule", "workflow_dispatch")]
        advisory = set(self.verify.ADVISORY_JOBS)
        for event, action in events:
            statuses = self.statuses(event)
            with self.subTest(event=event, action=action):
                self.assertEqual(self.gate(event, statuses, action).returncode, 0)
            for name, status in statuses.items():
                for result in {"success", "skipped", "failure", "cancelled"} - {status["result"]}:
                    changed = {**statuses, name: {"result": result}}
                    passes = name in advisory and status["result"] == "success" and result != "skipped"
                    with self.subTest(event=event, action=action, lane=name, result=result):
                        self.assertEqual(self.gate(event, changed, action).returncode == 0, passes)

    def test_an_advisory_lane_that_failed_leaves_the_heavy_gate_green_and_a_ran_one_on_a_push_red(self):
        for event in ("schedule", "workflow_dispatch"):
            for result in ("failure", "cancelled"):
                with self.subTest(event=event, result=result):
                    gate = self.gate(event, {**self.statuses(event), "asan": {"result": result}})
                    self.assertEqual(gate.returncode, 0, gate.stdout)
            with self.subTest(event=event, result="skipped"):
                self.assertNotEqual(self.gate(event, {**self.statuses(event), "asan": {"result": "skipped"}}).returncode, 0)
        for event, action in (("pull_request", "opened"), ("push", "")):
            with self.subTest(event=event):
                self.assertNotEqual(self.gate(event, {**self.statuses(event), "asan": {"result": "success"}}, action).returncode, 0)

    def test_gate_rejects_missing_extra_or_invalid_events(self):
        for event, action in (("pull_request", "closed"), ("pull_request", "edited"),
                              ("pull_request", ""), ("merge_group", ""), ("", "")):
            with self.subTest(event=event, action=action):
                self.assertNotEqual(self.gate(event, self.statuses("push"), action).returncode, 0)
        for event in ("pull_request", "push", "schedule", "workflow_dispatch"):
            statuses = self.statuses(event)
            action = "opened" if event == "pull_request" else ""
            for name in statuses:
                with self.subTest(event=event, missing=name):
                    self.assertNotEqual(self.gate(event, {k: v for k, v in statuses.items() if k != name}, action).returncode, 0)
            self.assertNotEqual(self.gate(event, {**statuses, "unexpected": {"result": "success"}}, action).returncode, 0)
        self.assertNotEqual(self.gate("push", {}, raw_results="not json").returncode, 0)

    def test_fast_dependencies_precede_heavy_lanes(self):
        dependencies = {
            "comment-policy": [], "lane-script": [], "rust-format": [],
            "rc11": ["[comment-policy, lane-script, rust-format]"],
            "preflight": [], "workspace": ["preflight"],
            "campaigns": ["[preflight, workspace]"], "search": ["[preflight, workspace]"], "fuzz-smoke": ["preflight"],
        }
        for name, expected in dependencies.items():
            with self.subTest(lane=name):
                self.assertEqual(re.findall(r"(?m)^    needs: (.+)$", self.jobs[name]), expected)
        condition = "if: >-\n      github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch'"
        for name in self.HEAVY | {"quarantine", "plants", "fis-controller"}:
            with self.subTest(lane=name):
                self.assertIn(condition, self.jobs[RUNNERS.get(name, name)])
        self.assertIn("needs: workspace", self.jobs["fis-controller"])
        # A pending job keeps the schedule and dispatch condition behind a `false &&`; enabling it replaces the
        # `if:` with the heavy jobs' condition above (the `false &&` and its parentheses go) beside its move from
        # PENDING_JOBS to HEAVY_JOBS.
        pending = "if: >-\n      false &&\n      (github.event_name == 'schedule' ||\n      github.event_name == 'workflow_dispatch')"
        for name in self.PENDING:
            with self.subTest(lane=name):
                if name == "barriers":
                    self.assertIn("if: >-\n      false && (github.event_name != 'pull_request' ||", self.jobs[name])
                    self.assertIn("needs: [comment-policy, lane-script, rust-format]", self.jobs[name])
                else:
                    self.assertIn(pending, self.jobs[name])
                    self.assertIn("needs: [preflight, workspace]", self.jobs[name])
                self.assertNotIn(name, self.verify.selected_jobs("schedule"))
        triggers = HARDWARE_WORKFLOW.read_text().partition("\npermissions:")[0]
        # A key beside `types` filters the completed runs out before the gate reads one: a `branches` key withholds
        # the run of a dispatched branch it does not name. The block under `on:` is compared whole.
        self.assertEqual(triggers.partition("\non:\n")[2],
                         "  workflow_run:\n    workflows: [agent-checks]\n    types: [completed]\n",
                         "the hardware workflow starts from a completed agent-checks run and from no other event")
        self.assertNotIn("pull_request", triggers)
        gate = self.jobs["gate"]
        self.assertIn("(github.event.workflow_run.event == 'schedule' ||\n      github.event.workflow_run.event == 'workflow_dispatch') &&\n"
                      "      github.event.workflow_run.conclusion != 'cancelled'",
                      gate, "a nightly or manual run admits the lane; a pull request, a push or a cancelled run never does")
        self.assertIn("RUN_ATTEMPT: ${{ github.event.workflow_run.run_attempt }}", gate)
        # The gate's admission rule runs against synthetic job lists. A re-run of a failed workspace leaves preflight
        # at the earlier attempt, and workspace needs preflight, so the workspace alone names the attempt.
        script = textwrap.dedent(gate.split("python3 - <<'PY'\n", 1)[1].split("\n          PY\n", 1)[0])
        # FIS admission uses the fis-controller attempt because the controller suite depends on the workspace: a
        # successful fis-controller re-run admits the FIS campaign, and hardware admission uses the workspace attempt.
        # Hardware and FIS admission require comment-policy success, which may come from an earlier attempt.
        policy = {"comment-policy": ("success", 1)}
        for jobs, attempt, admitted in (
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 1)}, 1, "true true"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 2), "fis-controller": ("success", 2)}, 2, "true true"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 2)}, 2, "false true"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("failure", 1)}, 1, "true false"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1)}, 1, "true false"),
            ({**policy, "preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 1)}, 2, "false false"),
            ({**policy, "preflight": ("success", 1), "workspace": ("failure", 1), "fis-controller": ("success", 1)}, 1, "false false"),
            ({**policy, "preflight": ("failure", 1), "workspace": ("skipped", 1)}, 1, "false false"),
            ({**policy, "preflight": ("success", 1)}, 1, "false false"),
            ({"comment-policy": ("failure", 1), "preflight": ("success", 1), "workspace": ("success", 1),
              "fis-controller": ("success", 1)}, 1, "false false"),
            ({"preflight": ("success", 1), "workspace": ("success", 1), "fis-controller": ("success", 1)}, 1, "false false"),
            ({}, 1, "false false"),
        ):
            with self.subTest(jobs=jobs, attempt=attempt), tempfile.TemporaryDirectory() as directory:
                (Path(directory) / "jobs.json").write_text(json.dumps({"jobs": [
                    {"name": name, "conclusion": conclusion, "run_attempt": ran} for name, (conclusion, ran) in jobs.items()]}))
                done = subprocess.run([sys.executable, "-c", script], cwd=directory, text=True, capture_output=True,
                                      env=dict(os.environ, RUN_ATTEMPT=str(attempt)))
                self.assertEqual((done.returncode, done.stdout.strip()), (0, admitted), done.stderr)
        self.assertIn("    needs: gate\n    if: needs.gate.outputs.admitted == 'true'\n", self.jobs["hardware"])
        self.assertIn("ref: ${{ github.event.workflow_run.head_sha }}", self.jobs["hardware"],
                      "the lane checks out the revision the admitted run judged")
        # The FIS job runs on its own registration once the run's controller suite passed in the completed attempt;
        # the campaign's custody check guards the host it lands on, so the job waits on the gate alone.
        self.assertIn("    needs: gate\n", self.jobs["fis"])
        self.assertIn("    if: needs.gate.outputs.fis-admitted == 'true'\n", self.jobs["fis"])
        self.assertIn("fis-admitted: ${{ steps.jobs.outputs.fis-admitted }}", gate)
        self.assertNotIn("needs.hardware", self.jobs["fis"], "a hardware host offline elsewhere holds back no FIS result")
        self.assertIn("ref: ${{ github.event.workflow_run.head_sha }}", self.jobs["fis"],
                      "the campaign checks out the revision the admitted run judged")
        self.assertIn('re.search(r"(?m)^  fis\\) ", lane) is not None and re.search(r"(?m)^  fis:$", text) is None',
                      self.jobs["fis"], "a revision from before the fis lane has nothing to run")
        self.assertEqual(self.jobs["fis"].count("if: steps.revision.outputs.split == 'true'"), 2)
        self.assertIn("if: always() && steps.revision.outputs.split == 'true'", self.jobs["fis"])
        for name in self.HEAVY:
            with self.subTest(lane=name):
                self.assertRegex(self.jobs[RUNNERS.get(name, name)], r"needs: (?:workspace|\[preflight, workspace\])")
        self.assertIn("needs: preflight", self.jobs["quarantine"])
        self.assertIn("needs: [preflight, workspace]", self.jobs["plants"])
        # The lane stops its build and its runner at deadlines of its own and then writes its failure and its
        # evidence, so the step's limit lies behind the two together.
        lane = (ROOT / "scripts/rust-lane.sh").read_text()
        own = sum(int(matched(rf"(?m)^PLANTS_{name}_MINUTES=(\d+)$", lane)[1]) for name in ("BUILD", "RUN"))
        limit = int(matched(r"--kill-after=\d+s (\d+)m\s+bash scripts/rust-lane\.sh plants\n", self.jobs["plants"])[1])
        self.assertGreater(limit, own)
        # The runner's work directory lies in the runner's temporary directory, which a step's `env` can name and a
        # job's cannot. The proofs' reruns build the `kestrike` library test target, whose compiler the
        # workspace job holds to two Cargo jobs on this runner class, so the step names the same count.
        store = self.jobs["plants"].split("      - name: Plant store\n", 1)[1].split("\n      - name: ", 1)[0]
        self.assertIn("          PLANTS_WORK: ${{ runner.temp }}/plants-${{ github.run_id }}-${{ github.run_attempt }}\n",
                      store.partition("        run: >-\n")[0])
        self.assertNotIn("PLANTS_WORK", self.jobs["plants"].partition("\n    steps:\n")[0])
        self.assertIn('          CARGO_BUILD_JOBS: "2"\n', store.partition("        run: >-\n")[0])
        workspace = self.jobs["workspace"].split("      - name: Lint, workspace suite and protocol contract\n", 1)[1]
        self.assertIn('          CARGO_BUILD_JOBS: "2"\n', workspace.partition("        run: >-\n")[0])
        self.assertNotIn("needs: [preflight, workspace]", self.jobs["hardware"], "the gate job carries the ordering")
        hardware = load("hardware_lane", ROOT / "scripts/hardware-lane.py")
        manifest = json.loads((ROOT / "scripts/hardware-profiles.json").read_text())
        grace = max(case["grace"] for profile in manifest["profiles"].values()
                    for role in profile["roles"].values() for case in role["cases"])
        kill_after, budget = map(int, matched(r"--kill-after=(\d+)s (\d+)m\s+bash scripts/rust-lane\.sh hardware",
                                                self.jobs["hardware"]).groups())
        self.assertGreaterEqual(kill_after, grace + hardware.STOP_SECONDS + hardware.CONTROLLER_SECONDS + 20,
                                "timeout's kill-after outlasts the longest close path: the grace, the stop window, "
                                "the controller window and stop_group's two waits")
        self.assertLessEqual(budget + kill_after / 60, int(matched(r"timeout-minutes: (\d+)", self.jobs["hardware"])[1]))
        self.assertIn("needs: [preflight, workspace]", self.jobs["loom"])
        self.assertIn("fromJSON(needs.preflight.outputs.loom-modules)", self.jobs["loom"])
        self.assertIn("      max-parallel: 2\n", self.jobs["loom"])
        for name in ("genmc", "kani"):
            self.assertIn("github.event_name == 'schedule' && 'scheduled' || 'pr'", self.jobs[name])

    def test_gate_fails_closed_on_malformed_results(self):
        for event in ("pull_request", "push", "schedule", "workflow_dispatch"):
            action = "opened" if event == "pull_request" else ""
            statuses = self.statuses(event)
            for raw in ("", "{", "null", "[]", '"success"'):
                with self.subTest(event=event, raw=raw):
                    self.assertNotEqual(self.gate(event, statuses, action, raw_results=raw).returncode, 0)
            for name in statuses:
                for invalid in ({}, None, "success", {"result": None}, {"result": "unknown"}):
                    with self.subTest(event=event, lane=name, invalid=invalid):
                        self.assertNotEqual(self.gate(event, {**statuses, name: invalid}, action).returncode, 0)

    def test_runner_labels_route_short_build_and_heavy_jobs_for_each_event(self):
        allowed_nodes = (ast.Expression, ast.BoolOp, ast.And, ast.Or, ast.Compare,
                         ast.Eq, ast.Name, ast.Load, ast.Constant)
        for name, body in self.jobs.items():
            if name in AARCH64 or name in DEDICATED:
                self.assertIn(f"    runs-on: {(AARCH64 | DEDICATED)[name]}\n", body)
                continue
            if name in HOSTED:
                self.assertIn("    runs-on: ubuntu-24.04\n", body)
                continue
            selector = matched(r'(?m)^    runs-on: \[self-hosted, linux, x64, (.+)\]$', body).group(1)
            for event in ("pull_request", "push", "schedule", "workflow_dispatch"):
                with self.subTest(lane=name, event=event):
                    if selector.startswith('"${{ '):
                        self.assertTrue(selector.endswith(' }}"'))
                        expression = selector.removeprefix('"${{ ').removesuffix(' }}"')
                        expression = expression.replace("github.event_name", "event")
                        expression = expression.replace("&&", "and").replace("||", "or")
                        tree = ast.parse(expression, mode="eval")
                        self.assertTrue(all(isinstance(node, allowed_nodes) for node in ast.walk(tree)))
                        self.assertTrue(all(node.id == "event" for node in ast.walk(tree) if isinstance(node, ast.Name)))
                        label = eval(compile(tree, "<runner-label>", "eval"), {"__builtins__": {}}, {"event": event})
                    else:
                        label = selector
                    expected = "kestrike-ci-heavy"
                    if event in {"pull_request", "push"} and name in {"preflight", "workspace", "campaigns", "search",
                                                                        "fuzz-smoke"}:
                        expected = "kestrike-vm-build"
                    self.assertEqual(label, expected)
        review = (ROOT / ".github/workflows/claude-code-review.yml").read_text()
        self.assertIn("runs-on: ubuntu-24.04\n", review)
        self.assertNotRegex(review, r"kestrike-(?:ci|vm)")

    def test_nightly_verus_preserves_proof_deadlines_and_evidence(self):
        body = self.jobs["verus"]
        self.assertIn("needs: workspace", body)
        self.assertIn("timeout-minutes: 60", body)
        self.assertEqual(re.findall(r"scripts/rust-lane\.sh ([\w-]+)", body), ["toolchains", "verus", "summary"])
        self.assertEqual(re.findall(r"--kill-after=(\d+)s (\d+)m", body), [("60", "10"), ("60", "40")])
        self.assertIn("python3 scripts/verify-receipts.py credit --job verus", body)
        self.assertIn("--receipt evidence/receipt.json --evidence evidence", body)
        self.assertEqual(body.count("if: always()"), 3)
        self.assertIn("evidence-verus-${{ github.run_id", body)
        self.assertIn("if-no-files-found: error", body)
        self.assertNotIn("continue-on-error", body)

    def test_the_lane_script_job_s_timeout_holds_the_toolchain_step_and_ten_minutes_for_the_lane_tests(self):
        """The lane tests run with no deadline of their own, so the job's `timeout-minutes` is their bound. Beside
        the toolchain step's whole limit, its `timeout` and the kill that follows it, the job keeps ten minutes for
        the checkout and the tests."""
        job = self.jobs["lane-script"]
        self.assertEqual(job.count("exec timeout "), 1, job)
        kill_after, minutes = matched(r"exec timeout --kill-after=(\d+)s (\d+)m\n"
                                      r' +rustup toolchain install "\$STABLE" --profile minimal\n', job).groups()
        timeout = int(matched(r"timeout-minutes: (\d+)", job)[1])
        self.assertGreaterEqual(timeout - int(minutes) - int(kill_after) / 60, 10)

    def test_early_format_uses_only_pinned_stable_and_remains_bounded(self):
        job = self.jobs["rust-format"]
        self.assertIn("timeout-minutes: 12", job)
        self.assertIn('rustup toolchain install "$STABLE" --profile minimal --component rustfmt', job)
        self.assertIn("git ls-files -z '*.rs' > \"$RUNNER_TEMP/rust-files\"", job)
        self.assertIn('test -s "$RUNNER_TEMP/rust-files"', job)
        self.assertIn('xargs -0 -a "$RUNNER_TEMP/rust-files" \\\n            rustup run "$STABLE" rustfmt --check', job)
        self.assertNotIn("cargo", job)
        self.assertEqual(job.count("exec timeout --kill-after=30s 5m"), 2)
        self.assertNotIn("$NIGHTLY", job)
        self.assertNotIn("rust-lane.sh toolchains", job)
        self.assertIn("persist-credentials: false", job)

    def test_build_workflow_starts_on_a_main_push_a_pull_request_the_daily_schedule_and_a_dispatch(self):
        # The jobs' conditions, the gate, the hardware workflow and the close signal read the event of an agent-checks
        # run, never its trigger. An `edited` type under `pull_request` starts a run the gate refuses, which cancels
        # the run in progress; a `branches` key there withholds the run of a pull request whose base it does not
        # name; without `schedule` and `workflow_dispatch` no run starts the heavy lanes or admits the hardware lane.
        # The block under `on:` is compared whole.
        self.assertEqual(WORKFLOW.read_text().partition("\non:\n")[2].partition("\npermissions:")[0],
                         '  push:\n    branches: [main]\n  pull_request:\n  schedule:\n    - cron: "17 6 * * *"\n'
                         "  workflow_dispatch:\n")

    def test_closed_signal_matches_pr_group_without_running_a_job_or_gate(self):
        text = (ROOT / ".github/workflows/agent-checks-cancel-closed.yml").read_text()
        header, jobs = text.split("\njobs:\n", 1)
        # Each run of this workflow takes the pull request's group and cancels the agent-checks run in it. A second
        # event under `on:` would cancel on that event too, and a `branches` key would withhold the close of a pull
        # request whose base it does not name. The block under `on:` is compared whole.
        self.assertEqual(header.partition("\non:\n")[2].partition("\npermissions:")[0],
                         "  pull_request:\n    types: [closed]\n")
        for trigger in ("pull_request_target:", "push:", "schedule:", "workflow_dispatch:"):
            self.assertNotIn(trigger, header)
        self.assertIn("permissions: {}", header)
        self.assertIn("group: agent-checks-pull_request-${{ github.event.pull_request.number }}", header)
        self.assertIn("cancel-in-progress: true", header)
        self.assertRegex(WORKFLOW.read_text(), r"^name: agent-checks\n")
        self.assertEqual(re.findall(r"(?m)^  ([\w-]+):", jobs), ["agent-checks-close-signal"])
        self.assertIn("if: github.event.action != 'closed'", jobs)
        self.assertIn("runs-on: ubuntu-24.04\n", jobs)
        self.assertIn("timeout-minutes: 5", jobs)
        self.assertIn('      - run: ":"', jobs)
        for forbidden in ("uses:", "secrets.", "self-hosted", "rust-gate:", "    concurrency:", "    permissions:"):
            self.assertNotIn(forbidden, text)
        self.assertNotIn("closed", WORKFLOW.read_text().split("\njobs:\n", 1)[0])


if __name__ == "__main__":
    unittest.main()
