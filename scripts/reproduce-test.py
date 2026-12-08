#!/usr/bin/env python3
import contextlib
import hashlib
import json
import os
import platform
import re
import signal
import subprocess
import threading
import time
from pathlib import Path


NOT_REPRODUCED, REPRODUCED, REJECTED, BUILD_FAILURE, CRASH, INTERRUPTED, WATCHDOG = range(7)
ENVIRONMENT = (
    "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "RUST_BACKTRACE", "RUST_MIN_STACK",
    "CARGO_BUILD_TARGET", "CARGO_UNSTABLE_BUILD_STD", "CARGO_PROFILE_DEV_OPT_LEVEL", "CARGO_PROFILE_DEV_DEBUG", "SPDK_PKG_CONFIG_PATH",
    "CARGO_PROFILE_RELEASE_CODEGEN_UNITS",
    "RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "RUSTUP_TOOLCHAIN", "ASAN_OPTIONS",
    "LOOM_MAX_PREEMPTIONS", "LOOM_MAX_BRANCHES", "LOOM_CHECKPOINT_FILE",
    "GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB",
)
# The codegen units of a `--release` build, as `LIBRARY_TEST_UNITS` of scripts/rust-lane.sh sets them for the loom lane.
LIBRARY_TEST_UNITS = "16"


class Stop(Exception):
    def __init__(self, code, reason):
        super().__init__(reason)
        self.code = code


def probe(run, name, argv):
    """Run a short supervised probe and return its stdout, or its stderr, stripped."""
    stdout, stderr = run.dir / f"{name}.stdout", run.dir / f"{name}.stderr"
    try:
        supervise(run, argv, stdout, stderr)
    except OSError as error:
        return f"unavailable: {error}"
    return (stdout.read_text(errors="replace") or stderr.read_text(errors="replace")).strip()


class Run:
    def __init__(self, args):
        self.args = args
        self.record = {
            "test_id": args.test,
            "package": args.package,
            "target": args.target,
            "isolation": "one test by exact ID in one executable, attempts run serially in fresh processes",
            "attempts_requested": args.attempts,
            "watchdog_seconds": args.watchdog,
            "release": args.release,
            "attempts": [],
            "result": None,
            "exit": None,
        }
        self.dir = None
        self.child = None
        self.spawning = False
        self.pending = None
        self.package_root = None


    def open(self):
        """Create the run directory and record the run's identity and tree: the revision, whether a tracked file
        is modified, and every untracked file. `resolve` records the toolchain and dependencies."""
        run_id = self.args.run_id or os.environ.get("GITHUB_RUN_ID") or f"local-{int(time.time())}-{os.getpid()}"
        attempt = os.environ.get("GITHUB_RUN_ATTEMPT", "1")
        base = Path(self.args.artifacts) / f"{run_id}-{attempt}-{self.args.lane}"
        candidate, suffix = base, 1
        while True:
            try:
                candidate.mkdir(parents=True)
                break
            except FileExistsError:
                suffix += 1
                candidate = base.with_name(f"{base.name}.{suffix}")
        self.dir = candidate
        if self.args.release:
            os.environ["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"] = LIBRARY_TEST_UNITS
        status = probe(self, "git-status", ["git", "status", "--porcelain", "--untracked-files=all"]).splitlines()
        server, repository = os.environ.get("GITHUB_SERVER_URL"), os.environ.get("GITHUB_REPOSITORY")
        self.record.update(
            run_id=run_id,
            run_attempt=attempt,
            lane=self.args.lane,
            ci_run=f"{server}/{repository}/actions/runs/{os.environ['GITHUB_RUN_ID']}"
            if server and repository and os.environ.get("GITHUB_RUN_ID") else None,
            revision=probe(self, "git-revision", ["git", "rev-parse", "HEAD"]),
            dirty=any(not line.startswith("??") for line in status),
            untracked=[line[3:] for line in status if line.startswith("??")],
            environment={name: value for name, value in os.environ.items()
                         if name in ENVIRONMENT or name.startswith("KESTRIKE_")},
            host={"uname": " ".join(platform.uname()), "cpu": cpu_model()},
        )
        self.save()

    def resolve(self):
        """Record the toolchain and the dependency versions `cargo metadata` resolves, and locate the package root
        the build, listing and attempts run from."""
        packages = metadata(self)
        manifests = [package["manifest_path"] for package in packages if package["name"] == self.args.package]
        if len(manifests) != 1:
            raise Stop(REJECTED, f"cargo metadata names {len(manifests)} packages called {self.args.package!r}")
        self.package_root = os.path.dirname(manifests[0])
        self.record.update(
            toolchain={
                "rustc": probe(self, "rustc", [os.environ.get("RUSTC", "rustc"), "-vV"]),
                "cargo": probe(self, "cargo", [self.args.cargo, "-V"]),
            },
            # A registry or git source names where a version's code came from; a path package is the tree itself.
            dependencies=sorted(" ".join(filter(None, (package["name"], package["version"], package.get("source"))))
                                for package in packages),
            package_root=self.package_root,
        )
        self.save()

    def save(self):
        if self.dir is not None:
            (self.dir / "artifact.json").write_text(json.dumps(self.record, indent=2, sort_keys=True) + "\n")


def metadata(run):
    """Return the workspace's `cargo metadata` packages, each with a manifest path.

    The probe runs supervised, so an interruption stops its process group.
    """
    argv = [run.args.cargo, "metadata", "--format-version", "1"]
    status = supervise(run, argv, run.dir / "metadata.stdout", run.dir / "metadata.stderr")
    if status != 0:
        raise Stop(REJECTED, f"cargo metadata exited {status}")
    try:
        packages = json.loads((run.dir / "metadata.stdout").read_text(errors="replace"))["packages"]
        if not all(isinstance(package[key], str) for package in packages for key in ("name", "version", "manifest_path")):
            raise TypeError("a package lacks a name, version or manifest_path")
    except (ValueError, KeyError, TypeError) as error:
        raise Stop(REJECTED, f"cargo metadata exited {status}: {error}") from error
    return packages


# /proc/cpuinfo identifies a CPU family through the raw MIDR implementer and part on aarch64 and through the
# vendor, family and model on x86_64.
IDENTITY_LINES = {"aarch64": ("CPU implementer", "CPU part"), "x86_64": ("vendor_id", "cpu family", "model")}


def cpu_records(cpuinfo):
    """The processor records of `cpuinfo`, the blank-line-separated blocks with a `processor` line, each a map of
    its lines to their stripped values; none when a block repeats a line or carries a feature or identity line
    without a `processor` line."""
    cpu_lines = {"flags", "Features", *(name for names in IDENTITY_LINES.values() for name in names)}
    records = []
    for block in re.split(r"\n\s*\n", cpuinfo):
        fields = {}
        for line in block.splitlines():
            key, separator, value = line.partition(":")
            key = key.strip()
            if not separator:
                continue
            if key in fields:
                return []
            fields[key] = value.strip()
        if "processor" in fields:
            records.append(fields)
        elif cpu_lines & set(fields):
            return []
    return records


def cpu_features(cpuinfo):
    """The sorted CPU features every processor record of `cpuinfo` reports on its `flags` or `Features` line, or
    none when it holds no record or a record lacks that line."""
    lines = [record.get("flags", record.get("Features")) for record in cpu_records(cpuinfo)]
    if not lines or None in lines:
        return []
    return sorted(set.intersection(*(set(line.split()) for line in lines)))


def cpu_identity(cpuinfo, machine):
    """The CPU family identity lines `machine` reports in `cpuinfo`, each with its value, or None when the machine
    has no identity lines, `cpuinfo` holds no processor record, a record repeats a line or lacks one or leaves it
    blank, or two records report different values."""
    names = IDENTITY_LINES.get(machine)
    if names is None:
        return None
    identities = {tuple(record.get(name) for name in names) for record in cpu_records(cpuinfo)}
    if len(identities) != 1:
        return None
    values = identities.pop()
    if not all(values):
        return None
    return {name: values[index] for index, name in enumerate(names)}


def cpu_model(cpuinfo=None):
    """The CPU model `cpuinfo` names, read from /proc/cpuinfo when None: the first nonblank `model name` of its
    processor records, else its CPU family identity lines, else `platform.processor()`, else `unknown`."""
    if cpuinfo is None:
        try:
            cpuinfo = Path("/proc/cpuinfo").read_text()
        except OSError:
            cpuinfo = ""
    if model := next((record["model name"] for record in cpu_records(cpuinfo) if record.get("model name")), None):
        return model
    identity = cpu_identity(cpuinfo, platform.machine())
    if identity is not None:
        return ", ".join(f"{name} {value}" for name, value in identity.items())
    return platform.processor() or "unknown"


def supervise(run, argv, stdout, stderr, seconds=None, cwd=None):
    """Run argv in its own process group as `run.child` and return its exit status.

    The interruption handler stops the group through `run.child`. A signal
    that arrives while the process is being created is deferred by the handler
    and raised here once the process is registered. When `seconds` is set, the
    watchdog stops the group and raises TimeoutExpired. After the leader
    exits, any group member it left behind is stopped before the child is
    deregistered, so an interruption in that window still finds the group
    through `run.child`, and the next command starts with no process from
    this one alive.
    """
    with contextlib.ExitStack() as files:
        try:
            out = files.enter_context(open(stdout, "w"))
            err = files.enter_context(open(stderr, "w"))
        except OSError as error:
            raise Stop(REJECTED, f"the artifact directory refused {error.filename}: {error}") from error
        run.spawning = True
        try:
            process = subprocess.Popen(argv, stdout=out, stderr=err, start_new_session=True, cwd=cwd)
            run.child = process
        finally:
            run.spawning = False
        try:
            if run.pending is not None:
                raise Stop(INTERRUPTED, f"interrupted by signal {run.pending}")
            return wait_for_exit(process, seconds)
        finally:
            stop_group(process)
            run.child = None


def build(run):
    args = run.args
    selector = ["--lib"] if args.target == "lib" else ["--test", args.target]
    profile = ["--release"] if args.release else []
    argv = [args.cargo, "test", "-p", args.package, *selector, *profile, "--no-run", "--message-format=json"]
    status = supervise(run, argv, run.dir / "build.stdout", run.dir / "build.stderr")
    run.record["build"] = {"command": argv, "exit": status}
    if status != 0:
        raise Stop(BUILD_FAILURE, f"the build exited {status}")
    executables = []
    for line in (run.dir / "build.stdout").read_text(errors="replace").splitlines():
        try:
            message = json.loads(line)
        except ValueError:
            continue
        target = message.get("target", {})
        if message.get("reason") != "compiler-artifact" or not message.get("executable"):
            continue
        if not message.get("profile", {}).get("test"):
            continue
        wanted = "lib" in target.get("kind", []) if args.target == "lib" else (
            target.get("name") == args.target and "test" in target.get("kind", []))
        if wanted:
            executables.append(message["executable"])
    if len(executables) != 1 or not Path(executables[0]).is_file():
        raise Stop(REJECTED, f"the build named {len(executables)} executables for {args.target}: {executables}")
    executable = Path(executables[0])
    digest = hashlib.sha256()
    with executable.open("rb") as source:
        for block in iter(lambda: source.read(1 << 20), b""):
            digest.update(block)
    run.record["executable"] = {"path": str(executable), "sha256": digest.hexdigest()}
    run.save()
    return executable


def wait_for_exit(process, seconds):
    """Return the exit status when the process exits, or raise TimeoutExpired.

    `seconds` None waits without a limit. A reaper thread blocks in waitpid, so
    the status arrives as soon as the process exits, and the interruption
    handler's `stop_group` sees that status while the main thread is suspended
    in the handler. The reaper starts with SIGINT and SIGTERM blocked, so the
    main thread receives them and runs the interruption handler.
    """
    reaper = threading.Thread(target=process.wait, daemon=True)
    interrupts = {signal.SIGINT, signal.SIGTERM}
    signal.pthread_sigmask(signal.SIG_BLOCK, interrupts)
    try:
        reaper.start()
    finally:
        signal.pthread_sigmask(signal.SIG_UNBLOCK, interrupts)
    reaper.join(seconds)
    if reaper.is_alive():
        raise subprocess.TimeoutExpired(process.args, seconds)
    return process.returncode


def stop_group(process):
    """Stop every member of the process's group: SIGTERM, then SIGKILL.

    The waits bound how long the leader may take to exit; a leader that has
    already exited makes them immediate, and the group's other members
    receive both signals back to back.
    """
    for sig, wait in ((signal.SIGTERM, 10), (signal.SIGKILL, 10)):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            return
        try:
            process.wait(timeout=wait)
            break
        except subprocess.TimeoutExpired:
            continue
    with contextlib.suppress(ProcessLookupError):
        os.killpg(process.pid, signal.SIGKILL)
