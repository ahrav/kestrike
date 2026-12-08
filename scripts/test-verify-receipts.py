#!/usr/bin/env python3
"""Exercise verify-receipts.py on the committed catalog and on seeded lane evidence."""

import contextlib
import atexit
import copy
import functools
import types
import dataclasses
import importlib.util
import io
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SCRIPT = ROOT / "scripts/verify-receipts.py"
SELECT = ROOT / "scripts/select-tests.py"


def load(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


os.environ.pop("GITHUB_STEP_SUMMARY", None)
verify = load("verify_receipts", SCRIPT)
read_json = verify.read_json
select = load("select_tests", SELECT)
rc11_fixture = load("test_judge_rc11", ROOT / "scripts/test-judge-rc11.py")
RC11 = rc11_fixture.EXPECTED
genmc_fixture = load("test_judge_genmc", ROOT / "scripts/test-judge-genmc.py")
GENMC = genmc_fixture.EXPECTED
try:
    CATALOG = json.loads(verify.CATALOG.read_text())
except (OSError, ValueError) as error:
    raise SystemExit(f"test-verify-receipts: unreadable catalog: {error}") from error
ORACLE_RECORD = next(i for i, record in enumerate(CATALOG["records"]) if record["id"] == "oracle-verdict-credits-only-activated-pass")
INVENTORY = select.load_inventory(select.INVENTORY)
WORKFLOW = verify.WORKFLOW.read_text()
JOBS = verify.workflow_jobs(WORKFLOW)
REVISION = "0123456789abcdef0123456789abcdef01234567"
# A fuzz lane record with the frame run, the campaign run and both parser runs finished.
COMPLETED_FUZZ = {
    "seeds": 22, "runs": 184733, "seconds": 61,
    "campaign": {"seeds": 4, "runs": 5832, "seconds": 121, "executed": 5832, "pass": 5000, "unsuccessful": 800, "invalid": 32,
                 "incomplete": 0, "unsupported": 0, "failure": 0, "nonseed_pass": 63},
    "parsers": {name: {"seeds": 9, "runs": 40383, "seconds": 61, "executed": 40383, "pass": 30000, "unsuccessful": 0, "invalid": 10383,
                       "incomplete": 0, "unsupported": 0, "failure": 0, "nonseed_pass": 900} for name in ("record", "wire")},
}
FUZZ_ROWS = select.load_inventory(select.INVENTORY)["qualified"]["fuzz"]["rows"]


# The case the workspace lane runs outside the hold, and the output of a passing run of it as `unheld.txt` holds it.
MOUNT_CASE = re.search(r"^MOUNT_CASE=(\S+)$", (ROOT / "scripts/rust-lane.sh").read_text(), re.M).group(1)
UNHELD_PASSED = f"test {MOUNT_CASE} ... ok\n"
UNHELD_OUTPUT = ("     Running unittests src/lib.rs (target/debug/deps/kestrike-0123456789abcdef)\n\nrunning 1 test\n"
                 f"{UNHELD_PASSED}\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 11501 filtered out; "
                 "finished in 0.13s\n")


def credit_in_process(*args, env=None):
    """Run `verify-receipts.py` with `args` in this process, with the catalog admission and the census, which other
    cases cover, left out and the step summary unset; return (code, report). `env` replaces the environment."""
    environment = {key: value for key, value in (os.environ if env is None else env).items() if key != "GITHUB_STEP_SUMMARY"}
    with mock.patch.dict(os.environ, environment, clear=True), mock.patch.object(verify, "admit", return_value=[]), \
            mock.patch.object(verify, "census_judgment", return_value=([], [])), \
            contextlib.redirect_stdout(io.StringIO()) as stdout, contextlib.redirect_stderr(io.StringIO()):
        code = verify.main(list(args))
    try:
        return code, json.loads(stdout.getvalue().splitlines()[0])
    except (ValueError, IndexError) as error:
        raise AssertionError(f"no JSON report: {stdout.getvalue()!r}") from error


def fuzz_logs(path, record=COMPLETED_FUZZ):
    """Write into `path` the raw logs, exit code and control log a fuzz lane leaves beside `record`: each target's
    seed-corpus and Done lines, each worker target's counts line and seed-pass log, and the planted control's audit
    before its abort."""
    def done(run):
        return f"INFO: seed corpus: files: {run['seeds']} min: 1b max: 9b\nDone {run['runs']} runs in {run['seconds']} second(s)\n"
    (path / "run.txt").write_text(done(record))
    for target in ("campaign", "record", "wire"):
        run = record["campaign"] if target == "campaign" else record["parsers"][target]
        line = f"fuzz: {target} " + " ".join(f"{key}={run[key]}" for key in verify.FUZZ_FIELDS if key in run)
        (path / f"{target}.txt").write_text(done(run) + line + "\n")
        seeded = {**dict.fromkeys(verify.FUZZ_FIELDS, 0), "executed": run["seeds"], "pass": run["seeds"]}
        (path / f"{target}-seeded.txt").write_text(f"fuzz: {target} " + " ".join(f"{key}={value}" for key, value in seeded.items()) + "\n")
    (path / "campaign-control.txt").write_text("fuzz: audited and tore down planted: planted: complete violation\n==1==ERROR: deadly signal\n")
    (path / "exit.txt").write_text("0\n")
HEADER = "     Running unittests src/lib.rs (target/debug/deps/kestrike-b42c7cc1393e6040)"
WORKER_HEADER = "     Running src/worker.rs (target/debug/deps/sim_worker-406c4a569d4203d8)"
SOAK_HEADER = "     Running tests/soak_cli.rs (target/debug/deps/soak_cli-5b1f0c7d2a9e4c36)"
NET_UNIT_HEADER = "     Running src/net_unit.rs (target/debug/deps/net_unit-7e1c9a3b5d2f4068)"
FAILOVER_UNIT_HEADER = "     Running src/failover_unit.rs (target/debug/deps/failover_unit-2b4d6f8091a3c5e7)"
# The workspace lane's protocol contract case, as scripts/rust-lane.sh names it.
CONTRACT_CASE = re.search(r"^CONTRACT_CASE=(\S+)$", (ROOT / "scripts/rust-lane.sh").read_text(), re.M).group(1)
# The workspace lane's bound on the peak resident memory of the library's test process, in MiB, as scripts/rust-lane.sh
# names it, and the file name of that process's binary in the fixtures' `HEADER`.
LIBRARY_PEAK_MIB = int(re.search(r"^LIBRARY_PEAK_MIB=(\d+)$", (ROOT / "scripts/rust-lane.sh").read_text(), re.M).group(1))
LIBRARY_BINARY = "kestrike-b42c7cc1393e6040"
NET_UNIT_BINARY = "net_unit-7e1c9a3b5d2f4068"
FAILOVER_UNIT_BINARY = "failover_unit-2b4d6f8091a3c5e7"
WORKSPACE_NAMED = {test for record in CATALOG["records"] if record["job"] == "workspace"
                   for test in [*record["tests"], *(control["test"] for control in record["controls"])]}
# The required targets that hold a test a workspace record names.
WORKSPACE_TARGETS = tuple(target for target, required in INVENTORY["ordinary"]["kestrike"]["required"].items()
                          if WORKSPACE_NAMED & set(required["tests"]))
LOOM_HEADER = "     Running unittests src/lib.rs (/tmp/loom-target/release/deps/kestrike-9b91aa9cade47514)"
UNRELATED_ASAN = ["storage::writable_tests::with_reads_holding_every_read_slot_a_fill_still_publishes"]
PUT_FAMILIES = {
    "put-authority-then-ready-before-input", "put-source-custody-until-receipt-and-device-return",
    "put-full-receipt-is-not-publication", "put-then-get-exact-bytes", "put-duplicate-receipt-adds-no-credit",
    "put-replay-and-unknown-outcome", "put-cancel-and-invalidation-keep-custody",
    "mixed-get-and-put-progress-holds-every-bound",
}


def listing(names, header):
    return "\n".join([header, *(f"{name}: test" for name in names), "", f"{len(names)} tests, 0 benchmarks"]) + "\n"


def summary(passed, failed, ignored, filtered=0):
    return (
        f"test result: {'ok' if failed == 0 else 'FAILED'}. {passed} passed; {failed} failed; "
        f"{ignored} ignored; 0 measured; {filtered} filtered out; finished in 0.79s"
    )


def contract_output(outcome="ok"):
    """The output the workspace lane's contract step leaves in `contract.txt`: the worker target's run of the protocol
    contract case by exact ID, the case's line ending in `outcome`. An `outcome` of None is the run of a filter that
    selects no case, which exits 0 as a passing run does."""
    if outcome is None:
        return f"{WORKER_HEADER}\n\nrunning 0 tests\n\n{summary(0, 0, 0, 61)}\n\n"
    passed = outcome != "FAILED"
    return (f"{WORKER_HEADER}\n\nrunning 1 test\ntest {CONTRACT_CASE} ... {outcome}\n\n"
            f"{summary(int(passed), int(not passed), 0, 60)}\n\n")


def peak_record(library_kib=LIBRARY_PEAK_MIB << 9):
    """The record the workspace lane's peak runner leaves in `peak-rss.txt`: a row for each test binary of the suite,
    its file name, its end and its peak resident memory in KiB, the library's test process at `library_kib`, half the
    lane's bound where none is given, and the processes of `net_unit` and `failover_unit` at a quarter of that bound
    each."""
    return (f"{LIBRARY_BINARY}\texit 0\t{library_kib}\n"
            "sim_worker-406c4a569d4203d8\texit 0\t262144\nsoak_cli-5b1f0c7d2a9e4c36\texit 0\t65536\n"
            f"{NET_UNIT_BINARY}\texit 0\t{LIBRARY_PEAK_MIB << 8}\n{FAILOVER_UNIT_BINARY}\texit 0\t{LIBRARY_PEAK_MIB << 8}\n")


def module_witnesses(target="kestrike", crate="kestrike"):
    required = INVENTORY["ordinary"][crate]["required"][target]
    names = list(required["tests"])
    for module in required["modules"]:
        if not any(name.startswith(module + "::") for name in names):
            names.append(f"{module}::a_module_witness")
    return names


def with_timeout(workflow, job, minutes):
    """Return the workflow with the job's own `timeout-minutes` set to `minutes`."""
    edited, count = re.subn(
        rf"(\n  {re.escape(job)}:\n(?:    .*\n)*?    timeout-minutes: )\d+\n", rf"\g<1>{minutes}\n", workflow, count=1,
    )
    if count != 1:
        raise AssertionError(f"job {job} has no timeout-minutes line")
    return edited


REFERENCE = r"(?:(?:P-[EN]|EBS4-E|S3-D|EX-SA|CG-SA|CG-FC|PR-TEN|PR-CLI|PR-RST|PR-PERF)-\d+|P-CHC-[EN]\d+|P-CWC-[EN]\d+|P-DF-[EN]\d+|P-CO-[EN]\d+|P-CP-(?:[EN]\d+|N2a)|ebs-cache-[ne]-\d+(?:, ebs-cache-[ne]-\d+)*|T\d+)"
# A property names the issue or pull request that states it: a kestrike issue as `#N`, or one in the blotter
# tracker as `blotter issue N` or `blotter pull request N`.
SOURCE = r"(?:#\d+|blotter (?:issue|pull request) \d+)"
PROPERTY_GRAMMAR = (rf"^{SOURCE} (?:{REFERENCE}|[a-z][a-z0-9]*(?:-[a-z0-9]+)+)"
                    rf"(?:; (?:{SOURCE} )?(?:{REFERENCE}|[A-Z]+[a-z]+(?:[A-Z]+[a-z]*)+))*$")


class VerifyReceipts(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-receipts-")
        self.addCleanup(self.temp.cleanup)
        self.dir = Path(self.temp.name)

    def test_quint_credit_withholds_only_records_requiring_a_blocked_case(self):
        fixture_module = load("quint_gate_fixture", ROOT / "scripts/test-judge-quint.py")
        fixture = fixture_module.JudgeQuint()
        fixture.setUp()
        self.addCleanup(fixture.doCleanups)
        self.assertTrue(fixture.judge()["credited"])
        code, report = self.run_script("credit", "--job", "quint", "--receipt", str(fixture.evidence / "receipt.json"),
                                      "--evidence", str(fixture.evidence), "--revision", "0" * 40)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(set(report["blocked"]), {"detect-fixed-incident-progress", "detect-declared-progress", "preserve-p4-retention-proposed"})
        self.assertEqual(report["blocked"]["detect-fixed-incident-progress"], {"detect-progress": "AQ-15", "detect-broken-progress": "AQ-15"})
        self.assertEqual(report["blocked"]["detect-declared-progress"],
                         {"detect-declared-progress": "AQ-15", "detect-broken-declared-progress": "AQ-15"})
        self.assertNotIn("detect-fixed-incident-progress", report["obligations"])
        self.assertNotIn("detect-declared-progress", report["obligations"])
        expected = {row["id"] for row in CATALOG["records"] if row["job"] == "quint"} - set(report["blocked"])
        self.assertEqual(set(report["obligations"]), expected)

    def quint_join(self, run):
        """A credited join of both shards of `run`, a GitHub run and attempt or a host run, each shard with every
        case the committed registry gives it, moved to `join` under this case's directory after the judge wrote it."""
        fixture = load("quint_gate_fixture", ROOT / "scripts/test-judge-quint.py")
        judge, root = fixture.judge_quint, self.dir.resolve()
        produced = root / "produced"
        (produced / "shards").mkdir(parents=True)
        for index in judge.SHARDS:
            fixture.shard_artifact(root / str(index), produced / "shards" / fixture.shard_directory(index, run), index,
                                   list(judge.shard_cases(fixture.CASES, index)), run, REVISION)
        with mock.patch.dict(os.environ, fixture.run_environment(run), clear=True), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(judge.main(["judge", "--evidence", str(produced), "--revision", REVISION]), 0)
        produced.rename(root / "join")
        return root / "join"

    def quint_credit(self, evidence, run):
        """Run `credit --job quint --receipt --read-only` in-process on `evidence` under an environment that names
        `run`, a GitHub run and attempt, a host run or none, with the catalog admission and the census, which this
        evidence does not reach, left out; return (code, report)."""
        kept = {key: value for key, value in os.environ.items()
                if key not in ("GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "QUINT_HOST_RUN")}
        with mock.patch.dict(os.environ, {**kept, **run}, clear=True), mock.patch.object(verify, "admit", return_value=[]), \
                mock.patch.object(verify, "census_judgment", return_value=([], [])), \
                contextlib.redirect_stdout(io.StringIO()) as stdout, contextlib.redirect_stderr(io.StringIO()):
            code = verify.main(["credit", "--job", "quint", "--receipt", str(evidence / "receipt.json"),
                                "--evidence", str(evidence), "--revision", REVISION, "--read-only"])
        try:
            return code, json.loads(stdout.getvalue())
        except ValueError:
            self.fail(f"no JSON report: {stdout.getvalue()!r}")

    def test_quint_credit_rederives_a_join_from_both_shard_artifacts_under_the_producing_run(self):
        """A join's receipt binds `report.json`, `pins.txt` and `quint-shards.json` and none of a single run's files, so
        credit requires the sharded evidence list of it. The judge takes the run and attempt it requires of the
        shards from the environment, so the join re-derives at any path, and only from a directory that holds both
        shard artifacts under `shards/`, under the producing run's identity."""
        ci = {"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3"}
        root = self.dir.resolve()
        join = self.quint_join(ci)

        def files():
            return {str(path.relative_to(join)): path.read_bytes() for path in sorted(join.rglob("*")) if path.is_file()}

        before = files()
        code, report = self.quint_credit(join, ci)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(set(report["obligations"]),
                         {row["id"] for row in CATALOG["records"] if row["job"] == "quint"} - set(report["blocked"]))
        self.assertEqual(files(), before, "a read-only credit writes nothing")
        receipts = root / "receipts"
        receipts.mkdir()
        for name in ("report.json", "receipt.json", "pins.txt", "quint-shards.json"):
            shutil.copy(join / name, receipts / name)
        for evidence, identity in ((join, {}), (join, {**ci, "GITHUB_RUN_ATTEMPT": "4"}), (receipts, ci)):
            with self.subTest(evidence=evidence.name, identity=identity):
                code, report = self.quint_credit(evidence, identity)
                self.assertEqual((code, report["credited"], self.codes(report)), (1, False, ["unbound-input"]), report)
        (join / "quint-shards.json").write_text("{}\n")
        code, report = self.quint_credit(join, ci)
        self.assertEqual((code, self.codes(report)), (1, ["unbound-input"]), report)
        self.assertIn("quint-shards.json changed since the receipt or is missing", [r["reason"] for r in report["refusals"]])

    HOST = {"QUINT_HOST_RUN": "host-20261204T112307Z-9f2c61ab"}

    def test_quint_credit_rederives_a_host_join_under_its_host_run_alone(self):
        """A host join's receipt names its run under `host` and no CI run. It credits at `credit --receipt` the
        records a GitHub join's credits there, judged again from both shard directories under the host run's name.
        Under no run, another host run's name or a GitHub run, and from a directory without the shards, the import
        is refused."""
        root, join = self.dir.resolve(), self.quint_join(self.HOST)
        receipt = read_json(join / "receipt.json")
        self.assertEqual((receipt["host"], set(receipt["ci"].values())), (self.HOST, {None}))

        def files():
            return {str(path.relative_to(join)): path.read_bytes() for path in sorted(join.rglob("*")) if path.is_file()}

        before = files()
        code, report = self.quint_credit(join, self.HOST)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(set(report["obligations"]),
                         {row["id"] for row in CATALOG["records"] if row["job"] == "quint"} - set(report["blocked"]))
        self.assertEqual(files(), before, "a read-only credit writes nothing")
        receipts = root / "receipts"
        receipts.mkdir()
        for name in ("report.json", "receipt.json", "pins.txt", "quint-shards.json"):
            shutil.copy(join / name, receipts / name)
        rows = ((join, {}), (join, {"QUINT_HOST_RUN": "host-20261204T112307Z-00000000"}),
                (join, {"GITHUB_RUN_ID": "42", "GITHUB_RUN_ATTEMPT": "3"}), (receipts, self.HOST))
        for evidence, run in rows:
            with self.subTest(evidence=evidence.name, run=run):
                code, report = self.quint_credit(evidence, run)
                self.assertEqual((code, report["credited"], self.codes(report)), (1, False, ["unbound-input"]), report)

    def test_a_host_joins_receipt_with_a_value_in_its_ci_is_refused_by_its_shape(self):
        """`credit --receipt` leaves `ci` out of its comparison with the derived receipt, so the shape check holds a
        receipt to one kind of run: a host join's receipt with a run, an attempt or a job written into its `ci` is
        refused, though every other member is the derived one, and the receipt as the judge wrote it credits."""
        join = self.quint_join(self.HOST)
        saved = read_json(join / "receipt.json")
        for key, value in (("GITHUB_RUN_ID", "42"), ("GITHUB_RUN_ATTEMPT", "3"), ("GITHUB_JOB", "quint")):
            with self.subTest(key=key):
                (join / "receipt.json").write_text(json.dumps({**saved, "ci": {**saved["ci"], key: value}}))
                code, report = self.quint_credit(join, self.HOST)
                self.assertEqual((code, report["credited"]), (1, False), report)
                self.assertIn(("unbound-input", "the imported receipt has no receipt's shape: "
                               "the receipt names a host run beside a CI run, attempt or job"),
                              [(refusal["code"], refusal["reason"]) for refusal in report["refusals"]])
        (join / "receipt.json").write_text(json.dumps(saved))
        code, report = self.quint_credit(join, self.HOST)
        self.assertEqual((code, report["refusals"]), (0, []), report)

    def test_a_receipts_host_member_is_a_mapping_of_strings_beside_a_ci_of_nulls(self):
        """A receipt names one kind of run. Its `host` member, where it has one, is a mapping whose values are
        strings, and stands beside a `ci` whose every member is null; a GitHub receipt has no `host` member."""
        nulls = {"GITHUB_RUN_ID": None, "GITHUB_RUN_ATTEMPT": None, "GITHUB_JOB": None}
        hosted = {"job": "quint", "ci": nulls, "host": self.HOST}
        self.assertIsNone(verify.receipt_shape_gap(hosted))
        self.assertIsNone(verify.receipt_shape_gap({"job": "quint", "ci": {**nulls, "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"}}))
        both = "the receipt names a host run beside a CI run, attempt or job"
        rows = [({"host": None}, "the receipt's host is NoneType, not dict"), ({"host": []}, "the receipt's host is list, not dict"),
                ({"host": "host-20261204T112307Z-9f2c61ab"}, "the receipt's host is str, not dict"),
                ({"host": {"QUINT_HOST_RUN": 7}}, "the receipt's host holds a value that is no string"),
                ({"host": {"QUINT_HOST_RUN": None}}, "the receipt's host holds a value that is no string"),
                *(({"ci": {**nulls, key: "1"}}, both) for key in nulls),
                ({"ci": {**nulls, "GITHUB_RUN_ID": "7"}, "host": {}}, both)]
        for change, gap in rows:
            with self.subTest(change=change):
                self.assertEqual(verify.receipt_shape_gap({**hosted, **change}), gap)

    def test_quint_blocks_refuses_undeclared_cases_and_empty_gates(self):
        for blocked in ({"absent": "AQ-15"}, {"detect-progress": ""}):
            manifest = self.dir / "expected.json"
            manifest.write_text(json.dumps({**read_json(verify.CHECKER_JOBS["quint"]), "blocked": blocked}))
            with mock.patch.dict(verify.CHECKER_JOBS, {"quint": manifest}):
                with self.assertRaisesRegex(verify.Crash, "undeclared case or empty gate"):
                    verify.quint_blocks(CATALOG)

    def test_same_json_holds_only_for_one_value_of_one_type_at_every_level(self):
        """A saved value is the derived one when the two are equal and of one JSON type at every level, whatever the
        order of an object's members; `==` alone holds `false` equal to `0`, `1` to `true` and `1.0` to `1`."""
        self.assertTrue(verify.same_json({"a": [1, {"b": None}], "c": "x", "d": 1.5, "e": True},
                                         {"e": True, "d": 1.5, "c": "x", "a": [1, {"b": None}]}))
        others = {"false for 0": (False, 0), "1 for true": (1, True), "1.0 for 1": (1.0, 1), "null for false": (None, False),
                  "a nested false for 0": ({"a": [0]}, {"a": [False]}), "a member's 1 for true": ({"a": 1}, {"a": True}),
                  "another value": ("a", "b"), "another member value": ({"a": 1}, {"a": 2}), "another item": ([1], [2]),
                  "a member more": ({"a": 1, "b": 2}, {"a": 1}), "an item more": ([1, 2], [1]),
                  "another order of items": ([1, 2], [2, 1]), "a list for an object": ([], {})}
        for name, (left, right) in others.items():
            with self.subTest(name):
                self.assertFalse(verify.same_json(left, right))
                self.assertFalse(verify.same_json(right, left))

    def test_blocked_summary_names_each_case_and_external_gate(self):
        self.assertEqual(verify.blocked_lines({"record": {"case": "AQ-15"}}), ["- record: case withheld at AQ-15; no credit"])

    def run_script(self, *args, env=None):
        result = subprocess.run([sys.executable, str(SCRIPT), *args], capture_output=True, text=True, check=False, env=env)
        try:
            return result.returncode, json.loads(result.stdout)
        except ValueError:
            self.fail(f"no JSON report: {result.stdout!r} {result.stderr!r}")

    def evidence(self, name, runnable, ignored, failed=(), exit_code=0, header=HEADER, cfg_args=("--cfg", "ordinary", "--crate", "kestrike", "--target", "kestrike"), extra_output="", more_targets=()):
        """Write a lane's evidence: one target section from the arguments, then one per `(header, runnable, ignored)` in `more_targets`."""
        evidence = self.dir / name
        evidence.mkdir()
        sections = [(header, runnable, ignored, extra_output), *((h, names, skipped, "") for h, names, skipped in more_targets)]
        (evidence / "list.txt").write_text("".join(listing(names + skipped, h) for h, names, skipped, _ in sections))
        (evidence / "ignored.txt").write_text("".join(listing(skipped, h) for h, _, skipped, _ in sections))
        run = ""
        for h, names, skipped, trailer in sections:
            lines = [f"test {n} ... {'FAILED' if n in failed else 'ok'}" for n in names]
            lines += [f"test {n} ... ignored, needs hardware" for n in skipped]
            failures = len(set(names) & set(failed))
            run += f"{h}\n" + "\n".join(lines) + f"\n{trailer}{summary(len(names) - failures, failures, len(skipped), 1484 if 'loom' in h else 0)}\n"
        (evidence / "run.txt").write_text(run)
        (evidence / "exit.txt").write_text(f"{exit_code}\n")
        (evidence / "pins.txt").write_text("- rustc 1.99.0 (b940084d7 2026-09-28)\n")
        common = [*cfg_args, "--list", str(evidence / "list.txt"), "--ignored", str(evidence / "ignored.txt")]
        with (evidence / "selection.json").open("w") as out:
            subprocess.run([sys.executable, str(SELECT), "listing", *common], stdout=out, stderr=subprocess.DEVNULL, check=False)
        with (evidence / "report.json").open("w") as out:
            subprocess.run(
                [sys.executable, str(SELECT), "run", *common, "--output", str(evidence / "run.txt"), "--exit", str(exit_code)],
                stdout=out, stderr=subprocess.DEVNULL, check=False,
            )
        return evidence

    def workspace_evidence(self, name="workspace", **kwargs):
        """The workspace lane's evidence as `--cfg ordinary` judges its whole-workspace listing: every declared target
        of every crate, a required target with its witnesses and every other with one test, each with its declared
        ignores, `kestrike` first, and beside it `unheld.txt` with the passing run of the case the lane runs
        outside the hold, the passing output of the lane's protocol contract step and the peak runner's record of a
        suite whose library process stays within the lane's bound."""
        headers = {"kestrike": HEADER, "sim_worker": WORKER_HEADER, "soak_cli": SOAK_HEADER, "net_unit": NET_UNIT_HEADER,
                   "failover_unit": FAILOVER_UNIT_HEADER}
        self.assertLessEqual(set(WORKSPACE_TARGETS), set(headers), "a workspace record names a test of a target the fixture lists as generic")
        sections = []
        for crate, declared in INVENTORY["ordinary"].items():
            for target in declared["targets"]:
                header = headers.get(target) or (f"   Doc-tests {target.removeprefix('doc:')}" if target.startswith("doc:") else
                                                 f"     Running unittests src/lib.rs (target/debug/deps/{target}-0123456789abcdef)")
                runnable = module_witnesses(target, crate) if target in declared.get("required", {}) else ["tests::a_listed_test"]
                sections.append((target, (header, runnable, declared["ignored"].get(target, []))))
        sections.sort(key=lambda section: section[0] != "kestrike")
        (header, runnable, ignored), *more = (section for _, section in sections)
        evidence = self.evidence(name, runnable, ignored, header=header, cfg_args=("--cfg", "ordinary"), more_targets=tuple(more), **kwargs)
        (evidence / "unheld.txt").write_text(UNHELD_OUTPUT)
        (evidence / "contract.txt").write_text(contract_output())
        (evidence / "peak-rss.txt").write_text(peak_record())
        return evidence

    def loom_evidence(self, module, name=None, **kwargs):
        declared = INVENTORY["loom"][module]
        runnable = [t for t in declared["tests"] if t not in declared["ignored"]]
        # The lane runs the library test target the module's entry declares, so the listing's header names it.
        return self.evidence(
            name or module, runnable, declared["ignored"], header=LOOM_HEADER.replace("kestrike", declared["target"]),
            cfg_args=("--cfg", "loom", "--module", module), **kwargs,
        )

    def credit(self, evidence, job, module=None, **changes):
        code, report = self.run_script("receipt", "--job", job, *(["--module", module] if module else []), "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 0, report)
        receipt = self.receipt_of(evidence)
        receipt.update(changes)
        path = evidence / "judged.json"
        path.write_text(json.dumps(receipt))
        return self.run_script("credit", "--job", job, *(["--module", module] if module else []), "--evidence", str(evidence), "--revision", REVISION, "--receipt", str(path))

    def codes(self, report):
        return sorted({r["code"] for r in report["refusals"]})

    def receipt_of(self, evidence):
        try:
            return json.loads((evidence / "receipt.json").read_text())
        except (OSError, ValueError) as error:
            self.fail(f"no receipt in {evidence}: {error}")

    def test_the_committed_catalog_is_admitted_and_covers_every_lane(self):
        self.assertEqual(verify.admit(CATALOG, INVENTORY, JOBS), [])
        code, report = self.run_script("admit")
        self.assertEqual((code, report["refusals"], report["records"]), (0, [], len(CATALOG["records"])))
        self.assertEqual(report[verify.SAVED_JOIN_ONLY], verify.saved_join_only(CATALOG))
        census, needs_kernel = verify.census_judgment(CATALOG, INVENTORY)
        self.assertEqual((census, report["census_needs_kernel"]), ([], needs_kernel))
        self.assertTrue(needs_kernel, "the census reports its needs-kernel obligations beside admission")
        intake, opened = verify.intake_judgment(CATALOG, verify.INTAKE)
        self.assertEqual((intake, {key: report[key] for key in opened}), ([], opened))
        ratchet, listed = verify.ratchet_judgment(CATALOG, verify.CONTROL_LESS)
        self.assertEqual((ratchet, report["control_less"]), ([], listed))
        self.assertEqual(listed, sum(not record["controls"] and "no_control" not in record for record in CATALOG["records"]))

        jobs = {r["job"] for r in CATALOG["records"]}
        self.assertEqual(jobs, {"workspace", "campaigns", "search", "fuzz-smoke", "long-run", "search-nightly", "loom", "miri", "sweep",
                                "rc11", "verus", "genmc", "kani", "tlc", "quint", "fuzz", "isa-x86-64", "isa-aarch64", "asan", "qemu",
                                *verify.TAG_COMPARE})
        self.assertEqual({job for job in JOBS if JOBS[job]["credit"]} - jobs, set(verify.ENVELOPED) - jobs)
        self.assertEqual({r["module"] for r in CATALOG["records"] if r["job"] == "loom"}, set(INVENTORY["loom"]))
        self.assertLessEqual(PUT_FAMILIES, {r["id"] for r in CATALOG["records"]})
        for record in CATALOG["records"]:
            self.assertRegex(record["property"], PROPERTY_GRAMMAR)
            for control in record["controls"]:
                self.assertIn(control["violation"], verify.control_text(control["test"], record["job"]), control["test"])
        self.assertEqual(CATALOG["baseline"], INVENTORY["baseline"])

    def test_the_property_grammar_admits_numbered_rules_and_named_invariants(self):
        for good in ("#175 P-CHC-N2; P-CHC-N3", "#175 P-CHC-E1",
                     "blotter issue 1278 T3; T21", "blotter issue 1166 P-N-326; blotter issue 1278 T23; RouteMonotonic", "#8 P-E-122", "#61 isa-required-entry",
                     "blotter issue 1278 EX-SA-1; CG-SA-1; PR-TEN-4; NoWriteBeforeFB", "blotter issue 1278 T5; FBAfterOwnBump; NoPredecessorEffectAfterFB",
                     "blotter issue 1278 T13; T21; T23; PR-CLI-1", "blotter issue 1278 T23; PR-CLI-2; PR-CLI-5; CG-FC-1; RouteMonotonic",
                     "blotter issue 1278 T18; T19; T24; PR-RST-3; PR-RST-4; PR-PERF-1; SlotNotOverwrittenWhileNamed; PossNamedCoversStore; RootNamedByStore; SelfValidatingRead",
                     "#182 P-CWC-N1; P-CWC-N2; P-CWC-N3; P-CWC-N4", "#221 P-DF-N2", "#221 P-DF-E20; P-DF-N10",
                     "#206 P-CO-N12", "#206 P-CO-N12; P-CO-E1",
                     "#238 P-CP-N1; P-CP-N2a; P-CP-E9"):
            self.assertRegex(good, PROPERTY_GRAMMAR)
        for bad in ("blotter issue 1278 t3", "blotter issue 1278 T", "blotter issue 1278 T3;T21", "blotter issue 1278 T3; routeMonotonic", "blotter issue 1278 T3; Route", "blotter issue 1278 RouteMonotonic",
                    "blotter issue 1278 T3; FB", "#175 P-CHC-N", "#175 P-CHC-E-1", "#175 P-CHC-X2", "#182 P-CWC-N", "#182 P-CWC-1",
                    "#221 P-DF-N", "#221 P-DF-2", "#221 P-DF-N-2",
                    "#206 P-CO-N", "#206 P-CO-E-1", "#206 P-CO-X2", "#206 P-CO-12",
                    "#238 P-CP-N", "#238 P-CP-N1 to P-CP-N15", "#238 P-CP-N2b", "#238 P-CP-X1",
                    "#238 P-CP-E9a", "#238 P-CP-N1; P-CP-N15a"):
            self.assertNotRegex(bad, PROPERTY_GRAMMAR)

    def test_a_census_refusal_refuses_admission_under_the_census_code(self):
        catalog = copy.deepcopy(CATALOG)
        catalog["records"] = [r for r in catalog["records"] if r["id"] != "mc-gate-contention"]
        census, _ = verify.census_judgment(catalog, INVENTORY)
        self.assertEqual({(r["code"], r["record"]) for r in census}, {("census", "storage/gate word")})
        self.assertIn("dangling-check", census[0]["reason"])

    def test_module_spans_follow_source_content_and_keep_nested_functions_out(self):
        source = "fn witness() {}\nmod nested {\nfn witness() {}\n}\n"
        for _ in range(2):
            self.assertEqual(list(verify.direct_items(source, "witness")), ["fn witness() {}"])
        moved = "mod outer {\n" + source + "}\n"
        self.assertEqual(list(verify.direct_items(moved, "witness")), [])
        self.assertIsInstance(verify.module_spans(source), tuple)

    def test_indexed_fn_headers_and_brace_spans_match_the_regex_and_depth_count(self):
        """`fn_matches` yields what `re.finditer` yields for each fn header, and `fn_spans` ends each item where a
        depth count from its opening brace returns to zero, on stacked attributes, a name that prefixes another,
        two candidate line starts for one fn, a stray close, an unclosed item and a name the index cannot hold; and
        `direct_tests` keeps the items that carry `test`, which in this source are those whose own `fn_header`
        attribute lines hold `#[test]`."""
        source = ("#[test]\n#[ignore]\nfn foo() { if x { y } }\nfn foo_bar() {}\n}\npub fn foo() {}\n"
                  "#[cfg(test)]\n    #[test]\n  pub(crate) async fn\n  foo() { { }\nfn foo() {\n")
        code = verify.masked(source)

        def depth_spans(header):
            found = []
            for item in re.finditer(header, code, re.M):
                start, depth = code.find("{", item.end()), 0
                for index in range(max(start, 0), len(code) if start >= 0 else 0):
                    depth += {"{": 1, "}": -1}.get(code[index], 0)
                    if depth == 0:
                        found.append((item.start(), index + 1))
                        break
            return found

        for name in ("foo", "foo_bar", "fo", "bar", "x.y"):
            header = verify.fn_header(name)
            with self.subTest(name=name):
                self.assertEqual(list(verify.fn_matches(name, code)),
                                 [found.span() for found in re.finditer(header, code, re.M)])
                self.assertEqual(list(verify.fn_spans(source, name)), depth_spans(header))
                self.assertEqual(list(verify.fn_spans(source, name)), list(verify.spans(source, header)))
                self.assertEqual(list(verify.direct_tests(source, name)),
                                 [item for item in verify.direct_items(source, name)
                                  if re.search(r"^[ \t]*#\[test\]$", re.match(header, item, re.M).group(1), re.M)])
        self.assertEqual(len(list(verify.fn_spans(source, "foo"))), 2)

    def test_a_path_attribute_moves_a_test_module_into_its_file(self):
        source, inline = verify.module_file("native::env::init_tests::concurrent_entrants_elect_one_native_initializer", "kestrike")
        self.assertIn("fn concurrent_entrants_elect_one_native_initializer()", source)
        self.assertEqual(inline, ())

    def test_a_mod_rs_module_and_plain_mod_declarations_lead_to_their_files(self):
        for test in [
            "failover::zone_loop::tests::actuate::two_loops_racing_at_the_census_designate_one_host",
            "failover::report::status::tests::status_fields_and_fixtures",
            "failover::zone_loop::tests::tick::each_tick_builds_its_part_from_its_own_survey_rows",
        ]:
            source, inline = verify.module_file(test, "kestrike")
            self.assertIn(f"fn {test.rsplit('::', 1)[-1]}()", source, test)
            self.assertEqual(inline, (), test)
            self.assertTrue(verify.declares_test(test, "kestrike"), test)
        self.assertFalse(verify.declares_test("failover::zone_loop::tests::actuate::no_such_case", "kestrike"))
        self.assertFalse(verify.declares_test("failover::report::status::tests::no_such_case", "kestrike"))
        self.assertFalse(verify.declares_test("failover::zone_loop::tests::tick::no_such_case", "kestrike"))
        self.assertFalse(verify.declares_test("tree::failover::report::status::tests::status_fields_and_fixtures", "kestrike"),
                         "the crate root's `#[cfg(any())] mod tree;`, which no build compiles")

    def test_a_witness_resolves_only_through_declarations_from_the_crate_root(self):
        def test_fn(name="witness", body=""):
            return "#[test]\nfn " + name + "() {" + body + "}\n"
        layout = {
            "lib.rs": (
                "mod declared;\nmod sibling {\n    mod hidden;\n}\n"
                "const TEXT: &str = r\"\nmod quoted;\n\";\n"
                "/*\nmod commented;\n*/\n"
                "mod outer {\n    #[path = \"moved.rs\"]\n    mod inner;\n}\n"
                "#[path = \"gone.rs\"]\nmod gone;\nmod absent;\n"
                "#[path = \"real.rs\"]\nmod mapped;\n"
                "#[cfg_attr(test, path = \"real.rs\")]\nmod conditional;\n"
                "#[cfg(test)] mod braced {\n    const OPEN: &str = \"{\";\n" + test_fn() + "}\n"
                "#[cfg(a)]\nmod alternative {}\n#[cfg(not(a))]\nmod alternative {\n" + test_fn() + "}\n"
                "#[cfg(any())]\n#[path = \"real.rs\"]\nmod disabled;\n"
                "#[cfg(any())]\nmod skipped;\n"
                "#[cfg( any ( ) )]\nmod unbuilt {\n" + test_fn() + "}\n"
                "#[cfg(not(any()))]\nmod enabled {\n" + test_fn() + "}\n"
                "#[cfg(test)] // not #[cfg(any())]\nmod remarked {\n" + test_fn() + "}\n"
                "mod control {\n    mod nested {\n" + test_fn("probe", " \"planted\"; ") + "    }\n"
                + test_fn("probe") + "}\n"
                "#[cfg(a)]\nmod twin {\n" + test_fn("probe", " \"planted\"; ") + "}\n"
                "#[cfg(not(a))]\nmod twin {\n" + test_fn("probe") + "}\n"
                "#[cfg(a)]\nmod reached;\n#[cfg(not(a))]\npub(crate) mod reached;\n"
                "mod deep;\n"
                "#[cfg(a)]\nmod rerouted {\n" + test_fn("probe", " \"planted\"; ") + "}\n"
                "#[cfg_attr(not(a), path = \"unseen.rs\")]\nmod rerouted;\n"
                "#[cfg(a)]\nmod wrapped {\n" + test_fn("probe", " \"planted\"; ") + "}\n"
                "#[cfg_attr(\n    not(a),\n    path = \"unseen.rs\"\n)]\nmod wrapped;\n"
                "#[cfg_attr(\n    test,\n    path = \"real.rs\"\n)]\nmod lone;\n"
                "#[cfg(\n    any()\n)]\nmod never {\n" + test_fn() + "}\n"
                "#[path =\n    \"real.rs\"]\nmod folded;\n"
                "#[cfg_attr(\n    not(test),\n    expect(dead_code, reason = \"the path [of] least ] resistance\")\n)]\n"
                "pub(crate) mod linted;\n"
                "#[cfg(test)]\n// #[path = \"real.rs\"]\nmod noted;\n"
                "/*\ninclude!(\"removed.rs\");\ninclude!(\"remarked.rs\");\n*/\n"
                + test_fn("at_root")
            ),
            "declared.rs": "mod inner {\n" + test_fn() + "}\n",
            "orphan/mod.rs": test_fn(),
            "orphan.rs": test_fn(),
            "hidden.rs": test_fn(),
            "sibling/hidden.rs": test_fn("hidden_witness"),
            "quoted.rs": test_fn(),
            "commented.rs": test_fn(),
            "moved.rs": test_fn("decoy"),
            "outer/moved.rs": test_fn("moved_witness"),
            "mapped.rs": test_fn("conventional"),
            "conditional.rs": test_fn("conventional_twin"),
            "skipped.rs": test_fn(),
            "real.rs": test_fn("mapped_witness"),
            "reached.rs": test_fn("probe", " \"kept\"; "),
            "unseen.rs": test_fn("probe"),
            # A module file, where no `include!` is expanded: one twin holds the fn and the other includes it.
            "deep.rs": (
                "#[cfg(a)]\nmod spliced {\n" + test_fn("probe", " \"planted\"; ") + "}\n"
                "#[cfg(not(a))]\nmod spliced {\n    include!(\"unseen.rs\");\n}\n"
            ),
            "lone.rs": test_fn("conventional_lone"),
            "linted.rs": test_fn("probe", " \"linted\"; "),
            "noted.rs": test_fn("live"),
            "remarked.rs": test_fn("at_remarked_root"),
        }
        # A second crate whose root is `main.rs`; it declares `control::probe` as the first crate does.
        binary = test_fn("at_main") + "mod control {\n" + test_fn("probe", " \"second\"; ") + "}\n"
        # A package with a library and a binary: each root is a crate, and both declare `shared`.
        both = {
            "lib.rs": "mod shared;\n",
            "main.rs": "mod shared;\nmod launcher {\n    mod tests {\n" + test_fn("in_binary") + "    }\n}\n",
            "shared.rs": test_fn("probe", " \"shared\"; "),
        }
        with tempfile.TemporaryDirectory(prefix="kestrike-tree-") as root:
            source = Path(root) / "crates" / "tree" / "src"
            for name, text in layout.items():
                (source / name).parent.mkdir(parents=True, exist_ok=True)
                (source / name).write_text(text, encoding="utf-8")
            (Path(root) / "crates" / "binary" / "src").mkdir(parents=True)
            (Path(root) / "crates" / "binary" / "src" / "main.rs").write_text(binary, encoding="utf-8")
            (Path(root) / "crates" / "both" / "src").mkdir(parents=True)
            for name, text in both.items():
                (Path(root) / "crates" / "both" / "src" / name).write_text(text, encoding="utf-8")
            patched = mock.patch.object(verify, "ROOT", Path(root))
            patched.start()
            caches = (verify.module_scopes, verify.declares_test, verify.control_text)
            for cached in caches:
                cached.cache_clear()
            try:
                for declared in ("declared::inner::witness", "sibling::hidden::hidden_witness",
                                 "outer::inner::moved_witness", "mapped::mapped_witness", "braced::witness",
                                 "alternative::witness", "enabled::witness", "remarked::witness", "at_root",
                                 "folded::mapped_witness", "linted::probe", "noted::live"):
                    self.assertTrue(verify.declares_test(declared, "tree"), declared)
                for orphan in ("orphan::witness", "hidden::witness", "quoted::witness", "commented::witness",
                               "sibling::hidden::witness", "outer::inner::decoy", "mapped::conventional",
                               "gone::witness", "absent::witness", "at_root_missing",
                               "conditional::conventional_twin", "conditional::mapped_witness",
                               "disabled::mapped_witness", "skipped::witness", "unbuilt::witness",
                               "at_remarked_root", "lone::conventional_lone", "lone::mapped_witness",
                               "never::witness", "noted::mapped_witness"):
                    self.assertFalse(verify.declares_test(orphan, "tree"), orphan)
                self.assertNotIn("planted", verify.control_text("control::probe", None, "tree"))
                self.assertIn("fn probe()", verify.control_text("control::probe", None, "tree"))
                self.assertEqual(verify.control_text("orphan::witness", None, "tree"), "")
                self.assertTrue(verify.declares_test("at_main", "binary"), "a crate rooted at main.rs")
                self.assertFalse(verify.declares_test("at_main", "tree"))
                self.assertIn("second", verify.control_text("control::probe", None, "binary"))
                self.assertEqual(verify.control_text("control::probe"), "", "a control two crates declare, no crate named")
                self.assertEqual(verify.control_text("twin::probe", None, "tree"), "",
                                 "two definitions that differ, under exclusive cfg predicates")
                self.assertIn("kept", verify.control_text("reached::probe", None, "tree"),
                              "one file that two declarations reach")
                self.assertEqual(verify.control_text("deep::spliced::probe", None, "tree"), "",
                                 "a reached scope with no direct fn, which includes its definition")
                self.assertEqual(verify.control_text("rerouted::probe", None, "tree"), "",
                                 "a declaration whose path override the reader cannot follow")
                self.assertEqual(verify.control_text("wrapped::probe", None, "tree"), "",
                                 "the same override wrapped across lines")
                self.assertIn("linted", verify.control_text("linted::probe", None, "tree"),
                              "a wrapped attribute that names no path override")
                self.assertTrue(verify.declares_test("launcher::tests::in_binary", "both"),
                                "the binary root of a package with a library")
                self.assertTrue(verify.declares_test("shared::probe", "both"))
                self.assertIn("shared", verify.control_text("shared::probe", None, "both"),
                              "one file that both roots declare")
            finally:
                patched.stop()
                for cached in caches:
                    cached.cache_clear()

    def test_a_crate_root_keeps_the_line_of_an_include_whose_file_cannot_be_read(self):
        test = "#[test]\nfn witness() {}\n"
        with tempfile.TemporaryDirectory(prefix="kestrike-tree-") as root:
            source = Path(root) / "crates" / "tree" / "src"
            source.mkdir(parents=True)
            (source / "lib.rs").write_text(
                '#[cfg(feature = "made")]\ninclude!("made.rs");\ninclude!("bytes.rs");\ninclude!("held.rs");\n'
                'include!("open.rs");\nmod kept {\n' + test + '}\ninclude!("parts.rs");\n', encoding="utf-8")
            (source / "bytes.rs").write_bytes(b"mod cut {\n#[test]\nfn witness() {}\n}\n// \xff\n")
            (source / "held.rs").mkdir()
            (source / "open.rs").write_text("/* never closed\nmod lost {\n" + test + "}\n", encoding="utf-8")
            (source / "parts.rs").write_text("mod part {\n" + test + "}\n", encoding="utf-8")
            patched = mock.patch.object(verify, "ROOT", Path(root))
            patched.start()
            caches = (verify.module_scopes, verify.declares_test, verify.control_text, verify.crate_source,
                      verify.bounded_text)
            for cached in caches:
                cached.cache_clear()
            try:
                # rustc refuses a build that compiles an `include!` of a file it cannot read, so a tree that
                # builds holds such a call behind a condition. The root keeps the line of a file that the tree
                # lacks, of one that is no UTF-8, of a name that is a directory and of a file whose block comment
                # never closes, as the shared walk passes over such a call, and takes the text of the file behind
                # them. The comment that never closes takes no item behind its call from the root.
                (text, directory), = verify.crate_roots(source)
                self.assertEqual(directory, source)
                for kept in ("made.rs", "bytes.rs", "held.rs", "open.rs"):
                    self.assertIn(f'include!("{kept}");\n', text)
                self.assertNotIn("parts.rs", text)
                self.assertTrue(verify.declares_test("kept::witness", "tree"))
                self.assertTrue(verify.declares_test("part::witness", "tree"))
                self.assertIn("fn witness()", verify.control_text("part::witness", None, "tree"))
                # A test that only such a file could declare has no witness.
                self.assertFalse(verify.declares_test("cut::witness", "tree"))
                self.assertFalse(verify.declares_test("lost::witness", "tree"))
            finally:
                patched.stop()
                for cached in caches:
                    cached.cache_clear()

    def test_every_declared_litmus_test_is_named_by_an_rc11_record(self):
        named = {test for record in CATALOG["records"] if record["job"] == "rc11" for test in record["tests"]}
        self.assertEqual(sorted(set(RC11["tests"]) - named), [])

    def admit(self, edit, catalog=None, jobs=None):
        catalog = copy.deepcopy(catalog or CATALOG)
        edit(catalog)
        return verify.admit(catalog, INVENTORY, jobs or JOBS)

    def test_a_nonexistent_test_id_is_refused(self):
        refusals = self.admit(lambda c: c["records"][1]["tests"].append("storage::device::table_tests::a_test_nobody_wrote"))
        self.assertEqual([r["code"] for r in refusals], ["nonexistent-test"])
        self.assertIn("a_test_nobody_wrote", refusals[0]["reason"])
        refusals = self.admit(lambda c: c["records"][1]["controls"].append({"test": "storage::device::table_tests::no_such_control", "violation": "refusal"}))
        self.assertEqual([r["code"] for r in refusals], ["nonexistent-test"])
        self.assertIn("no_such_control", refusals[0]["reason"])
        loom = next(i for i, r in enumerate(CATALOG["records"]) if r.get("module") == "credit_model")
        refusals = self.admit(lambda c: c["records"][loom]["tests"].append("storage::credit_model::missing"))
        self.assertEqual([r["code"] for r in refusals], ["nonexistent-test"])
        refusals = self.admit(lambda c: c["records"][loom].update(module="other_model"))
        self.assertIn("nonexistent-test", [r["code"] for r in refusals])

    def test_a_catalog_test_absent_from_the_sources_is_refused_through_the_derived_inventory(self):
        """`admit` reads the inventory declared from the catalog it judges, so a catalog test the inventory
        derives is admitted only when the crate sources hold a `#[test]` fn under its module path; a sim_worker
        test the inventory lists itself needs no source item."""
        committed = json.loads(select.read(select.INVENTORY))
        registry = select.load_registry(select.REGISTRY, committed["baseline"])
        catalog = copy.deepcopy(CATALOG)
        bogus = [
            "storage::device::table_tests::a_test_nobody_wrote",
            "storage::device::geometry::new",
            "storage::reserve::nowhere::same_size_extents_of_different_owners_return_only_their_own_units",
            "timestamp::verification::round_trips_through_bytes",
            "storage::device::geometry::device_ranges_refuse_each_fault_distinctly",
            "storage::reserve::same_size_extents_of_different_owners_return_only_their_own_units",
            "timestamp::tests::round_trips_through_bytes",
        ]
        catalog["records"][1]["tests"] += [*bogus, "histories::each_history_replays_in_a_fresh_process"]
        refusals = verify.admit(catalog, select.declare(committed, registry, catalog), JOBS)
        self.assertEqual([r["code"] for r in refusals], ["nonexistent-test"] * len(bogus))
        for test, refusal in zip(bogus, refusals):
            self.assertIn(test, refusal["reason"])
            self.assertIn("sources", refusal["reason"])

    def made_tree(self, files):
        """Writes the crate `tree` with `files` under a scratch root, which is the repository's root until the
        test ends."""
        for name, text in {"Cargo.toml": '[package]\nname = "tree"\n', **files}.items():
            (self.dir / "crates/tree" / name).parent.mkdir(parents=True, exist_ok=True)
            (self.dir / "crates/tree" / name).write_text(text, encoding="utf-8")
        patched = mock.patch.object(verify, "ROOT", self.dir)
        patched.start()
        self.addCleanup(patched.stop)
        for cached in (verify.module_scopes, verify.declares_test, verify.control_text, verify.crate_source,
                       verify.bounded_text):
            cached.cache_clear()
            self.addCleanup(cached.cache_clear)

    def derived_refusals(self, tests, controls=()):
        """Returns what `admit` refuses of a catalog whose one record names `tests` and `controls` in the
        workspace job, each a test that the inventory derives for the crate `tree`."""
        record = {"id": "made", "property": "a property", "transition": "a transition", "invariant": "an invariant",
                  "job": "workspace", "tests": list(tests), "controls": list(controls), "reference": "a reference"}
        catalog = {"baseline": INVENTORY["baseline"], "records": [record]}
        inventory = {"baseline": INVENTORY["baseline"], "ordinary": {"tree": {"ignored": {}, "required": {"tree": {
            "catalog": "workspace", "tests": [*tests, *(control["test"] for control in controls)]}}}}}
        return verify.admit(catalog, inventory, {name: JOBS[name] for name in ("workspace", verify.GATE, *verify.ENVELOPED)})

    def both_readers(self, files, held):
        """Asserts for each test of `files`, test IDs to their files under `src/`, that the walk of a regression's
        test and the catalog's resolver hold it where `held` names it, and neither where it does not."""
        for name, file in files.items():
            with self.subTest(test=name):
                gap = verify.regression_gap(verify.regression_target(f"crates/tree/src/{file}"), name)
                self.assertEqual(gap is None, name in held, gap)
                self.assertEqual(verify.declares_test(name, "tree"), name in held)

    def test_a_catalog_test_behind_a_mod_item_that_no_build_compiles_is_refused(self):
        """A catalog test that the inventory derives is admitted only where some build holds it. The resolver
        follows no `mod` item under a `cfg` that no build meets, in each spelling that the walk reads as one,
        and it follows the second item of a name that stands beside such an item."""
        test = "#[test]\nfn t() {}\n"
        unbuilt = {"m": "cfg(r#any())", "plain": "cfg(any())", "constant": "cfg(false)", "attribute": "r#cfg(any())",
                   "comma": "cfg(any(),)"}
        built = {"kept": "cfg(not(r#any()))", "option": "cfg(r#false)"}
        self.made_tree({
            "src/lib.rs": "".join(f"#[{gate}]\nmod {name};\n" for name, gate in {**unbuilt, **built}.items())
                          + '#[cfg(r#any())]\n#[path = "old.rs"]\nmod twin;\nmod twin;\n',
            "src/old.rs": "#[test]\nfn old() {}\n",
            "src/twin.rs": '#[test]\nfn t() {\n    panic!("the built twin");\n}\n',
            **{f"src/{name}.rs": test for name in (*unbuilt, *built)}})
        # rustc 1.99.0 lists `kept::t` and `twin::t` of this crate, and `option::t` with them in a build with
        # `--cfg r#false`: `r#any()` is `any()`, and `r#false` names an option. The test of `twin.rs` is the
        # one that it lists, so `old.rs`, which the item under `cfg(r#any())` names, holds no test of a build.
        held = [f"{name}::t" for name in (*built, "twin")]
        lost = [*(f"{name}::t" for name in unbuilt), "twin::old"]
        self.both_readers({**{name: f"{name.split('::')[0]}.rs" for name in (*lost, *held)}, "twin::old": "old.rs"}, held)
        # The control's text is that of the one fn that a build compiles: the item under `cfg(r#any())` leads to
        # no scope, so the file without a fn `t` that it names takes no text from the control.
        self.assertEqual(self.derived_refusals([*lost, *held[:-1]], [{"test": "twin::t", "violation": "the built twin"}]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in lost])

    def test_a_catalog_test_in_a_scope_that_no_build_compiles_is_refused(self):
        """The resolver takes no scope that opens with an inner `cfg` that no build meets, a file or an inline
        block, as the walk takes none: such a scope holds no test of a build and leads to no module."""
        test = "#[test]\nfn t() {}\n"
        self.made_tree({
            "src/lib.rs": "mod head;\nmod second;\nmod deep;\nmod open;\nmod option;\nmod mark;\nmod marked;\n"
                          '#[path = "far.rs"]\nmod named;\n'
                          "mod inline {\n    #![cfg(any())]\n    #[test]\n    fn t() {}\n}\n"
                          "mod block {\n    #![cfg(not(any()))]\n    #[test]\n    fn t() {}\n}\n",
            "src/head.rs": "#![cfg(r#any())]\n" + test, "src/second.rs": "#![allow(unused)]\n#![r#cfg(false,)]\n" + test,
            "src/deep.rs": "#![cfg(false)]\nmod below;\n", "src/deep/below.rs": test,
            "src/open.rs": "#![cfg(not(r#any()))]\n" + test, "src/option.rs": "#![cfg(r#false)]\n" + test,
            "src/mark.rs": "\ufeff#![cfg(false)]\n" + test, "src/marked.rs": "\ufeff" + test,
            "src/far.rs": "\ufeff#![cfg(any())]\n" + test})
        # rustc 1.99.0 lists `block::t`, `open::t` and `marked::t` of this crate, and `option::t` with them in a
        # build with `--cfg r#false`. It lists no test of a file or a block that opens with `cfg(any())` or
        # `cfg(false)` in one of their spellings, alone or behind another inner attribute, and none of a module
        # below one. It takes a byte-order mark off a file's head, so the attribute behind the mark opens
        # `mark.rs` and `far.rs`, and the test behind the mark of `marked.rs` is one.
        held = ["block::t", "open::t", "option::t", "marked::t"]
        lost = {"head::t": "head.rs", "second::t": "second.rs", "deep::below::t": "deep/below.rs", "inline::t": "lib.rs",
                "mark::t": "mark.rs", "named::t": "far.rs"}
        self.both_readers({**lost, "block::t": "lib.rs", "open::t": "open.rs", "option::t": "option.rs",
                           "marked::t": "marked.rs"}, held)
        self.assertEqual(self.derived_refusals([*lost, *held]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in lost])
        # A crate root behind the mark opens the same way: no build compiles a module of it.
        self.made_tree({"src/lib.rs": "\ufeff#![cfg(false)]\nmod open;\n"})
        self.both_readers({"open::t": "open.rs"}, [])

    def test_a_catalog_test_under_a_cfg_that_no_build_meets_is_refused_on_a_fn_and_behind_an_include(self):
        """The resolver takes no fn under a `cfg` that no build meets and splices no `include!` call of a crate
        root under one, as the walk takes neither, and it takes a control's text from the fn that a build
        compiles where such a fn of its name stands beside it."""
        test = "#[test]\nfn t() {}\n"
        self.made_tree({
            "src/lib.rs": "mod own;\nmod apart;\nmod kept;\nmod twin;\n"
                          '#[cfg(false)]\ninclude!("off.rs");\n#[cfg(not(any()))]\ninclude!("on.rs");\n',
            "src/own.rs": "#[cfg(r#any())]\n" + test,
            "src/apart.rs": "#[cfg(false)]\n\n// A line between the two attributes.\n#[allow(unused)]\n" + test,
            "src/kept.rs": "#[cfg(not(false))]\n" + test,
            "src/twin.rs": '#[cfg(false)]\n#[test]\nfn t() {\n    panic!("the unbuilt twin");\n}\n'
                           '#[test]\nfn t() {\n    panic!("the built twin");\n}\n',
            "src/off.rs": "mod first;\nmod second;\n", "src/on.rs": "mod third;\nmod fourth;\n",
            **{f"src/{name}.rs": test for name in ("first", "second", "third", "fourth")}})
        # rustc 1.99.0 lists `kept::t`, `twin::t`, `third::t` and `fourth::t` of this crate. The attribute above
        # an `include!` call takes the call out, and each item of the file with it, the second as the first.
        held = ["kept::t", "third::t", "fourth::t", "twin::t"]
        lost = ["own::t", "apart::t", "first::t", "second::t"]
        self.both_readers({name: f"{name.split('::')[0]}.rs" for name in (*lost, *held)}, held)
        self.assertEqual(verify.control_text("twin::t", crate="tree"), '#[test]\nfn t() {\n    panic!("the built twin");\n}')
        self.assertEqual(self.derived_refusals([*lost, *held[:-1]], [{"test": "twin::t", "violation": "the built twin"}]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in lost])

    def test_a_catalog_test_is_one_under_the_attribute_test_by_its_tokens_and_outside_each_block_that_is_no_module(self):
        """The resolver reads the attribute `test` of a fn as the walk reads it, by its tokens wherever its
        lines break, and it takes a fn inside a block that makes it local for no test, as the walk takes it."""
        self.made_tree({
            "src/lib.rs": "mod spelled;\nmod local;\n",
            "src/spelled.rs": "# [test]\nfn spaced() {}\n#[r#test]\nfn raw() {}\n#[ test ]\nfn padded() {}\n"
                              "#[test] #[ignore]\nfn shared() {}\nfn before() {} #[test]\nfn trailing() {}\n"
                              "#\n[test]\nfn broken() {}\n#[test]\nfn plain() {}\nfn after() {}\n"
                              "#[cfg(test)]\nfn conditioned() {}\n#[doc = \"#[test]\"]\nfn described() {}\n"
                              "#[test]\n#[should_panic(\n    expected = \"wrapped\"\n)]\nfn wrapped() {\n    panic!(\"wrapped\");\n}\n"
                              "#[test]\n// A comment between the attribute and the fn.\nfn noted() {}\n"
                              "#[test] fn lined() {}\n",
            "src/local.rs": "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }\n"
                            "fn outer() {\n    #[test]\n    fn in_fn() {}\n}\n"
                            "const HELD: () = unsafe {\n    #[test]\n    fn in_unsafe_const() {}\n};\n"
                            "pub struct Sized {\n    pub held: [u8; {\n        #[test]\n        fn in_length() {}\n        1\n    }],\n}\n"
                            "wrap! {\n    fn holder() {\n        #[test]\n        fn in_fn_in_call() {}\n    }\n}\n"
                            "wrap! {\n    #[test]\n    fn in_call() {}\n}\n#[test]\nfn top() {}\n"
                            "macro_rules! block { ($($t:tt)*) => { { $($t)* 1 } }; }\n"
                            "const ROUND: u8 = (block! {\n    #[test]\n    fn in_call_in_parentheses() {}\n});\n"
                            "const SUM: u8 = 1 + block! {\n    #[test]\n    fn in_call_behind_operator() {}\n};\n"
                            "macro_rules! r#type { ($($t:tt)*) => { $($t)* }; }\n"
                            "r#type! {\n    #[test]\n    fn in_raw_keyword_call() {}\n}\n"})
        # rustc 1.99.0 lists thirteen tests of this crate. Nine of `spelled` that both readers hold: under
        # `test` with blank and with a line's end behind the `#`, under its raw identifier, with blank beside the word, on one line with
        # `#[ignore]`, on the line of the item before, on a line of its own, above an attribute that wraps
        # over lines, and above a comment's line. A fn behind a test, under
        # `cfg(test)` alone and under an attribute whose string holds the words is none. Three of `local`: at
        # the file's top, in the block of a macro call and in the block of a call to a macro under the raw
        # identifier of a keyword. A fn inside the body of a fn, alone and in a macro
        # call's block, inside the block of a `const` behind `unsafe` and inside the block of an array length
        # is local to that block, and so is one in the input of a macro call that stands where no item stands,
        # inside the parentheses that a `const` is set to and behind an operator. The thirteenth that rustc
        # lists is `spelled::lined`, under an attribute on the fn's own line, which rustfmt writes on two:
        # neither reader reads an item whose signature opens no line, and both refuse the test.
        held = [*(f"spelled::{name}" for name in ("spaced", "raw", "padded", "shared", "trailing", "broken", "plain",
                                                    "wrapped", "noted")),
                "local::in_call", "local::top", "local::in_raw_keyword_call"]
        lost = [*(f"spelled::{name}" for name in ("before", "after", "conditioned", "described", "lined")),
                *(f"local::{name}" for name in ("outer", "in_fn", "in_unsafe_const", "in_length", "in_fn_in_call",
                                                "in_call_in_parentheses", "in_call_behind_operator"))]
        self.both_readers({name: f"{name.split('::')[0]}.rs" for name in (*lost, *held)}, held)
        self.assertEqual(self.derived_refusals([*lost, *held]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in lost])

    def test_a_catalog_test_is_one_of_the_file_that_a_path_value_names_by_the_tokens_of_its_attribute(self):
        """The resolver reads the `path` value of a `mod` item as the walk reads it, by the tokens of the item's
        attributes wherever their lines break: it follows the file or the directory that the value names and
        not the item's default place."""
        named, stale = "#[test]\nfn named() {}\n", "#[test]\nfn stale() {}\n"
        self.made_tree({
            "src/lib.rs": '# [path = "other.rs"]\nmod spaced;\nfn before() {} #[path = "far.rs"]\nmod trailing;\n'
                          '#[r#path = "word.rs"]\nmod raw;\n#[\u200epath\u200f=\u200e"aimed.rs"]\nmod pointed;\n'
                          '#\n[path = "split.rs"]\nmod broken;\n# [path = "pool"]\nmod pond {\n    mod fish;\n}\n'
                          '#[path = "plain.rs"]\nmod usual;\n#[cfg_attr(test, path = "met.rs")]\nmod chosen;\n',
            **{f"src/{name}.rs": named for name in ("other", "far", "word", "aimed", "split", "pool/fish", "plain", "met")},
            **{f"src/{name}.rs": stale
               for name in ("spaced", "trailing", "raw", "pointed", "broken", "pond/fish", "usual", "chosen")}})
        # rustc 1.99.0 lists eight tests of this crate, each the `named` of the file that a `path` value names,
        # and no `stale` of an item's default place: with blank and with a line's end behind the `#` of the
        # attribute, on an item and on a block, with the attribute on the line of the item before, under the
        # raw identifier `r#path`, with a mark of direction beside the name and the `=`, and as rustfmt writes
        # it.
        files = {"spaced": ("other.rs", "spaced.rs"), "trailing": ("far.rs", "trailing.rs"), "raw": ("word.rs", "raw.rs"),
                 "pointed": ("aimed.rs", "pointed.rs"), "broken": ("split.rs", "broken.rs"),
                 "pond::fish": ("pool/fish.rs", "pond/fish.rs"), "usual": ("plain.rs", "usual.rs")}
        held = [f"{module}::named" for module in files]
        lost = [f"{module}::stale" for module in files]
        self.both_readers({**{f"{module}::named": file for module, (file, _) in files.items()},
                           **{f"{module}::stale": file for module, (_, file) in files.items()}}, held)
        # The eighth is `chosen::named`, whose value stands inside `cfg_attr`: the walk follows the value's
        # file and the default place, since some build takes each, and the resolver follows neither: a module
        # behind a value that holds in some builds alone is one that it does not read.
        self.assertIsNone(verify.regression_gap(verify.regression_target("crates/tree/src/met.rs"), "chosen::named"))
        self.assertEqual(verify.module_declarations(verify.scope_file(self.dir / "crates/tree/src/lib.rs"), "chosen"),
                         (("unreadable", None),))
        # rustc 1.99.0 refuses a crate whose `path` value is empty, and the resolver reads the item as one it
        # does not follow.
        self.assertEqual(verify.module_declarations('#[path = ""]\nmod empty;\n', "empty"), (("unreadable", None),))
        chosen = ["chosen::named", "chosen::stale"]
        self.assertEqual(self.derived_refusals([*lost, *chosen, *held]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in (*lost, *chosen)])

    def test_a_catalog_test_behind_a_mod_item_inside_a_block_that_is_no_module_is_refused(self):
        """The resolver follows no `mod` item inside a block that makes an item local, as the walk follows none:
        a module that the body of a fn or the block of a `const` holds is named by no path from the crate's
        root, and neither is one in the input of a macro call that stands where no item stands."""
        module = "    mod {name} {{\n        #[test]\n        fn t() {{}}\n    }}\n"
        self.made_tree({
            "src/lib.rs": "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }\n"
                          "macro_rules! block { ($($t:tt)*) => { { $($t)* 1 } }; }\n"
                          "macro_rules! kind { ($($t:tt)*) => { [u8; { $($t)* 1 }] }; }\n"
                          "fn holder() {\n    mod in_fn {\n        #[test]\n        fn t() {}\n    }\n}\n"
                          "const HELD: () = {\n    mod in_const {\n        #[test]\n        fn t() {}\n    }\n};\n"
                          "wrap! {\n    mod in_call {\n        #[test]\n        fn t() {}\n    }\n}\n"
                          "mod outer {\n    fn holder() {\n        mod deep {\n            #[test]\n            fn t() {}\n"
                          "        }\n    }\n    #[test]\n    fn t() {}\n"
                          "    const BELOW: u8 = block!(\n        mod in_round_below {\n            #[test]\n"
                          "            fn t() {}\n        }\n    );\n"
                          "    wrap!(\n        mod in_item_place_below {\n            #[test]\n            fn t() {}\n"
                          "        }\n    );\n}\n#[test]\nfn control() {}\n"
                          "const SET: u8 = block! {\n" + module.format(name="in_placed_call") + "};\n"
                          "const ROUND: u8 = block!(\n" + module.format(name="in_round") + ");\n"
                          "const SQUARE: u8 = block![\n" + module.format(name="in_square") + "];\n"
                          "static TYPED: kind!(\n" + module.format(name="in_type") + ") = [0];\n"
                          "const SUM: u8 = 1 + block!(\n" + module.format(name="behind_operator") + ");\n"
                          "const FILE: u8 = block!(\n    #[path = \"in_file.rs\"]\n    mod in_file;\n);\n"
                          "const DEEP: u8 = block!(\n    wrap!(\n        mod in_call_in_round {\n            #[test]\n"
                          "            fn t() {}\n        }\n    );\n);\n"
                          "const LINE: u8 = block!( mod on_one_line { #[test] fn t() {} } );\n"
                          "wrap!(\n" + module.format(name="in_item_place") + ");\n"
                          "wrap![\n" + module.format(name="in_item_square") + "];\n"
                          "wrap!(\n    const INNER: u8 = block!(\n        mod in_round_in_call {\n"
                          "            #[test]\n            fn t() {}\n        }\n    );\n);\n"
                          "const INCLUDED: u8 =\n    include!(\"opened.rs\");\n",
            "src/in_file.rs": "#[test]\nfn t() {}\n",
            "src/opened.rs": "block!(\n" + module.format(name="in_included") + ")\n"})
        # rustc 1.99.0 lists six tests of this crate: `control`, `outer::t`, `in_call::t`, and a test of each
        # module in the parentheses or the square brackets of a macro call that stands where an item stands,
        # `in_item_place::t`, `in_item_square::t` and `outer::in_item_place_below::t`. It lists no test of a
        # module inside the body of a fn, at the file's top and inside a module, or inside the block of a
        # `const`. And it lists none of a module in the input of a macro call that stands where no item
        # stands, which gives an expression or a type: in the braces, the parentheses and the square brackets
        # of a call that a `const` is set to, at the file's top and inside a module, in a call that is a type,
        # in a call behind an operator, of a `mod` item that names its file there, and in the parentheses of a
        # call that stands where an item stands inside the input of one that does not. Both readers follow a
        # `mod` item where rustc lists its tests and nowhere else.
        held = ["control", "outer::t", "in_item_place::t", "in_item_square::t", "outer::in_item_place_below::t"]
        lost = ["in_fn::t", "in_const::t", "outer::deep::t", "in_placed_call::t", "in_round::t", "in_square::t",
                "in_type::t", "behind_operator::t", "outer::in_round_below::t", "in_call_in_round::t", "in_file::t"]
        # Written on one line the tokens of such a module hold no item that either reader reads, since a
        # signature counts where it opens its line, so both refuse its test as well.
        lined = ["on_one_line::t"]
        self.both_readers({**{name: "lib.rs" for name in (*lost, *lined, *held)}, "in_file::t": "in_file.rs"}, held)
        # The sixth that it lists stands in a module that a macro call passes through its braces. The resolver
        # follows that `mod` item, and the walk, which expands no macro, follows none inside a block of braces.
        self.assertTrue(verify.declares_test("in_call::t", "tree"))
        self.assertEqual(verify.regression_gap(verify.regression_target("crates/tree/src/lib.rs"), "in_call::t"),
                         "fix.regression 'crates/tree/src/lib.rs' declares no #[test] fn 'in_call::t'")
        # Inside the input of a macro call that stands where an item stands, each reader takes a group that
        # is no body for the macro's grouping and expands no macro. So both follow a `mod` item in the
        # parentheses of a second call there that a `const` is set to, and hold `in_round_in_call::t`, which
        # rustc does not list.
        self.assertTrue(verify.declares_test("in_round_in_call::t", "tree"))
        self.assertIsNone(verify.regression_gap(verify.regression_target("crates/tree/src/lib.rs"), "in_round_in_call::t"))
        # An `include!` call that a `const` is set to gives an expression as well, and rustc lists no
        # `in_included::t` of the module in the parentheses of the macro call that opens the included file.
        # The walk takes an `include!` call at a line's start for one that gives its file's items to the
        # scope, wherever the call stands, and in that file the macro call stands at the opening, where an
        # item stands: it follows the `mod` item and holds the test. The resolver reads the file's text in
        # the place of the call, behind the `=`, and refuses it.
        self.assertFalse(verify.declares_test("in_included::t", "tree"))
        self.assertIsNone(verify.regression_gap(verify.regression_target("crates/tree/src/opened.rs"), "in_included::t"))
        self.assertEqual(self.derived_refusals([*lost, *lined, *held, "in_call::t", "in_round_in_call::t"]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in (*lost, *lined)])

    def test_a_catalog_test_in_a_group_under_a_cfg_that_no_build_meets_is_refused(self):
        """The resolver takes no fn, no `mod` item and no `include!` call of a crate root inside a group, a macro
        call's braces or parentheses, that stands under a `cfg` that no build meets, as the walk takes none."""
        test = "#[test]\nfn t() {}\n"
        wrapped = "wrap! {\n    #[test]\n    fn t() {}\n}\n"
        self.made_tree({
            "src/lib.rs": "mod grouped;\nmod live;\nmod pair;\n"
                          '#[cfg(false)]\nwrap! {\n    include!("off.rs");\n}\n'
                          '#[cfg(not(false))]\nwrap! {\n    include!("on.rs");\n}\n'
                          "#[cfg(r#any())]\nwrap!(\n    mod second;\n);\n#[cfg(not(any()))]\nwrap!(\n    mod fourth;\n);\n",
            "src/grouped.rs": "#[cfg(any())]\n" + wrapped, "src/live.rs": "#[cfg(not(any()))]\n" + wrapped,
            "src/pair.rs": '#[cfg(false)]\nwrap! {\n    #[test]\n    fn t() {\n        panic!("the unbuilt twin");\n    }\n}\n'
                           '#[test]\nfn t() {\n    panic!("the built twin");\n}\n',
            "src/off.rs": "mod first;\n", "src/on.rs": "mod third;\n",
            **{f"src/{name}.rs": test for name in ("first", "second", "third", "fourth")}})
        # With `wrap!` a macro that gives back its tokens, rustc 1.99.0 lists `live::t`, `pair::t`, `third::t`
        # and `fourth::t` of this crate: it takes a macro call under a `cfg` that is false out of the build
        # with all that its group holds.
        held = ["live::t", "third::t", "fourth::t", "pair::t"]
        lost = ["grouped::t", "first::t", "second::t"]
        self.both_readers({name: f"{name.split('::')[0]}.rs" for name in (*lost, *held)}, held)
        self.assertEqual(verify.control_text("pair::t", crate="tree"), '#[test]\nfn t() {\n    panic!("the built twin");\n}')
        self.assertEqual(self.derived_refusals([*lost, *held[:-1]], [{"test": "pair::t", "violation": "the built twin"}]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in lost])

    def test_a_catalog_test_under_a_cfg_that_no_build_meets_is_refused_wherever_the_attribute_s_lines_break(self):
        """The resolver reads a `cfg` attribute that no build meets on a `mod` item, on a fn and on an
        `include!` call of a crate root by its tokens, as the walk reads it, so the two hold the same tests
        under such a `cfg` where its lines break otherwise than rustfmt writes them."""
        test = "#[test]\nfn t() {}\n"
        self.made_tree({
            "src/lib.rs": "# [cfg(any())]\nmod spaced;\n#[cfg(false)]\n#[cfg_attr(any(), doc([[[1]]]))]\nmod deep;\n"
                          "mod first; #[cfg(any())]\nmod shared;\n#\u200e[cfg(false)]\nmod turned;\nmod own;\nmod kept;\n"
                          '#\n[cfg(any())]\ninclude!("off.rs");\n# [cfg(not(any()))]\ninclude!("on.rs");\n',
            "src/own.rs": "# [cfg(any())]\n" + test, "src/kept.rs": "# [cfg(not(any()))]\n" + test,
            "src/off.rs": "mod second;\n", "src/on.rs": "mod third;\n",
            **{f"src/{name}.rs": test for name in ("spaced", "deep", "first", "shared", "turned", "second", "third")}})
        # rustc 1.99.0 lists `first::t`, `kept::t` and `third::t` of this crate. No build compiles an item or a
        # call under `cfg(any())` or `cfg(false)` with blank, a line's end or a mark of direction behind the
        # `#` of the attribute, above an attribute whose brackets nest four deep, or on the line of the item
        # before.
        held = ["first::t", "kept::t", "third::t"]
        lost = ["spaced::t", "deep::t", "shared::t", "turned::t", "own::t", "second::t"]
        self.both_readers({name: f"{name.split('::')[0]}.rs" for name in (*lost, *held)}, held)
        self.assertEqual(self.derived_refusals([*lost, *held]), [
            {"code": "nonexistent-test", "record": "made",
             "reason": f"{name} is no #[test] fn under its module path in the tree sources"} for name in lost])

    def test_a_registry_ignored_required_test_is_refused(self):
        """A catalog that cites a registry-ignored test is refused by name through the inventory declared from
        that same catalog, the path the `admit` command takes."""
        committed = json.loads(select.read(select.INVENTORY))
        registry = select.load_registry(select.REGISTRY, committed["baseline"])
        catalog = copy.deepcopy(CATALOG)
        catalog["records"][1]["tests"].append("storage::churn_tests::churn_replay")
        refusals = verify.admit(catalog, select.declare(committed, registry, catalog), JOBS)
        self.assertEqual([(r["code"], r["record"]) for r in refusals], [("ignored-required-test", CATALOG["records"][1]["id"])])
        inventory = copy.deepcopy(INVENTORY)
        inventory["loom"]["credit_model"]["ignored"].append("storage::credit_model::dropping_the_return_fence_hides_a_credit")
        refusals = verify.admit(copy.deepcopy(CATALOG), inventory, JOBS)
        self.assertEqual([r["code"] for r in refusals], ["ignored-required-test"])

    def test_a_missing_workflow_job_is_refused(self):
        refusals = self.admit(lambda c: c["records"][ORACLE_RECORD].update(job="creusot"))
        self.assertEqual([r["code"] for r in refusals], ["missing-job"])
        refusals = self.admit(lambda c: c["records"][ORACLE_RECORD].update(job="rust-gate"))
        self.assertEqual([r["code"] for r in refusals], ["missing-job"])
        refusals = self.admit(lambda c: c["records"][ORACLE_RECORD].update(job="quarantine"))
        self.assertEqual([r["code"] for r in refusals], ["gate-structure"])
        self.assertIn("outside rust-gate's needs", refusals[0]["reason"])
        for job in ("comment-policy", "lane-script", "rust-format"):
            with self.subTest(job=job):
                refusals = self.admit(lambda c, job=job: c["records"][ORACLE_RECORD].update(job=job))
                self.assertTrue(refusals)
                self.assertEqual({r["code"] for r in refusals}, {"gate-structure"})
                self.assertTrue(any("lacks an evidence upload" in r["reason"] for r in refusals))
                self.assertTrue(any("lacks a verify-receipts.py credit step" in r["reason"] for r in refusals))

    def test_missing_violation_text_is_refused(self):
        with_controls = next(i for i, r in enumerate(CATALOG["records"]) if r["controls"])
        refusals = self.admit(lambda c: c["records"][with_controls]["controls"][0].update(violation=""))
        self.assertEqual([r["code"] for r in refusals], ["missing-violation"])
        refusals = self.admit(lambda c: c["records"][with_controls]["controls"][0].update(violation="a message no control asserts"))
        self.assertEqual([r["code"] for r in refusals], ["missing-violation"])
        refusals = self.admit(lambda c: c["records"][with_controls]["controls"][0].update(violation=None))
        self.assertEqual([r["code"] for r in refusals], ["missing-violation"])

    def test_a_quint_control_binds_to_the_property_its_case_checks(self):
        self.assertEqual(verify.control_text("mutant-reuse-epoch", "quint"), "violation distinctEpochs")
        record = next(i for i, r in enumerate(CATALOG["records"]) if r["id"] == "q1-handshake-identity-safety")

        for violation in ("violation agreement", "violation"):
            with self.subTest(violation=violation):
                def mislabel(catalog, violation=violation):
                    catalog["records"][record]["controls"][0] = {"test": "mutant-reuse-epoch", "violation": violation}

                refusals = self.admit(mislabel)
                self.assertEqual([r["code"] for r in refusals], ["missing-violation"])
                self.assertIn("mutant-reuse-epoch", refusals[0]["reason"])

    def test_a_quint_runner_that_fails_to_load_is_a_crash_with_a_report(self):
        """A Quint control's text comes from the runner's cases, so a runner the judge cannot load leaves admission
        without a verdict: `control_text` raises `Crash`, and `admit` reports the crash under its own code. The control
        is a declared case no record cites, so its text is read from the runner and from no earlier read. A pass that
        loaded the committed runner first keeps none of its cases once it ends, whether it returns or crashes."""
        quint = {**CATALOG, "records": [r for r in CATALOG["records"] if r["job"] == "quint" and r["controls"]]}
        verify.admit(quint, INVENTORY, JOBS)
        self.assertIsNone(verify.PASS_CASES)
        judge = verify.load_script("judge_quint", verify.CHECKER_JUDGES["quint"])
        cited = {control["test"] for record in CATALOG["records"] for control in record["controls"]}
        uncited = next(name for name in read_json(verify.CHECKER_JOBS["quint"])["tests"] if name not in cited)
        record = next(i for i, r in enumerate(CATALOG["records"]) if r["id"] == "q1-handshake-identity-safety")
        catalog = copy.deepcopy(CATALOG)
        catalog["records"][record]["controls"][0] = {"test": uncited, "violation": "violation"}
        models = self.dir / "quint"
        models.mkdir()

        def load_script(name, path, load_script=verify.load_script):
            return judge if name == "judge_quint" else load_script(name, path)

        with mock.patch.object(judge, "MODELS", models), mock.patch.object(verify, "load_script", load_script), \
                mock.patch.dict(sys.modules):
            for error in ("FileNotFoundError('no family module')", "ValueError('no such action')",
                          "KeyError('no such mutant')"):
                (models / "check.py").write_text(f"raise {error}\n")
                with self.subTest(error=error), self.assertRaisesRegex(
                        verify.Crash, rf"check\.py fails to load: {re.escape(error)}"):
                    verify.control_text(uncited, "quint")
            code, report = self.main_with_catalog(catalog, "admit")
        self.assertIsNone(verify.PASS_CASES)
        self.assertEqual((code, report["code"], report["credited"]), (verify.CRASHED, verify.CRASHED, False), report)
        self.assertIn("check.py fails to load: KeyError('no such mutant')", report["crash"])

    def test_a_tlc_runner_that_fails_to_load_is_a_crash_with_a_report(self):
        """A TLC control's text comes from the runner's cases, so a runner the judge cannot load leaves admission
        without a verdict: `control_text` raises `Crash`, and `admit` reports the crash under its own code. The control
        is a declared case no record cites, so its text is read from the runner and from no earlier read. A pass that
        loaded the committed runner first keeps none of its cases once it ends, whether it returns or crashes."""
        tlc = {**CATALOG, "records": [r for r in CATALOG["records"] if r["job"] == "tlc" and r["controls"]]}
        verify.admit(tlc, INVENTORY, JOBS)
        self.assertIsNone(verify.PASS_CASES)
        judge = verify.load_script("judge_tlc", verify.CHECKER_JUDGES["tlc"])
        cited = {control["test"] for record in CATALOG["records"] for control in record["controls"]}
        record = next(i for i, r in enumerate(CATALOG["records"]) if r["job"] == "tlc")
        profile = read_json(verify.CHECKER_JOBS["tlc"])["profiles"][CATALOG["records"][record]["module"]]
        uncited = next(name for name in profile if name not in cited)
        catalog = copy.deepcopy(CATALOG)
        catalog["records"][record]["controls"][0] = {"test": uncited, "violation": "violation"}
        models = self.dir / "tla"
        models.mkdir()

        def load_script(name, path, load_script=verify.load_script):
            return judge if name == "judge_tlc" else load_script(name, path)

        with mock.patch.object(judge, "MODELS", models), mock.patch.object(verify, "load_script", load_script), \
                mock.patch.dict(sys.modules):
            for error in ("NameError('no such name')", "ImportError('no such module')", "RuntimeError('no runner')"):
                (models / "check.py").write_text(f"raise {error}\n")
                with self.subTest(error=error), self.assertRaisesRegex(
                        verify.Crash, rf"check\.py fails to load: {re.escape(error)}"):
                    verify.control_text(uncited, "tlc")
            code, report = self.main_with_catalog(catalog, "admit")
        self.assertIsNone(verify.PASS_CASES)
        self.assertEqual((code, report["code"], report["credited"]), (verify.CRASHED, verify.CRASHED, False), report)
        self.assertIn("check.py fails to load: RuntimeError('no runner')", report["crash"])

    def test_a_judge_refusal_of_cases_or_inputs_is_a_crash(self):
        """`credit` reads each profiled judge's cases and each checker judge's inputs, and `aggregate` reads the GenMC
        profile's cases for its lane domains. A judge that refuses them, as a TLC registry the runner's cases contradict,
        a failed `git ls-files` or a GenMC declaration without the event's profile does, raises `Crash`, which `main`
        reports as a JSON crash report, where the judge's own `Refusal` would leave `main` uncaught."""
        for job, name, read in (("tlc", "profile_cases", lambda: verify.credited_modules("tlc", "pr")),
                                ("genmc", "profile_cases", lambda: verify.credited_modules("genmc", "pr")),
                                ("genmc", "profile_cases", lambda: verify.lane_domains("schedule", INVENTORY)),
                                ("kani", "declaration", lambda: verify.credited_modules("kani", "pr")),
                                ("tlc", "model_files", lambda: verify.checker_inputs("tlc")),
                                ("quint", "model_files", lambda: verify.checker_inputs("quint")),
                                ("kani", "committed", lambda: verify.checker_inputs("kani")),
                                ("verus", "committed", lambda: verify.checker_inputs("verus")),
                                ("genmc", "declared_sources", lambda: verify.checker_inputs("genmc"))):
            judge = verify.load_script(f"judge_{job}", verify.CHECKER_JUDGES[job])

            def refuse(*_, judge=judge):
                raise judge.Refusal(judge.TOOL_FAILURE, "the judge refuses its inputs")

            def load_script(module, path, judge=judge, job=job, load_script=verify.load_script):
                return judge if module == f"judge_{job}" else load_script(module, path)

            with self.subTest(job=job, name=name), mock.patch.object(judge, name, refuse), \
                    mock.patch.object(verify, "load_script", load_script), mock.patch.dict(sys.modules), \
                    self.assertRaisesRegex(verify.Crash, "the judge refuses its inputs"):
                read()

    def test_violation_text_binds_to_the_named_control_not_its_module(self):
        control = "storage::lookup_model::negative_control_releasing_the_anchor_at_removal_fails"
        self.assertIn("witness violated", verify.source_of(control))
        text = verify.control_text(control)
        self.assertIn('should_panic(expected = "protection violated")', text)
        self.assertNotIn("witness violated", text)
        lookup = next(i for i, r in enumerate(CATALOG["records"]) if r.get("module") == "lookup_model")

        def mislabel(catalog):
            catalog["records"][lookup]["controls"] = [{"test": control, "violation": "witness violated"}]

        refusals = self.admit(mislabel)
        self.assertEqual([r["code"] for r in refusals], ["missing-violation"])
        self.assertIn(control, refusals[0]["reason"])
        body_control = "oracle::history_tests::a_golden_with_zero_activations_of_its_declared_obligation_fails"
        self.assertIn("!verdict.satisfies", verify.control_text(body_control))
        self.assertEqual(verify.control_text("storage::lookup_model::no_such_fn"), "")

    def test_a_missing_independent_reference_is_refused(self):
        refusals = self.admit(lambda c: c["records"][ORACLE_RECORD].update(reference=" "))
        self.assertEqual([r["code"] for r in refusals], ["missing-reference"])
        refusals = self.admit(lambda c: c["records"][ORACLE_RECORD].pop("reference"))
        self.assertEqual([r["code"] for r in refusals], ["malformed-record"])

    def test_shape_duplicate_and_baseline_refusals(self):
        refusals = self.admit(lambda c: c["records"].append(copy.deepcopy(c["records"][ORACLE_RECORD])))
        self.assertEqual([r["code"] for r in refusals], ["duplicate-record"])
        refusals = self.admit(lambda c: c.update(baseline="8677e862"))
        self.assertEqual([r["code"] for r in refusals], ["baseline-mismatch"])
        refusals = self.admit(lambda c: c["records"][1].update(tests=[], controls=[]))
        self.assertEqual([r["code"] for r in refusals], ["malformed-record"])
        # A malformed field reaches admission through the inventory declared from the same catalog.
        committed = json.loads(select.read(select.INVENTORY))
        registry = select.load_registry(select.REGISTRY, committed["baseline"])
        for field, value in (("tests", None), ("tests", 7), ("controls", None), ("controls", [{"violation": "x"}])):
            malformed = copy.deepcopy(CATALOG)
            malformed["records"][1][field] = value
            refusals = verify.admit(malformed, select.declare(committed, registry, malformed), JOBS)
            self.assertEqual([r["code"] for r in refusals], ["malformed-record"], (field, value))
        refusals = self.admit(lambda c: c["records"].append("not a record"))
        self.assertEqual([r["code"] for r in refusals], ["malformed-record"])
        refusals = self.admit(lambda c: c["records"][ORACLE_RECORD].pop("job"))
        self.assertEqual([r["code"] for r in refusals], ["malformed-record"])
        refusals = self.admit(lambda c: c["records"][ORACLE_RECORD].update(job=["workspace"]))
        self.assertEqual([r["code"] for r in refusals], ["malformed-record"])
        jobless = copy.deepcopy(CATALOG)
        jobless["records"][ORACLE_RECORD].pop("job")
        code, report = self.credit_with_catalog(jobless, self.workspace_evidence(), "--job", "workspace")
        self.assertEqual((code, self.codes(report)), (1, ["malformed-record"]), report)

    def test_the_gate_needs_every_required_job_with_strict_unconditional_uploads(self):
        self.assertEqual(
            JOBS["rust-gate"]["needs"],
            ["comment-policy", "lane-script", "rust-format", "preflight", "workspace", "rc11", "barriers", "campaigns", "search",
             "fuzz-smoke", "long-run", "search-nightly", "verus", "loom", "miri", "sweep", "genmc", "kani", "tlc", "quint", "fuzz", "asan", "qemu",
             "isa-x86-64", "isa-aarch64", "tag-compare-x86-64", "tag-compare-aarch64"],
        )
        for job in ("workspace", "campaigns", "search", "fuzz-smoke", "long-run", "search-nightly", "loom", "fuzz"):
            self.assertTrue(JOBS[job]["upload"], job)
            self.assertTrue(JOBS[job]["credit"], job)
            self.assertGreaterEqual(JOBS[job]["timeout"], JOBS[job]["budget"] + verify.MARGIN_MINUTES, job)
            steps = JOBS[job]["steps"]
            credit = steps.index(next(s for s in steps if s["credit"]))
            self.assertTrue(steps[credit]["always"], f"{job} needs an unconditional credit step")
            self.assertTrue(any(s["upload"] for s in steps[credit + 1:]), f"{job} must upload after the credit step")
        self.assertRegex(WORKFLOW, r"verify-receipts\.py credit --job workspace")
        self.assertRegex(WORKFLOW, r"verify-receipts\.py credit --job loom\s+--module")
        self.assertRegex(WORKFLOW, r"verify-receipts\.py credit --job fuzz")
        self.assertRegex(WORKFLOW, r"verify-receipts\.py credit --job long-run --evidence evidence")
        self.assertIn("python3 scripts/verify-receipts.py admit", WORKFLOW)
        self.assertIn("python3 scripts/run-receipt-selftests.py", WORKFLOW)
        self.assertIn("python3 scripts/test-run-receipt-selftests.py", WORKFLOW)
        self.assertIn("      - name: Script self-checks\n", WORKFLOW)
        job = re.split(r"(?m)^  (?=\S)", WORKFLOW.split("\n  comment-policy:\n", 1)[-1], maxsplit=1)[0]
        self_checks = job.split("      - name: Script self-checks\n", 1)[-1].split("      - name: ", 1)[0]
        self.assertNotRegex(self_checks, r"(?m)^ {8}(?:if|shell):")
        self.assertNotIn("continue-on-error", job)
        self.assertIn("        run: |\n", self_checks)
        for command in ("python3 scripts/test-weaken-orderings.py", "python3 scripts/weaken-orderings.py check"):
            self.assertIn(f"\n          {command}\n", self_checks.split("        run: |\n", 1)[-1])
        self.assertIn("python3 scripts/test-hardware-lane.py --ci", WORKFLOW)
        self.assertIn("fetch-depth: 0", WORKFLOW.split("  lane-script:")[0])

    def test_a_job_outside_the_gate_or_without_a_strict_upload_is_refused(self):
        jobs = copy.deepcopy(JOBS)
        jobs["rust-gate"]["needs"].remove("fuzz")
        refusals = self.admit(lambda c: None, jobs=jobs)
        self.assertEqual({r["code"] for r in refusals}, {"gate-structure"})
        self.assertTrue(all(r["record"] in {x["id"] for x in CATALOG["records"] if x["job"] == "fuzz"} for r in refusals))
        for broken in (
            WORKFLOW.replace("          if-no-files-found: error\n", ""),
            re.sub(r"      - name: Evidence\n        if: always\(\)\n", "      - name: Evidence\n", WORKFLOW),
            re.sub(r"      - name: Obligation receipt and credit\n        if: always\(\)\n", "      - name: Obligation receipt and credit\n", WORKFLOW),
            WORKFLOW.replace("verify-receipts.py credit --job fuzz", "verify-receipts.py receipt --job fuzz"),
        ):
            refusals = self.admit(lambda c: None, jobs=verify.workflow_jobs(broken))
            self.assertIn("gate-structure", {r["code"] for r in refusals}, broken[:40])

    def test_a_qualified_job_without_its_credit_step_or_absent_from_the_workflow_is_refused(self):
        jobs = copy.deepcopy(JOBS)
        jobs["asan"].update(credit=False, upload=False, timeout=1)
        refusals = self.admit(lambda c: None, jobs=jobs)
        records = [r["id"] for r in CATALOG["records"] if r["job"] == "asan"]
        self.assertEqual({(r["code"], r["record"]) for r in refusals},
                         {("gate-structure", "asan"), *(("gate-structure", record) for record in records)})
        reasons = " ".join(r["reason"] for r in refusals)
        for gap in ("needs timeout-minutes at least", "lacks an evidence upload", "lacks a verify-receipts.py credit step"):
            self.assertIn(gap, reasons)
        jobs = copy.deepcopy(JOBS)
        del jobs["asan"]
        refusals = self.admit(lambda c: None, jobs=jobs)
        self.assertEqual(sorted((r["code"], r["record"]) for r in refusals),
                         sorted([("missing-job", "asan"), *(("missing-job", record) for record in records)]))

    def test_the_timeout_refusal_follows_the_step_budget_not_the_committed_value(self):
        floor = JOBS["workspace"]["budget"] + verify.MARGIN_MINUTES
        for workflow in (WORKFLOW, with_timeout(WORKFLOW, "workspace", floor + 10)):
            self.assertEqual(self.admit(lambda c: None, jobs=verify.workflow_jobs(workflow)), [])
            broken = with_timeout(workflow, "workspace", floor - 1)
            refusals = self.admit(lambda c: None, jobs=verify.workflow_jobs(broken))
            self.assertEqual({r["code"] for r in refusals}, {"gate-structure"})
            self.assertTrue(all(f"at least {floor}" in r["reason"] for r in refusals), refusals)

    def test_a_completed_positive_receipt_credits_every_workspace_record(self):
        evidence = self.workspace_evidence()
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(set(report["obligations"]), {r["id"] for r in CATALOG["records"] if r["job"] == "workspace"})
        self.assertEqual(json.loads((evidence / "credit.json").read_text())["refusals"], [])
        receipt = self.receipt_of(evidence)
        self.assertEqual(receipt["revision"], REVISION)
        self.assertEqual(receipt["completion"], "completed")
        self.assertEqual(receipt["executions"], len(receipt["executed"]))
        self.assertLessEqual({name for target in WORKSPACE_TARGETS for name in module_witnesses(target)}, set(receipt["executed"]))
        self.assertLessEqual({"list.txt", "run.txt", "report.json", "scripts/test-inventory.json", "verification/obligations.json"}, set(receipt["inputs"]))
        self.assertEqual(receipt["tool"], {"name": "cargo test", "provenance": ["- rustc 1.99.0 (b940084d7 2026-09-28)"]})
        self.assertEqual(receipt["replay"], "bash scripts/rust-lane.sh workspace")
        self.assertEqual(receipt["bounds"]["exit"], 0)
        self.assertIn("GITHUB_RUN_ID", receipt["ci"])

    def test_a_completed_loom_receipt_credits_its_module(self):
        evidence = self.loom_evidence("credit_model")
        code, report = self.run_script("credit", "--job", "loom", "--module", "credit_model", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(report["obligations"], [r["id"] for r in CATALOG["records"]
                                                 if r["job"] == "loom" and r.get("module") == "credit_model"])
        self.assertIn("credit-fences-conserve-and-flag-credits", report["obligations"])
        receipt = self.receipt_of(evidence)
        self.assertIn("release profile: debug assertions disabled", receipt["assumptions"])
        self.assertEqual(receipt["executions"], len(INVENTORY["loom"]["credit_model"]["tests"]))
        code, report = self.run_script("credit", "--job", "loom", "--module", "grace_model", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 1, report)
        self.assertIn("missing-result", self.codes(report))

    SPDK_HEADER = "     Running unittests src/lib.rs (/tmp/asan-target/x86_64-unknown-linux-gnu/debug/deps/spdk_sys-b25a6d8b23b3044e)"
    ASAN_HEADER = "     Running unittests src/lib.rs (/tmp/asan-target/x86_64-unknown-linux-gnu/debug/deps/kestrike-9182b89a273caa7d)"
    ASAN_NET_HEADER = "     Running src/net_unit.rs (/tmp/asan-target/x86_64-unknown-linux-gnu/debug/deps/net_unit-64f1c9a2e07b35d8)"
    ASAN_FAILOVER_HEADER = ("     Running src/failover_unit.rs "
                            "(/tmp/asan-target/x86_64-unknown-linux-gnu/debug/deps/failover_unit-3c5d7e9f1a2b4c6d)")
    ENVELOPE = {
        "domain": "asan", "attempt": "1", "run": "7", "target": "x86_64-unknown-linux-gnu",
        "rustflags": "-Zsanitizer=address -Cforce-frame-pointers=yes", "sanitizer": "address",
        "install": "crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-native-asan",
        "generated": "crates/spdk-sys/src/generated/outputs/cebb931293040bd0",
        "header_digest": "1" * 64, "generator_digest": "2" * 64, "generator": "bindgen 0.73.2, clang version 15.0.7, rustfmt 1.10.0-stable",
        "native": {"compilers": "GCC: (GNU) 11.5.0", "configure": "3" * 64, "archives": "4" * 64, "lineage": "unrecorded"},
        "runtime": {"archive": "/toolchain/lib/librustc-nightly_rt.asan.a", "sha256": "5" * 64, "rustc": "rustc 1.99.0-nightly", "llvm": "22.1.8"},
        "deadlines": {"build_minutes": 15, "run_minutes": 20, "build_factor": 4, "run_factor": 10},
        "measured": {"domain": "asan", "date": "2026-10-16", "host": "stub", "build_seconds": 175, "run_seconds": 61,
                     "build_peak_rss_mib": 3468, "peak_rss_mib": 8815, "cpus": 4, "memory_mib": 12288},
    }

    def asan_evidence(self, name="asan", envelope=ENVELOPE, controls=None, modules=None, chain_tests=None, **kwargs):
        """The ASan lane's evidence: the `spdk_sys` target with its shim controls, the `kestrike` target with
        a witness of each required module and its declared ignores, and the `net_unit` and `failover_unit` targets,
        each with a witness of its required module and its declared ignores, plus the qualified envelope."""
        asan = INVENTORY["asan"]
        controls = list(asan["required"]["spdk_sys"]["tests"]) if controls is None else list(controls)
        witnesses = [f"{module}::a_sanitized_witness" for module in (asan["required"]["kestrike"]["modules"] if modules is None else modules)]
        witnesses += list(asan["required"]["kestrike"]["tests"] if chain_tests is None else chain_tests)
        ignored = asan["ignored"]["kestrike"]
        cache = (self.ASAN_HEADER, witnesses + UNRELATED_ASAN, ignored)
        net, failover = ((header, [f"{module}::a_sanitized_witness" for module in asan["required"][target]["modules"]],
                          asan["ignored"][target])
                         for header, target in ((self.ASAN_NET_HEADER, "net_unit"), (self.ASAN_FAILOVER_HEADER, "failover_unit")))
        evidence = self.evidence(name, controls + ["registry_tests::a_registry_probe"], [], header=self.SPDK_HEADER,
                                 cfg_args=("--cfg", "asan"), more_targets=(cache, net, failover), **kwargs)
        if envelope is not None:
            (evidence / "qualified.json").write_text(json.dumps(envelope))
        return evidence

    def test_a_completed_asan_receipt_credits_the_qualified_domain(self):
        evidence = self.asan_evidence()
        code, report = self.run_script("credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION,
                                       env={**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"})
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(report["obligations"], [r["id"] for r in CATALOG["records"] if r["job"] == "asan"],
                         "the qualified domain credits its records")
        receipt = self.receipt_of(evidence)
        self.assertEqual((receipt["completion"], receipt["selection"]["cfg"], receipt["lane"]), ("completed", "asan", "asan"))
        self.assertEqual(receipt["qualified"], self.ENVELOPE)
        self.assertIn("qualified.json", receipt["inputs"])
        self.assertEqual(receipt["tool"]["name"], "cargo test -Zbuild-std -Zsanitizer=address")
        native = 1 + len(INVENTORY["asan"]["required"]["kestrike"]["tests"])
        self.assertEqual(receipt["bounds"]["targets"]["kestrike"]["witnesses"]["executed_modules"],
                         {"bind": 1, "index": 1, "native": native})
        self.assertEqual(receipt["bounds"]["targets"]["net_unit"]["witnesses"]["executed_modules"], {"net": 1})
        self.assertEqual(receipt["bounds"]["targets"]["failover_unit"]["witnesses"]["executed_modules"], {"failover": 1})
        self.assertEqual(receipt["replay"], "bash scripts/rust-lane.sh asan")
        self.assertTrue(any("leak detection is off" in line for line in receipt["assumptions"]))

    def test_each_native_chain_judge_binds_qualified_receipt_credit_to_its_own_result(self):
        required = INVENTORY["asan"]["required"]["kestrike"]["tests"]
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        for at, test in enumerate(required):
            for fault, kwargs in (
                ("missing", {"chain_tests": [name for name in required if name != test]}),
                ("failed", {"failed": [test], "exit_code": 101}),
            ):
                with self.subTest(test=test, fault=fault):
                    evidence = self.asan_evidence(name=f"asan-chain-{at}-{fault}", **kwargs)
                    code, report = self.run_script("credit", "--job", "asan", "--evidence", str(evidence),
                                                   "--revision", REVISION, env=env)
                    self.assertEqual(code, 1, report)
                    self.assertFalse(report["credited"])
                    self.assertTrue(any(test in refusal["reason"] for refusal in report["refusals"]), report)
                    self.assertEqual(report["obligations"], [r["id"] for r in CATALOG["records"] if r["job"] == "asan"])

    def test_an_asan_receipt_short_of_its_qualification_is_refused(self):
        cases = {
            "no envelope": (dict(envelope=None), "unqualified", "no qualified envelope"),
            "wrong domain": (dict(envelope={**self.ENVELOPE, "domain": "qemu"}), "unqualified", "names domain 'qemu'"),
            "missing attempt": (dict(envelope={**self.ENVELOPE, "attempt": ""}), "unqualified", "names no run attempt"),
            "another attempt": (dict(envelope={**self.ENVELOPE, "attempt": "2"}), "unqualified", "names attempt '2', the run is attempt '1'"),
            "missing run": (dict(envelope={**self.ENVELOPE, "run": ""}), "unqualified", "names no run"),
            "another run": (dict(envelope={**self.ENVELOPE, "run": "6"}), "unqualified", "names run '6', the receipt is of run '7'"),
            "unsanitized": (dict(envelope={**self.ENVELOPE, "sanitizer": "none"}), "unqualified", "sanitizer 'none'"),
            "missing digest": (dict(envelope={k: v for k, v in self.ENVELOPE.items() if k != "header_digest"}), "unqualified", "lacks ['header_digest']"),
            "missing runtime": (dict(envelope={**self.ENVELOPE, "runtime": None}), "unqualified", "lacks ['runtime']"),
            "runtime without digest": (dict(envelope={**self.ENVELOPE, "runtime": {**self.ENVELOPE["runtime"], "sha256": ""}}), "unqualified", "runtime lacks ['sha256']"),
            "foreign measurement": (dict(envelope={**self.ENVELOPE, "measured": {**self.ENVELOPE["measured"], "domain": "qemu"}}), "unqualified", "measurement is of domain 'qemu'"),
            "short deadline": (dict(envelope={**self.ENVELOPE, "deadlines": {**self.ENVELOPE["deadlines"], "run_minutes": 5}}), "unqualified", "run deadline 5m is below 10 times the measured 61 s"),
            "peak over memory": (dict(envelope={**self.ENVELOPE, "measured": {**self.ENVELOPE["measured"], "peak_rss_mib": 20000}}), "unqualified", "exceeds the measured memory"),
            "missing control": (dict(controls=INVENTORY["asan"]["required"]["spdk_sys"]["tests"][:1]), "selection-refused", "omits required controls"),
            "failed control": (dict(failed=INVENTORY["asan"]["required"]["spdk_sys"]["tests"][:1], exit_code=101), "missing-result", "has no ok outcome"),
            "unattributed module": (dict(modules=["bind", "native"]), "selection-refused", "lists no runnable test of required modules ['index']"),
        }
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        for name, (kwargs, code, reason) in cases.items():
            with self.subTest(case=name):
                evidence = self.asan_evidence(name=f"asan-{name.replace(' ', '-')}", **kwargs)
                result, report = self.run_script("credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION, env=env)
                self.assertEqual(result, 1, report)
                self.assertIn(code, self.codes(report))
                self.assertTrue(any(reason in r["reason"] for r in report["refusals"] if r["code"] == code), report)
        with self.subTest(case="stale revision"):
            evidence = self.asan_evidence(name="asan-stale")
            result, report = self.credit(evidence, "asan", revision="f" * 40)
            self.assertEqual((result, "unbound-revision" in self.codes(report)), (1, True), report)

    def test_a_qualified_envelope_with_a_per_module_attribution_of_zero_is_refused_at_credit(self):
        evidence = self.asan_evidence()
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        code, report = self.run_script("receipt", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION, env=env)
        self.assertEqual(code, 0, report)
        receipt = self.receipt_of(evidence)
        receipt["bounds"]["targets"]["kestrike"]["witnesses"]["executed_modules"]["index"] = 0
        judged = evidence / "judged.json"
        judged.write_text(json.dumps(receipt))
        code, report = self.run_script("credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION, "--receipt", str(judged), env=env)
        self.assertEqual(code, 1, report)
        self.assertEqual(self.codes(report), ["unbound-input", "unqualified"])
        gaps = verify.qualification_gaps("asan", receipt, INVENTORY)
        self.assertEqual(gaps, [("unqualified", "kestrike attributes no executed test to the required modules ['index']")])

    def test_an_import_that_copies_an_envelope_member_in_another_type_is_refused(self):
        """Direct credit refuses an envelope whose attempt is the number `1.0`: its text is not the run's `1`. An
        imported receipt that copies the envelope with the attempt as `1` equals the derived receipt under `==` and
        would pass the attempt check, so it would credit what direct credit refuses. It is not the derived receipt:
        the import is `unbound-input` and credits nothing."""
        evidence = self.asan_evidence(name="asan-typed", envelope={**self.ENVELOPE, "attempt": 1.0})
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        argv = ("credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION)
        code, report = self.run_script(*argv, env=env)
        self.assertEqual((code, self.codes(report)), (1, ["unqualified"]), report)
        receipt = self.receipt_of(evidence)
        self.assertIs(type(receipt["qualified"]["attempt"]), float)
        receipt["qualified"]["attempt"] = 1
        judged = evidence / "judged.json"
        judged.write_text(json.dumps(receipt))
        code, report = self.run_script(*argv, "--receipt", str(judged), env=env)
        self.assertEqual((code, self.codes(report), report["credited"]), (1, ["unbound-input"], False), report)

    def test_an_envelope_the_producer_would_refuse_is_unqualified_at_credit(self):
        evidence = self.asan_evidence(name="asan-weakened")
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        code, report = self.run_script("receipt", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION, env=env)
        self.assertEqual(code, 0, report)
        receipt = self.receipt_of(evidence)
        self.assertEqual(verify.qualification_gaps("asan", receipt, INVENTORY), [])
        measured, deadlines = self.ENVELOPE["measured"], self.ENVELOPE["deadlines"]
        cases = {
            "measurement not a record": ({"measured": "x"}, "the measurement is not a record"),
            "deadlines not a record": ({"deadlines": "y"}, "the deadlines are not a record"),
            "weakened factor": ({"deadlines": {**deadlines, "build_factor": 1, "build_minutes": 3}}, "the build factor 1 is not the lane's factor 4"),
            "zero figure": ({"measured": {**measured, "build_seconds": 0}}, "the measurement records build_seconds as 0; a positive number is required"),
            "boolean peak": ({"measured": {**measured, "peak_rss_mib": True}}, "the measurement records peak_rss_mib as True; a positive number is required"),
            "infinite figure": ({"measured": {**measured, "build_seconds": float("inf")}},
                                "the measurement records build_seconds as inf; a figure below 9007199254740992 is required"),
            "float figure whose deadline overflows": ({"measured": {**measured, "build_seconds": 1e308}},
                "the measurement records build_seconds as 1e+308; a figure below 9007199254740992 is required"),
            "integer figure no float holds": ({"measured": {**measured, "run_seconds": 10 ** 400}},
                f"the measurement records run_seconds as 1{'0' * 400}; a figure below 9007199254740992 is required"),
            "build peak over memory": ({"measured": {**measured, "build_peak_rss_mib": 20000}}, "the measured build peak 20000 MiB exceeds the measured memory 12288 MiB"),
            "measurement without its build peak": ({"measured": {k: v for k, v in measured.items() if k != "build_peak_rss_mib"}}, "the measurement lacks ['build_peak_rss_mib']"),
            "measurement without its host": ({"measured": {k: v for k, v in measured.items() if k != "host"}}, "the measurement lacks ['host']"),
            "non-positive deadline": ({"deadlines": {**deadlines, "run_minutes": -1}}, "the run deadline -1m is no positive bound"),
            "native without digests": ({"native": {"compilers": "GCC"}}, "the envelope's native lacks ['configure', 'archives', 'lineage']"),
            "native not a record": ({"native": "GCC"}, "the envelope's native lacks ['compilers', 'configure', 'archives', 'lineage']"),
            "stale lineage": ({"native": {**self.ENVELOPE["native"], "lineage": "e" * 64}}, f"the envelope's lineage {'e' * 64} is "
                              f"not unrecorded, the identity of the committed {self.ENVELOPE['install']}; the record is stale"),
            "install of another checkout's directory outside installs": ({"install": "/srv/checkout/crates/spdk-sys/src/generated/x86_64-unknown-linux-gnu-native-asan"},
                "the envelope names install '/srv/checkout/crates/spdk-sys/src/generated/x86_64-unknown-linux-gnu-native-asan', no committed record "
                "under crates/spdk-sys/src/generated/installs"),
            "foreign install": ({"install": "/etc/passwd"}, "the envelope names install '/etc/passwd', no committed record "
                                "under crates/spdk-sys/src/generated/installs"),
        }
        for name, (change, reason) in cases.items():
            with self.subTest(case=name):
                gaps = verify.qualification_gaps("asan", {**receipt, "qualified": {**receipt["qualified"], **change}}, INVENTORY)
                self.assertIn(("unqualified", reason), gaps)
        with self.subTest(case="credit"):
            evidence = self.asan_evidence(name="asan-unrecorded", envelope={**self.ENVELOPE, "measured": "x", "deadlines": "y"})
            code, report = self.run_script("credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION, env=env)
            self.assertEqual(code, 1, report)
            self.assertEqual(self.codes(report), ["unqualified"], report)

    def test_a_lineage_bearing_record_credits_only_its_own_digest(self):
        """An envelope credits against the committed record's identity: its sha256 once the record carries the
        controlled build's lineage, so an `unrecorded` envelope is then stale."""
        # A copy of the committed record under a scratch root keeps the checkout untouched while the test
        # appends a lineage to it.
        install = self.dir / self.ENVELOPE["install"]
        install.parent.mkdir(parents=True)
        original = (ROOT / self.ENVELOPE["install"]).read_bytes()
        install.write_bytes(original)
        moved = self.dir.parent / f"{self.dir.name}-moved"
        (moved / self.ENVELOPE["install"]).parent.mkdir(parents=True)
        (moved / self.ENVELOPE["install"]).write_bytes(original)
        self.addCleanup(shutil.rmtree, moved)
        linked = self.dir.parent / f"{self.dir.name}-linked"
        (linked / "crates/spdk-sys/src/generated").mkdir(parents=True)
        (linked / "crates/spdk-sys/src/generated/installs").symlink_to(moved / "crates/spdk-sys/src/generated/installs")
        self.addCleanup(shutil.rmtree, linked)
        with mock.patch.object(verify, "ROOT", linked.resolve()):
            for spelling in (self.ENVELOPE["install"], str(linked.resolve() / self.ENVELOPE["install"])):
                with self.subTest(installs="a link to an outside directory", spelling=spelling):
                    self.assertEqual(len(verify.lineage_gaps({**self.ENVELOPE, "install": spelling})), 1,
                                     "a linked installs directory moves the record out of the checkout")
        with mock.patch.object(verify, "ROOT", self.dir.resolve()):
            self.assertEqual(verify.lineage_gaps(self.ENVELOPE), [])
            this_checkout = {**self.ENVELOPE, "install": str(self.dir / self.ENVELOPE["install"])}
            self.assertEqual(verify.lineage_gaps(this_checkout), [], "an absolute install path inside the judging checkout is read there")
            another_checkout = {**self.ENVELOPE, "install": f"/srv/another-checkout/{self.ENVELOPE['install']}"}
            self.assertEqual(verify.lineage_gaps(another_checkout),
                             [f"the envelope names install {another_checkout['install']!r}, no committed record under "
                              "crates/spdk-sys/src/generated/installs"], "another checkout's absolute install path names no record here")
            outside = self.dir.parent / f"{self.dir.name}-outside"
            outside.write_bytes(original)
            self.addCleanup(outside.unlink)
            (install.parent / "linked").symlink_to(outside)
            for spelling in (str(install.parent.relative_to(self.dir) / "linked"), str(install.parent / "linked")):
                with self.subTest(spelling=spelling):
                    self.assertEqual(len(verify.lineage_gaps({**self.ENVELOPE, "install": spelling})), 1,
                                     "a link under the installs to a file outside the checkout names no record")
            install.write_bytes(original + f"Source: SPDK a DPDK b\nArchive: {'a' * 64}  librte_eal.a\n".encode())
            digest = hashlib.sha256(install.read_bytes()).hexdigest()
            recorded = {**self.ENVELOPE, "native": {**self.ENVELOPE["native"], "lineage": digest}}
            self.assertEqual(verify.lineage_gaps(recorded), [])
            self.assertEqual(verify.lineage_gaps(self.ENVELOPE),
                             [f"the envelope's lineage unrecorded is not {digest}, the identity of the committed "
                              f"{self.ENVELOPE['install']}; the record is stale"])

    def test_an_unreadable_envelope_is_unqualified_and_the_receipt_is_written(self):
        evidence = self.asan_evidence(name="asan-unreadable", envelope=None)
        (evidence / "qualified.json").write_text("")
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        code, report = self.run_script("credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION, env=env)
        self.assertEqual(code, 1, report)
        self.assertEqual(self.codes(report), ["unqualified"], report)
        self.assertTrue(any("no readable qualified.json" in r["reason"] for r in report["refusals"]), report)
        self.assertIsNone(self.receipt_of(evidence)["qualified"])

    def test_a_catalog_record_naming_the_asan_lane_is_admitted_against_its_required_controls(self):
        control = INVENTORY["asan"]["required"]["spdk_sys"]["tests"][0]
        record = {"id": "a-sanitized-record", "property": "blotter issue 758 P-E-999", "transition": "x", "invariant": "y", "job": "asan",
                  "tests": [], "controls": [{"test": control, "violation": "heap-buffer-overflow"}], "reference": "z"}
        self.assertEqual(self.admit(lambda c: c["records"].append(record)), [])
        unknown = {**record, "controls": [{"test": "shim_tests::an_unlisted_control", "violation": "x"}]}
        refusals = self.admit(lambda c: c["records"].append(unknown))
        self.assertEqual([(r["code"], r["record"]) for r in refusals], [("nonexistent-test", "a-sanitized-record")])

    def test_an_asan_run_that_timed_out_was_skipped_or_executed_nothing_is_refused(self):
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        evidence = self.asan_evidence(name="asan-timeout", exit_code=143)
        code, report = self.run_script("credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION, env=env)
        self.assertEqual((code, "timeout" in self.codes(report)), (1, True), report)
        skipped = self.dir / "asan-skipped"
        skipped.mkdir()
        (skipped / "qualified.json").write_text(json.dumps(self.ENVELOPE))
        code, report = self.run_script("credit", "--job", "asan", "--evidence", str(skipped), "--revision", REVISION, env=env)
        self.assertEqual(code, 1, report)
        self.assertLessEqual({"skipped", "zero-executions", "missing-result"}, set(self.codes(report)))
        cancelled = self.asan_evidence(name="asan-cancelled", extra_output="##[error]The operation was canceled.\n")
        code, report = self.run_script("credit", "--job", "asan", "--evidence", str(cancelled), "--revision", REVISION, env=env)
        self.assertEqual((code, "timeout" in self.codes(report)), (1, True), report)
        empty = self.asan_evidence(name="asan-empty")
        (empty / "run.txt").write_text(f"{self.SPDK_HEADER}\n{summary(0, 0, 0)}\n{self.ASAN_HEADER}\n{summary(0, 0, 0)}\n"
                                       f"{self.ASAN_NET_HEADER}\n{summary(0, 0, 0)}\n")
        for stale in ("report.json", "selection.json"):
            (empty / stale).unlink()
        code, report = self.run_script("credit", "--job", "asan", "--evidence", str(empty), "--revision", REVISION, env=env)
        self.assertEqual(code, 1, report)
        self.assertIn("zero-executions", self.codes(report))

    GUEST_HEADER = "     Running unittests src/lib.rs (guest/kestrike-0123456789abcdef)"
    GUEST_TEST = INVENTORY["qemu"]["tests"][0]
    QEMU_ENVELOPE = {
        "domain": "qemu", "attempt": "1", "run": "7", "target": "x86_64-unknown-linux-gnu", "rustflags": "-Ctarget-cpu=x86-64-v2",
        "install": "crates/spdk-sys/src/generated/installs/x86_64-unknown-linux-gnu-x86-64-v2",
        "generated": "crates/spdk-sys/src/generated/outputs/cebb931293040bd0",
        "header_digest": "1" * 64, "generator_digest": "2" * 64, "generator": "bindgen 0.73.2, clang version 15.0.7, rustfmt 1.10.0-stable",
        "native": {"compilers": "GCC: (GNU) 11.5.0", "configure": "3" * 64, "archives": "4" * 64, "lineage": "unrecorded"},
        "artifact": {"target": "x86_64-unknown-linux-gnu", "rustflags": "-Ctarget-cpu=x86-64-v2", "generated": "x86_64-unknown-linux-gnu-x86-64-v2",
                     "header_digest": "1" * 64, "generator_digest": "2" * 64, "archives": "4" * 64, "install": "/opt/spdk-v25.05.1-x86-64-v2",
                     "source": "ahrav/kestrike#664 build 12"},
        "guest": {"cpus": 2, "memory_mib": 2048, "backing_mib": 64},
        "host": {"kernel": "6.12.0", "machine": "x86_64", "runner": "kestrike-heavy-1", "accel": "kvm"},
        "inputs": {"path": "/etc/kestrike/guest-inputs.env", "sha256": "6" * 64},
        "executable": {"path": "/cache/target/debug/deps/kestrike-0123abcd", "sha256": "8" * 64},
        "initrd": {"path": "evidence/guest-initrd.img", "sha256": "7" * 64},
        "deadlines": {"handshake_minutes": 5, "run_minutes": 15, "handshake_factor": 4, "run_factor": 10},
        "measured": {"domain": "qemu", "handshake_seconds": 40, "run_seconds": 30, "build_peak_rss_mib": 3500, "peak_rss_mib": 3000, "cpus": 4, "memory_mib": 12288,
                     "guest": {"cpus": 2, "memory_mib": 2048, "backing_mib": 64},
                     "host": {"machine": "x86_64", "runners": ["kestrike-heavy-1", "kestrike-heavy-2"], "accel": "kvm"}, "date": "2026-10-16"},
    }
    GUEST = {
        "test_id": GUEST_TEST, "outcome": "qualified pass", "exit": 0, "reason": None, "run_id": "7", "run_attempt": "1",
        "identity": {"volume": "vol-0123456789abcdef0", "instance": "i-0123456789abcdef0", "model": "QEMU NVMe Ctrl", "pci": "1b36:0010"},
        "inputs": {name: {"path": f"/var/lib/kestrike/guest/{name}", "sha256": "7" * 64} for name in ("qemu", "kernel", "initrd")},
        "qemu_version": "QEMU emulator version 9.2.0", "ready": "kernel=6.12.0 modules=vfio-pci,nvme iommu=intel",
        "reports": ["default refused", "controller 0000:00:04.0 model \"QEMU NVMe Ctrl\" pci 1b36:0010 namespace nvme0n1 group 3", "substituted file refused", "other block node refused", "holder refused", "claimed", "bound", "released", "namespace tools ready", *[f"namespace {case['id']} passed" for case in INVENTORY["qemu"]["namespace_cases"]]],
        "summary": ["running 1 test", "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.10s"],
        "argv": ["/usr/bin/qemu-system-x86_64", "-machine", "q35,accel=kvm,kernel-irqchip=split", "-device", "intel-iommu,intremap=on,caching-mode=on",
                 "-append", "console=ttyS0 intel_iommu=on iommu=nopt panic=-1"],
        "bounds": {"memory_mib": 2048, "cpus": 2, "backing_mib": 64, "handshake_seconds": 300, "deadline_seconds": 900, "accel": "kvm"},
        "backing": {"path": "/tmp/guest-binder-x/volume.raw", "bytes": 64 << 20}, "cleanup": {"backing_removed": True, "qemu_reaped": True},
        "guest_exit": 0, "qemu_exit": 0, "seconds": 95.1, "reports_overflow": False,
    }

    def qemu_evidence(self, name="qemu", envelope=QEMU_ENVELOPE, guest=GUEST, **kwargs):
        """The guest lane's evidence: the host listing of `kestrike` with its declared ignores, the guest console
        as the run of the one exact ID, the qualified envelope and the harness record."""
        ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        listed = [*UNRELATED_ASAN, *module_witnesses()]
        evidence = self.dir / name
        evidence.mkdir()
        (evidence / "list.txt").write_text(listing(listed + ignored, self.GUEST_HEADER))
        (evidence / "ignored.txt").write_text(listing(ignored, self.GUEST_HEADER))
        filtered = len(listed) + len(ignored) - 1
        exit_code = kwargs.get("exit_code", 0)
        # The console as libtest prints it under --nocapture: the case named before its reports, its outcome alone.
        padding = [f"padding {index}" for index in range(kwargs.get("padding", 0))]
        reports = "".join(f"guest-binder: {report}\n" for report in [*self.GUEST["reports"], *padding])
        run = kwargs.get("run", f"{self.GUEST_HEADER}\n[    0.000000] Linux version 6.12.0\nguest-binder: ready {self.GUEST['ready']}\nrunning 1 test\n"
                                f"test {self.GUEST_TEST} ... {reports}ok\n\n"
                                f"{summary(1, 0, 0, filtered)}\nguest-binder: exit 0\n")
        (evidence / "run.txt").write_text(run)
        (evidence / "exit.txt").write_text(f"{exit_code}\n")
        (evidence / "pins.txt").write_text("- rustc 1.99.0 (b940084d7 2026-09-28)\n- guest inputs /etc/kestrike/guest-inputs.env\n")
        common = ["--cfg", "qemu", "--list", str(evidence / "list.txt"), "--ignored", str(evidence / "ignored.txt")]
        with (evidence / "selection.json").open("w") as out:
            subprocess.run([sys.executable, str(SELECT), "listing", *common], stdout=out, stderr=subprocess.DEVNULL, check=False)
        with (evidence / "report.json").open("w") as out:
            subprocess.run([sys.executable, str(SELECT), "run", *common, "--output", str(evidence / "run.txt"), "--exit", str(exit_code)],
                           stdout=out, stderr=subprocess.DEVNULL, check=False)
        if envelope is not None:
            (evidence / "qualified.json").write_text(json.dumps(envelope))
        if guest is not None:
            (evidence / "guest.json").write_text(json.dumps(guest))
        return evidence

    def test_a_completed_qemu_receipt_credits_the_guest_domain(self):
        evidence = self.qemu_evidence()
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
        self.assertEqual((code, report["refusals"], report["obligations"]), (0, [], [record["id"] for record in CATALOG["records"] if record["job"] == "qemu"]), report)
        receipt = self.receipt_of(evidence)
        self.assertEqual((receipt["completion"], receipt["selection"]["cfg"], receipt["executions"], receipt["executed"]),
                         ("completed", "qemu", 1, [self.GUEST_TEST]))
        self.assertEqual((receipt["qualified"], receipt["guest"]), (self.QEMU_ENVELOPE, self.GUEST))
        self.assertLessEqual({"qualified.json", "guest.json", "run.txt"}, set(receipt["inputs"]))
        self.assertEqual((receipt["tool"]["name"], receipt["replay"]), ("scripts/guest-binder.py", "bash scripts/rust-lane.sh qemu"))
        other = self.qemu_evidence(name="qemu-second-registration",
                                   envelope={**self.QEMU_ENVELOPE, "host": {**self.QEMU_ENVELOPE["host"], "runner": "kestrike-heavy-2"}})
        code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(other), "--revision", REVISION, env=env)
        self.assertEqual((code, report["refusals"]), (0, []), report)

    def test_namespace_console_and_record_must_agree(self):
        evidence = self.qemu_evidence(name="namespace-console")
        run = evidence / "run.txt"
        run.write_text("\n".join(line for line in run.read_text().splitlines() if "guest-binder: namespace bind::" not in line))
        code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION,
                                       env={**os.environ, "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"})
        self.assertEqual(code, 1, report)
        self.assertTrue(any("guest console: the console's reports differ from the guest record" in refusal["reason"] for refusal in report["refusals"]))

    def test_the_guest_exit_and_summary_are_read_from_the_console(self):
        """The guest's exit and test summary credit only as the console prints them: a console whose exit report is
        not 0, is missing or repeated, or whose summary fails is refused whatever the guest record states, and so is
        a record whose exit differs from the console's."""
        env = {**os.environ, "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"}
        for name, edit, reason in (
            ("a nonzero exit", lambda text: text.replace("guest-binder: exit 0\n", "guest-binder: exit 3\n"), "reports exit 3"),
            ("no exit", lambda text: text.replace("guest-binder: exit 0\n", ""), "reports exit None"),
            ("two exits", lambda text: text + "guest-binder: exit 0\n", "reports exit None"),
            ("a failed summary", lambda text: text.replace("test result: ok. 1 passed", "test result: FAILED. 1 passed"), "summary"),
            ("no handshake", lambda text: text.replace(f"guest-binder: ready {self.GUEST['ready']}\n", ""), "handshake None"),
            ("other ready facts", lambda text: text.replace(f"guest-binder: ready {self.GUEST['ready']}", "guest-binder: ready kernel=6.12.0"),
             "handshake 'kernel=6.12.0'"),
            ("an exit split at a vertical tab", lambda text: text.replace("guest-binder: exit 0\n", "guest-binder: exit 0\vfoo\n"), "reports exit None"),
            ("an exit past the line bound", lambda text: text.replace("guest-binder: exit 0\n", "x" * ((64 << 10) - 16) + "guest-binder: exit 0\n"),
             "reports exit None"),
            ("a malformed exit", lambda text: text.replace("guest-binder: exit 0\n", "guest-binder: exit zero\n"), "reports exit None"),
            ("no summary", lambda text: text.replace(f"{summary(1, 0, 0, 0)[:30]}", "nothing here"), "summary"),
        ):
            with self.subTest(console=name):
                evidence = self.qemu_evidence(name=f"console-{name.replace(' ', '-')}")
                run = evidence / "run.txt"
                run.write_text(edit(run.read_text()))
                code, report = credit_in_process("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
                self.assertEqual(code, 1, report)
                self.assertTrue(any(refusal["code"] == "unqualified" and "guest console" in refusal["reason"] and reason in refusal["reason"]
                                    for refusal in report["refusals"]), report)
        for name, value in (("qemu-exit", 1), ("qemu-exit-false", False), ("qemu-exit-none", None)):
            with self.subTest(qemu_exit=value):
                evidence = self.qemu_evidence(name=name, guest={**self.GUEST, "qemu_exit": value})
                code, report = credit_in_process("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
                self.assertEqual(code, 1, report)
                self.assertTrue(any("QEMU exit" in r["reason"] for r in report["refusals"]), report)
        for name, value in (("record-exit", 1), ("record-exit-false", False), ("record-exit-float", 0.0)):
            with self.subTest(guest_exit=value):
                evidence = self.qemu_evidence(name=name, guest={**self.GUEST, "guest_exit": value})
                code, report = credit_in_process("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
                self.assertEqual(code, 1, report)
                self.assertIn("guest console: the guest record's exit differs from the console's", [r["reason"] for r in report["refusals"]])

    def test_a_console_that_lacks_a_recorded_binder_witness_refuses_the_receipt(self):
        """The record's reports credit only as the console prints them: with the console's `default refused`
        report replaced by another report and the record unchanged, the receipt is refused."""
        evidence = self.qemu_evidence(name="console-without-a-witness")
        run = evidence / "run.txt"
        console = run.read_text()
        self.assertIn("guest-binder: default refused\n", console)
        run.write_text(console.replace("guest-binder: default refused\n", "guest-binder: default admitted\n"))
        code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION,
                                       env={**os.environ, "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"})
        self.assertEqual((code, [(refusal["code"], refusal["reason"]) for refusal in report["refusals"]]),
                         (1, [("unqualified", "guest console: the console's reports differ from the guest record")]), report)

    def test_namespace_receipts_require_every_exact_result_once(self):
        reports = self.GUEST["reports"]
        member = next(report for report in reports if report.startswith("namespace bind::"))
        for name, changed in {
            "missing": [report for report in reports if report != member],
            "substituted": [report.replace(member, "namespace bind::network_tests::substituted passed") for report in reports],
            "duplicate": [*reports, member],
            "failed": [report.replace(member, member.replace(" passed", " failed")) for report in reports],
            "timeout": [report.replace(member, member.replace(" passed", " timed-out")) for report in reports],
            "tools": [report for report in reports if report != "namespace tools ready"],
        }.items():
            with self.subTest(name=name):
                evidence = self.qemu_evidence(name="namespace-" + name, guest={**self.GUEST, "reports": changed})
                code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION,
                                               env={**os.environ, "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"})
                self.assertEqual(code, 1, report)
                self.assertTrue(any("namespace witnesses differ" in refusal["reason"] for refusal in report["refusals"]))

    def test_a_console_past_the_report_bound_refuses_a_record_that_states_no_overflow(self):
        """The harness judges its witnesses over the reports its record keeps, the first `REPORT_BOUND`, so
        the verifier counts the console's reports itself: with exactly the bound the receipt credits, and with
        one report past it the receipt is refused although the record's `reports_overflow` is `False`."""
        bound = verify.load_script("guest_binder", ROOT / "scripts/guest-binder.py").REPORT_BOUND
        held = len(self.GUEST["reports"])
        env = {**os.environ, "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"}
        kept = {**self.GUEST, "reports": [*self.GUEST["reports"], *(f"padding {index}" for index in range(bound - held))]}
        self.assertEqual(len(kept["reports"]), bound)
        evidence = self.qemu_evidence(name="console-at-bound", padding=bound - held, guest=kept)
        code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        evidence = self.qemu_evidence(name="console-past-bound", padding=bound - held + 1, guest=kept)
        code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
        self.assertEqual(code, 1, report)
        self.assertEqual([(refusal["code"], refusal["reason"]) for refusal in report["refusals"]],
                         [("unqualified", f"guest console: the report count exceeded its bound of {bound}")], report)

    def test_a_console_log_at_its_bound_refuses_a_record_that_states_a_qualified_pass(self):
        """The harness logs at most `CONSOLE_BYTES` characters of the console, and the witness and report checks
        read that log. One character under the bound the receipt credits. At the bound the log can be cut, so
        the receipt is refused although its record states a qualified pass and no truncation."""
        bound = verify.load_script("guest_binder", ROOT / "scripts/guest-binder.py").CONSOLE_BYTES
        env = {**os.environ, "GITHUB_RUN_ID": "7", "GITHUB_RUN_ATTEMPT": "1"}
        for name, length, refusals in (
            ("log-under-bound", bound - 1, []),
            ("log-at-bound", bound, [("unqualified", f"guest console: the log reached its bound of {bound} characters")]),
        ):
            with self.subTest(name=name):
                evidence = self.qemu_evidence(name=name)
                run = evidence / "run.txt"
                header, console = run.read_text().split("\n", 1)
                console += "x" * (length - len(console) - 1) + "\n"
                self.assertEqual(len(console), length)
                run.write_text(f"{header}\n{console}")
                code, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
                self.assertEqual((code, [(refusal["code"], refusal["reason"]) for refusal in report["refusals"]]),
                                 (1 if refusals else 0, refusals), report)

    def test_a_qemu_receipt_short_of_its_guest_witnesses_or_artifact_is_refused(self):
        guest = self.GUEST
        cases = {
            "no guest record": (dict(guest=None), "unqualified", "no guest record"),
            "failed case": (dict(guest={**guest, "outcome": "case failed", "reason": "x"}), "unqualified", "ended 'case failed'"),
            "report overflow": (dict(guest={**guest, "reports_overflow": True}), "unqualified", "guest report count exceeded its bound"),
            "unstated report overflow": (dict(guest={k: v for k, v in guest.items() if k != "reports_overflow"}), "unqualified", "states no report overflow flag: None"),
            "report overflow stated as zero": (dict(guest={**guest, "reports_overflow": 0}), "unqualified", "states no report overflow flag: 0"),
            "truncated console": (dict(guest={**guest, "console_truncated": True}), "unqualified", "the guest console passed its log's bound"),
            "another attempt": (dict(guest={**guest, "run_attempt": "2"}), "unqualified", "names attempt '2'"),
            "another run": (dict(guest={**guest, "run_id": "6"}), "unqualified", "the guest record names run '6', the receipt is of run '7'"),
            "no run id": (dict(guest={k: v for k, v in guest.items() if k != "run_id"}), "unqualified", "the guest record names run None"),
            "missing release": (dict(guest={**guest, "reports": [r for r in guest["reports"] if r != "released"]}), "unqualified", "lack the ordered witnesses"),
            "missing block node refusal": (dict(guest={**guest, "reports": [r for r in guest["reports"] if r != "other block node refused"]}), "unqualified", "lack the ordered witnesses"),
            "reports out of order": (dict(guest={**guest, "reports": [r for r in guest["reports"] if r != "claimed"] + ["claimed"]}), "unqualified", "lack the ordered witnesses"),
            "no IOMMU group": (dict(guest={**guest, "reports": [r for r in guest["reports"] if not r.startswith("controller ")]}), "unqualified", "name no controller with its IOMMU group"),
            "no IOMMU settings": (dict(guest={**guest, "argv": ["/usr/bin/qemu-system-x86_64", "-machine", "q35"]}), "unqualified", "without the IOMMU settings"),
            "undigested input": (dict(guest={**guest, "inputs": {**guest["inputs"], "initrd": {"path": "/x"}}}), "unqualified", "inputs ['initrd'] carry no digest"),
            "backing left": (dict(guest={**guest, "cleanup": {"backing_removed": False, "qemu_reaped": True}}), "unqualified", "left behind"),
            "no identity": (dict(guest={**guest, "identity": {"volume": "v"}}), "unqualified", "identity lacks"),
            "missing artifact": (dict(envelope={k: v for k, v in self.QEMU_ENVELOPE.items() if k != "artifact"}), "unqualified", "lacks ['artifact']"),
            "artifact without digest": (dict(envelope={**self.QEMU_ENVELOPE, "artifact": {**self.QEMU_ENVELOPE["artifact"], "header_digest": ""}}), "unqualified", "artifact lacks ['header_digest']"),
            "wrong domain": (dict(envelope={**self.QEMU_ENVELOPE, "domain": "asan"}), "unqualified", "names domain 'asan'"),
            "short handshake": (dict(envelope={**self.QEMU_ENVELOPE, "deadlines": {**self.QEMU_ENVELOPE["deadlines"], "handshake_minutes": 1}}), "unqualified", "handshake deadline 1m is below 4 times"),
            "handshake dropped": (dict(envelope={**self.QEMU_ENVELOPE, "deadlines": {"run_minutes": 15, "run_factor": 10}}), "unqualified", "the handshake deadline Nonem is no positive bound"),
            "hollow host": (dict(envelope={**self.QEMU_ENVELOPE, "host": {**self.QEMU_ENVELOPE["host"], "accel": ""}}), "unqualified", "host lacks ['accel']"),
            "unmeasured runner": (dict(envelope={**self.QEMU_ENVELOPE, "host": {**self.QEMU_ENVELOPE["host"], "runner": "kestrike-heavy-3"}}), "unqualified", "taken on runners ['kestrike-heavy-1', 'kestrike-heavy-2'], this run is on 'kestrike-heavy-3'"),
            "unmeasured accelerator": (dict(envelope={**self.QEMU_ENVELOPE, "host": {**self.QEMU_ENVELOPE["host"], "accel": "tcg"}}), "unqualified", "taken under accelerator 'kvm', this run is under 'tcg'"),
            "single measured runner": (dict(envelope={**self.QEMU_ENVELOPE, "measured": {**self.QEMU_ENVELOPE["measured"], "host": {"machine": "x86_64", "runner": "kestrike-heavy-1", "accel": "kvm"}}}), "unqualified", "needs a record of its machine, its runner registrations and its accelerator"),
            "another initrd": (dict(guest={**guest, "inputs": {**guest["inputs"], "initrd": {"path": "/x", "sha256": "9" * 64}}}), "unqualified", "not the one the lane built"),
            "no executable": (dict(envelope={k: v for k, v in self.QEMU_ENVELOPE.items() if k != "executable"}), "unqualified", "lacks ['executable']"),
            "no modules fact": (dict(guest={**guest, "ready": "kernel=6.12.0 iommu=intel"}), "unqualified", "state no ['modules']"),
            "malformed identity": (dict(guest={**guest, "identity": ["volume"]}), "unqualified", "identity lacks"),
            "undigested inputs file": (dict(envelope={**self.QEMU_ENVELOPE, "inputs": {"path": "/x"}}), "unqualified", "inputs lacks ['sha256']"),
            "half IOMMU": (dict(guest={**guest, "argv": [w for w in guest["argv"] if "intel_iommu=on" not in w]}), "unqualified", "without the IOMMU settings"),
            "no ready": (dict(guest={**guest, "ready": None}), "unqualified", "state no ['kernel', 'modules', 'iommu']"),
            "no QEMU version": (dict(guest={**guest, "qemu_version": ""}), "unqualified", "lacks qemu_version"),
            "short bounds": (dict(guest={**guest, "bounds": {"memory_mib": 2048}}), "unqualified", "bounds lack"),
            "guest under another accelerator": (dict(guest={**guest, "bounds": {**guest["bounds"], "accel": "tcg"}}), "unqualified", "the guest ran under accelerator 'tcg', the envelope names 'kvm'"),
            "no backing bytes": (dict(guest={**guest, "backing": {"path": "/x"}}), "unqualified", "unrecorded or was left behind"),
            "no envelope": (dict(envelope=None), "unqualified", "no qualified envelope"),
            "cut run": (dict(run=f"{self.GUEST_HEADER}\nguest-binder: ready\nrunning 1 test\n", exit_code=124), "timeout", "produced no summary"),
            "cancelled": (dict(run=f"{self.GUEST_HEADER}\nguest-binder: ready\nrunning 1 test\n##[error]The operation was canceled.\n", exit_code=143), "timeout", "cancel or timeout marker"),
        }
        for key, value in (("cpus", 3), ("memory_mib", 4096), ("backing_mib", 128)):
            cases[f"unmeasured envelope {key}"] = (
                dict(envelope={**self.QEMU_ENVELOPE, "guest": {**self.QEMU_ENVELOPE["guest"], key: value}}),
                "unqualified", f"guest {key} {value} differs from measured")
            cases[f"unmeasured guest {key}"] = (
                dict(guest={**guest, "bounds": {**guest["bounds"], key: value}}),
                "unqualified", f"guest {key} {value} differs from measured")
        cases["missing measured guest resources"] = (
            dict(envelope={**self.QEMU_ENVELOPE, "measured": {k: v for k, v in self.QEMU_ENVELOPE["measured"].items() if k != "guest"}}),
            "unqualified", "positive integer guest")
        cases["missing envelope guest resources"] = (
            dict(envelope={k: v for k, v in self.QEMU_ENVELOPE.items() if k != "guest"}),
            "unqualified", "guest resources are missing")
        env = {**os.environ, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_RUN_ID": "7"}
        for name, (kwargs, code, reason) in cases.items():
            with self.subTest(case=name):
                evidence = self.qemu_evidence(name=f"qemu-{name.replace(' ', '-')}", **kwargs)
                result, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=env)
                self.assertEqual(result, 1, report)
                self.assertIn(code, self.codes(report))
                self.assertTrue(any(reason in r["reason"] for r in report["refusals"] if r["code"] == code), report)
        with self.subTest(case="stale revision"):
            evidence = self.qemu_evidence(name="qemu-stale")
            result, report = self.credit(evidence, "qemu", revision="f" * 40)
            self.assertEqual((result, "unbound-revision" in self.codes(report)), (1, True), report)
        for name, ci in (("local run", {}), ("no run id", {"GITHUB_RUN_ATTEMPT": "1"}), ("no attempt", {"GITHUB_RUN_ID": "7"})):
            with self.subTest(case=name):
                evidence = self.qemu_evidence(name=f"qemu-ci-{name.replace(' ', '-')}")
                local = {**{k: v for k, v in os.environ.items() if not k.startswith("GITHUB_")}, **ci}
                result, report = self.run_script("credit", "--job", "qemu", "--evidence", str(evidence), "--revision", REVISION, env=local)
                self.assertEqual(result, 1, report)
                self.assertTrue(any("the guest domain credits a CI run alone" in r["reason"] for r in report["refusals"]), report)
        with self.subTest(case="skipped"):
            skipped = self.dir / "qemu-skipped"
            skipped.mkdir()
            result, report = self.run_script("credit", "--job", "qemu", "--evidence", str(skipped), "--revision", REVISION, env=env)
            self.assertEqual(result, 1, report)
            self.assertLessEqual({"skipped", "zero-executions", "unqualified", "missing-result"}, set(self.codes(report)))
        with self.subTest(case="empty run"):
            empty = self.qemu_evidence(name="qemu-empty", run=f"{self.GUEST_HEADER}\nrunning 0 tests\n\n{summary(0, 0, 0, 10)}\n")
            result, report = self.run_script("credit", "--job", "qemu", "--evidence", str(empty), "--revision", REVISION, env=env)
            self.assertEqual(result, 1, report)
            self.assertLessEqual({"selection-refused", "zero-executions", "missing-result"}, set(self.codes(report)))

    def miri_evidence(self, name="miri", failed=(), filtered=None):
        declared = INVENTORY["miri"]
        evidence = self.dir / name
        evidence.mkdir()
        header = "     Running unittests src/lib.rs (/tmp/miri-target/miri/x86_64-unknown-linux-gnu/debug/deps/kestrike-2d37337a438c04e5)"
        (evidence / "list.txt").write_text(listing(declared["tests"] + declared["ignored"], header))
        (evidence / "ignored.txt").write_text(listing(declared["ignored"], header))
        lines = [f"test {n} ... {'FAILED' if n in failed else 'ok'}" for n in declared["tests"]]
        passed = len(declared["tests"]) - len(failed)
        filtered = len(declared["ignored"]) if filtered is None else filtered
        (evidence / "run.txt").write_text(f"{header}\n" + "\n".join(lines) + f"\n{summary(passed, len(failed), 0, filtered)}\n")
        (evidence / "exit.txt").write_text(f"{101 if failed else 0}\n")
        (evidence / "pins.txt").write_text("- miri 0.1.0 (dc3f85158a 2026-07-26); MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance\n")
        (evidence / "controls.txt").write_text("".join(f"{c['test']}\t1\tfound\n" for c in declared["controls"]))
        for index, control in enumerate(declared["controls"], 1):
            (evidence / f"control-{index}.txt").write_text(miri_control_log(control))
        common = ["--cfg", "miri", "--list", str(evidence / "list.txt"), "--ignored", str(evidence / "ignored.txt")]
        with (evidence / "report.json").open("w") as out:
            subprocess.run([sys.executable, str(SELECT), "run", *common, "--output", str(evidence / "run.txt"),
                            "--exit", (evidence / "exit.txt").read_text().strip()], stdout=out, stderr=subprocess.DEVNULL, check=False)
        return evidence

    def test_a_completed_miri_receipt_credits_the_ownership_records(self):
        evidence = self.miri_evidence()
        code, report = self.run_script("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(report["obligations"], [r["id"] for r in CATALOG["records"] if r["job"] == "miri"])
        receipt = self.receipt_of(evidence)
        self.assertEqual((receipt["tool"]["name"], receipt["executions"]), ("cargo miri test", len(INVENTORY["miri"]["tests"])))
        self.assertIn("default Stacked Borrows and detectors, seed 0, one test thread", receipt["assumptions"])
        self.assertIn("one sampled schedule; weak-memory emulation is bounded and incomplete", receipt["assumptions"])
        self.assertIn("integer-to-pointer casts accepted without warning; strict provenance unestablished", receipt["assumptions"])
        failed = self.miri_evidence("miri-failed", failed=INVENTORY["miri"]["tests"][:1])
        code, report = self.run_script("credit", "--job", "miri", "--evidence", str(failed), "--revision", REVISION)
        self.assertEqual(code, 1, report)
        self.assertLessEqual({"selection-refused", "raw-failed", "missing-result"}, set(self.codes(report)))
        refusals = self.admit(lambda c: next(r for r in c["records"] if r["job"] == "miri")["tests"].append(INVENTORY["miri"]["ignored"][0]))
        self.assertEqual([r["code"] for r in refusals], ["ignored-required-test"])

    def sweep_evidence(self, name="sweep"):
        """The sweep lane's evidence: every kernel run `ok` in one block per seed."""
        declared, sweep = INVENTORY["miri"], INVENTORY["miri_sweep"]
        evidence = self.dir / name
        evidence.mkdir()
        header = "     Running unittests src/lib.rs (/tmp/miri-target/miri/x86_64-unknown-linux-gnu/debug/deps/kestrike-2d37337a438c04e5)"
        names = sweep["tests"] + declared["ignored"]
        (evidence / "list.txt").write_text(listing(names, header))
        (evidence / "ignored.txt").write_text(listing(declared["ignored"], header))
        blocks = [header]
        for seed in range(sweep["seeds"]):
            blocks += [f"Trying seed: {seed}", "", f"running {len(sweep['tests'])} tests"]
            blocks += [f"test {name} ... ok" for name in sweep["tests"]]
            blocks += ["", summary(len(sweep["tests"]), 0, 0, len(declared["ignored"])), ""]
        (evidence / "run.txt").write_text("\n".join(blocks) + "\n")
        (evidence / "exit.txt").write_text("0\n")
        (evidence / "pins.txt").write_text("- miri 0.1.0 (dc3f85158a 2026-07-26); MIRIFLAGS=-Zmiri-many-seeds=0..64\n")
        common = ["--cfg", "miri-sweep", "--list", str(evidence / "list.txt"), "--ignored", str(evidence / "ignored.txt")]
        with (evidence / "report.json").open("w") as out:
            subprocess.run([sys.executable, str(SELECT), "run", *common, "--output", str(evidence / "run.txt"), "--exit", "0"],
                           stdout=out, stderr=subprocess.DEVNULL, check=False)
        return evidence

    def test_a_completed_sweep_receipt_credits_every_kernel_over_every_seed(self):
        sweep = INVENTORY["miri_sweep"]
        evidence = self.sweep_evidence()
        code, report = self.run_script("credit", "--job", "sweep", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(report["executions"], len(sweep["tests"]) * sweep["seeds"])
        self.assertEqual(report["obligations"], [r["id"] for r in CATALOG["records"] if r["job"] == "sweep"])
        assumptions = self.receipt_of(evidence)["assumptions"]
        self.assertIn("SC-fence weakening evidence belongs to the RC11 lanes", assumptions)
        self.assertIn("removing the sequence bracket's Release fence went undetected over all 64 seeds", assumptions)

    def rc11_evidence(self, outputs=None):
        """Write synthetic herd7 evidence for every declared test and judge it as the lane does."""
        evidence = self.dir / "rc11"
        evidence.mkdir(exist_ok=True)
        litmus = sorted((ROOT / "verification/rc11/litmus").glob("*.litmus"))
        identity = {
            "version": "7.58, Rev: exported", "binary": {"path": "/bin/herd7", "sha256": "0" * 64},
            "libdir": "/lib/herd", "closure": dict(RC11["closure"]), "tests": {path.stem: verify.sha256(path) for path in litmus},
        }
        (evidence / "identity.json").write_text(json.dumps(identity))
        (evidence / "pins.txt").write_text("- herd7 7.58, Rev: exported; sha256 " + "0" * 64 + "\n")
        for name, declared in RC11["tests"].items():
            (evidence / f"herd-{name}.txt").write_text((outputs or {}).get(name, rc11_fixture.output(name, declared)))
            (evidence / f"herd-{name}.exit").write_text("0\n")
            argv = ["/bin/herd7", *RC11["options"], "-show", "prop", "-o", "/e/graphs", str(ROOT / "verification/rc11/litmus" / f"{name}.litmus")]
            (evidence / f"herd-{name}.argv").write_text("\n".join(argv) + "\n")
        subprocess.run(
            [sys.executable, str(ROOT / "scripts/judge-rc11.py"), "judge", "--evidence", str(evidence), "--revision", REVISION],
            capture_output=True, text=True, check=False,
        )
        return evidence

    def rc11_credit(self, evidence):
        return self.run_script("credit", "--job", "rc11", "--receipt", str(evidence / "receipt.json"), "--evidence", str(evidence), "--revision", REVISION)

    def test_an_imported_rc11_receipt_credits_only_when_its_evidence_derives_it(self):
        evidence = self.rc11_evidence()
        code, report = self.rc11_credit(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(report["obligations"], [r["id"] for r in CATALOG["records"] if r["job"] == "rc11"])
        self.assertEqual(report["executions"], len(RC11["tests"]))
        receipt = json.loads((evidence / "receipt.json").read_text())
        declared = ["verification/rc11/expected.json", *(f"verification/rc11/litmus/{name}.litmus" for name in sorted(RC11["tests"]))]
        self.assertLessEqual(set(declared), set(receipt["inputs"]))
        unbound = {name: digest for name, digest in receipt["inputs"].items() if name not in declared}
        (evidence / "receipt.json").write_text(json.dumps(dict(receipt, inputs=unbound)))
        code, report = self.rc11_credit(evidence)
        self.assertEqual(code, 1, report)
        reasons = [r["reason"] for r in report["refusals"] if r["code"] == "unbound-input"]
        self.assertEqual(reasons[-len(declared):], [f"the receipt binds no digest for {name}" for name in declared])
        (evidence / "receipt.json").write_text(json.dumps(receipt))
        (evidence / "identity.json").write_text('{"closure": {}}\n')
        code, report = self.rc11_credit(evidence)
        self.assertEqual(code, 1, report)
        self.assertIn("unbound-input", self.codes(report))
        never = "L1-both-fences"
        evidence = self.rc11_evidence({never: rc11_fixture.output(never, RC11["tests"][never], positive=1, verdict="Ok")})
        self.assertFalse(json.loads((evidence / "report.json").read_text())["credited"])
        forged = json.loads((evidence / "receipt.json").read_text())
        forged.update(detail=None, selection={"credited": True, "reason": None}, executions=len(RC11["tests"]), executed=sorted(RC11["tests"]))
        (evidence / "receipt.json").write_text(json.dumps(forged))
        code, report = self.rc11_credit(evidence)
        self.assertEqual(code, 1, report)
        self.assertIn(
            {"code": "unbound-input", "record": None, "reason": "the imported receipt differs from the receipt derived from the evidence"},
            report["refusals"],
        )

    UNHELD_UNBOUND = (f"unheld.txt cannot be read for the run of {MOUNT_CASE} outside the hold: the evidence holds no "
                      "bytes of a digest the receipt names for it")

    def test_a_workspace_receipt_binds_the_run_of_the_case_that_mounts_outside_the_hold(self):
        """The workspace lane writes `unheld.txt`, the output of its run, outside the hold, of the case
        `scripts/rust-lane.sh` names as `MOUNT_CASE`, in every run. A completed workspace receipt binds the file and
        credit reads it again: it credits only where the file holds one case line, a line that `STARTED` of
        `scripts/select-tests.py` matches, and that line is the case's name with `ok`. So a file without the line,
        with the case failed or ignored, with another case's line, with a second line, or with a case line that has a
        mode behind its name or its outcome on a later line, the case's own or another's, is `missing-result`.
        Evidence without the file credits nothing, whatever else it holds: it is
        `unbound-input` and `missing-result`, so no evidence stands for a suite that ran unheld by lacking it. A
        file changed or removed behind the receipt, and a receipt that binds no digest for it, is `unbound-input`,
        and `missing-result` as well: credit reads the bytes of the digest the receipt names, and such a receipt
        binds none, so a file changed behind the receipt credits nothing by the passing line it still holds. Credit
        reads those bytes as the lane's `grep -qxF` does, so a passing line that ends in a carriage return is none."""
        credit = ("credit", "--job", "workspace", "--revision", REVISION)
        evidence = self.workspace_evidence("ran")
        code, report = self.run_script(*credit, "--evidence", str(evidence))
        self.assertEqual((code, report["refusals"]), (0, []), report)
        receipt = self.receipt_of(evidence)
        self.assertIn("unheld.txt", receipt["inputs"])
        lacking = self.workspace_evidence("lacking")
        (lacking / "unheld.txt").unlink()
        code, report = self.run_script(*credit, "--evidence", str(lacking))
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        reasons = [r["reason"] for r in report["refusals"]]
        self.assertEqual(reasons[0], "the receipt binds no digest for unheld.txt")
        self.assertRegex(reasons[1], rf"\Aunheld\.txt cannot be read for the run of {re.escape(MOUNT_CASE)} outside the hold: ")
        for name, text, lines in (
                ("no outcome line", UNHELD_OUTPUT.replace(UNHELD_PASSED, ""), []),
                ("failed", UNHELD_OUTPUT.replace(UNHELD_PASSED, f"test {MOUNT_CASE} ... FAILED\n"), [f"{MOUNT_CASE} ... FAILED"]),
                ("ignored", UNHELD_OUTPUT.replace(UNHELD_PASSED, f"test {MOUNT_CASE} ... ignored\n"), [f"{MOUNT_CASE} ... ignored"]),
                ("another case", UNHELD_OUTPUT.replace(MOUNT_CASE, "bind::another::case"), ["bind::another::case ... ok"]),
                ("a second line", UNHELD_OUTPUT + UNHELD_PASSED, [f"{MOUNT_CASE} ... ok"] * 2),
                ("carriage returns", UNHELD_OUTPUT.replace("\n", "\r\n"), [f"{MOUNT_CASE} ... ok\r"]),
                ("another case with a mode suffix", UNHELD_OUTPUT + "test bind::another::case - should panic ... FAILED\n",
                 [f"{MOUNT_CASE} ... ok", "bind::another::case - should panic ... FAILED"]),
                ("another case with its outcome on the next line", UNHELD_OUTPUT + "test bind::another::case ...\nFAILED\n",
                 [f"{MOUNT_CASE} ... ok", "bind::another::case ..."]),
                ("the case with a mode suffix", UNHELD_OUTPUT.replace(" ... ok\n", " - should panic ... ok\n"),
                 [f"{MOUNT_CASE} - should panic ... ok"]),
                ("the case with its outcome on the next line", UNHELD_OUTPUT.replace(" ... ok\n", " ... \nok\n"),
                 [f"{MOUNT_CASE} ... "]),
                ("empty", "", [])):
            with self.subTest(file=name):
                changed = self.workspace_evidence(f"ran-{name.replace(' ', '-')}")
                (changed / "unheld.txt").write_text(text)
                code, report = self.run_script(*credit, "--evidence", str(changed))
                self.assertEqual((code, self.codes(report)), (1, ["missing-result"]), report)
                self.assertEqual([r["reason"] for r in report["refusals"]],
                                 [f"unheld.txt holds the case lines {lines}, not the one passing run of {MOUNT_CASE} outside the hold"])
        judged = evidence / "judged.json"
        judged.write_text(json.dumps(receipt))
        behind = (*credit, "--evidence", str(evidence), "--receipt", str(judged))
        code, report = self.run_script(*behind)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        unbound = {name: digest for name, digest in receipt["inputs"].items() if name != "unheld.txt"}
        judged.write_text(json.dumps(dict(receipt, inputs=unbound)))
        code, report = self.run_script(*behind)
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        self.assertIn("the receipt binds no digest for unheld.txt", [r["reason"] for r in report["refusals"]])
        self.assertIn(self.UNHELD_UNBOUND, [r["reason"] for r in report["refusals"]])
        judged.write_text(json.dumps(receipt))
        (evidence / "unheld.txt").write_text(UNHELD_OUTPUT + "\n")
        code, report = self.run_script(*behind)
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        self.assertIn("unheld.txt changed since the receipt or is missing", [r["reason"] for r in report["refusals"]])
        self.assertIn(self.UNHELD_UNBOUND, [r["reason"] for r in report["refusals"]])
        (evidence / "unheld.txt").unlink()
        code, report = self.run_script(*behind)
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        self.assertIn("unheld.txt changed since the receipt or is missing", [r["reason"] for r in report["refusals"]])

    def test_a_miri_receipt_credits_the_detector_record_only_with_its_bound_control_outcomes(self):
        """`controls.txt`, one line per inventory control with its exit and whether its diagnostic appeared, is a
        bound input of a completed miri receipt; the lane credits only when every inventory control has a line
        with a failing exit outside the interrupted codes and the diagnostic found, so evidence missing the file
        or holding a passing, timed-out or diagnostic-free control run is refused."""
        control = INVENTORY["miri"]["controls"][0]["test"]
        evidence = self.miri_evidence("miri-no-controls")
        (evidence / "controls.txt").unlink()
        code, report = self.run_script("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 1, report)
        self.assertLessEqual({"unbound-input", "missing-result"}, set(self.codes(report)))
        self.assertIn(f"control {control} has no recorded failing run", [r["reason"] for r in report["refusals"]])
        for name, line in (("passed", f"{control}\t0\tfound"), ("timed-out", f"{control}\t124\tfound"),
                           ("quiet", f"{control}\t1\tabsent"), ("other", f"storage::other::control\t1\tfound")):
            with self.subTest(outcome=name):
                evidence = self.miri_evidence(f"miri-control-{name}")
                (evidence / "controls.txt").write_text(line + "\n")
                code, report = self.run_script("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
                self.assertEqual(code, 1, report)
                self.assertEqual(self.codes(report), ["missing-result"], report)
                # The one line leaves every declared control without its recorded run, or, naming another test than
                # the first control, refuses the file whole.
                count = 1 if name == "other" else len(INVENTORY["miri"]["controls"])
                self.assertEqual([r["record"] for r in report["refusals"]], [None] * count)
        evidence = self.miri_evidence("miri-controls-bound")
        code, report = self.run_script("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        receipt = self.receipt_of(evidence)
        self.assertEqual(receipt["controls"], [{"test": c["test"], "exit": 1, "recorded": True, "named": True, "diagnostic": True, "failed": True}
                                               for c in INVENTORY["miri"]["controls"]])
        self.assertIn("controls.txt", receipt["inputs"])
        self.assertLessEqual({f"control-{n}.txt" for n in range(1, len(INVENTORY["miri"]["controls"]) + 1)}, set(receipt["inputs"]))

    def test_a_miri_control_credits_only_from_its_own_bound_log(self):
        """Each control's diagnostic and failed run are read from its own log, `control-N.txt` of its line in
        `controls.txt`: a log that is missing, lacks the diagnostic or shows no failed test executable leaves the
        control without credit on the direct path whatever its line records, and import refuses a receipt once the
        bound log changes."""
        control = INVENTORY["miri"]["controls"][0]
        for name, damage in (("missing log", lambda path: path.unlink()),
                             ("no diagnostic", lambda path: path.write_text(miri_control_log(control, diagnostic=False))),
                             ("no failed run", lambda path: path.write_text(miri_control_log(control, failed=False))),
                             ("a passing control before a later failure", lambda path: path.write_text(
                                 f"running 1 test\ntest {control['test']} ... ok\nerror: Undefined Behavior: {control['diagnostic']} at alloc1\n"
                                 "\nerror: test failed, to rerun pass `-p kestrike --lib`\n")),
                             ("the failure before the diagnostic", lambda path: path.write_text(
                                 f"running 1 test\ntest {control['test']} ... \nerror: test failed, to rerun pass `-p kestrike --lib`\n"
                                 f"error: Undefined Behavior: {control['diagnostic']} at alloc1\n"))):
            with self.subTest(log=name):
                evidence = self.miri_evidence(f"miri-log-{name.replace(' ', '-')}")
                damage(evidence / "control-1.txt")
                code, report = self.run_script("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
                self.assertEqual(code, 1, report)
                self.assertIn("missing-result", self.codes(report), report)
                self.assertTrue(any(control["test"] in r["reason"] for r in report["refusals"]), report)
        evidence = self.miri_evidence("miri-log-stale")
        code, report = self.run_script("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 0, report)
        (evidence / "control-1.txt").write_text(miri_control_log(control, diagnostic=False))
        code, report = self.run_script("credit", "--job", "miri", "--receipt", str(evidence / "receipt.json"), "--evidence", str(evidence),
                                       "--revision", REVISION, "--read-only")
        self.assertEqual(code, 1, report)
        self.assertIn("unbound-input", self.codes(report), report)

    def test_a_malformed_controls_line_refuses_the_whole_roster(self):
        """Every physical line of controls.txt counts: a full roster followed by a malformed line, or a line whose exit
        is no ASCII digit run, refuses the controls file whole on direct credit."""
        for name, extra in (("a trailing malformed line", "garbage\n"), ("a non-ASCII digit exit", "x\t\u00b2\tfound\n")):
            with self.subTest(name):
                evidence = self.miri_evidence(f"miri-malformed-{name.replace(' ', '-')}")
                with (evidence / "controls.txt").open("a", encoding="utf-8") as controls:
                    controls.write(extra)
                code, report = self.run_script("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
                self.assertEqual(code, 1, report)
                self.assertTrue(any("not a prefix of the inventory's controls" in r["reason"] for r in report["refusals"]), report)

    def test_a_miri_control_log_of_another_test_or_slot_credits_no_control(self):
        """A control's log must hold one run of its own test, and controls.txt must name the inventory's controls in
        order, each once: a log whose start line names another test, a fourth line whose passing log replaces a
        failed bound one, a repeated line and a reordered file each leave the controls uncredited, on the direct path,
        on import and at aggregation."""
        controls = INVENTORY["miri"]["controls"]
        first = controls[0]
        lines = "".join(f"{c['test']}\t1\tfound\n" for c in controls)
        damages = {
            "another test": lambda path: (path / "control-1.txt").write_text(
                miri_control_log(first).replace(f"test {first['test']} ...", f"test {controls[1]['test']} ...")),
            "a fourth line": lambda path: ((path / "control-1.txt").write_text(miri_control_log(first, diagnostic=False)),
                                           (path / "controls.txt").write_text(lines + f"{first['test']}\t1\tfound\n"),
                                           (path / f"control-{len(controls) + 1}.txt").write_text(miri_control_log(first))),
            "a reordered file": lambda path: (path / "controls.txt").write_text("".join(reversed(lines.splitlines(True)))),
        }
        for name, damage in damages.items():
            with self.subTest(name):
                evidence = self.miri_evidence(f"miri-slot-{name.replace(' ', '-')}")
                damage(evidence)
                code, report = credit_in_process("credit", "--job", "miri", "--evidence", str(evidence), "--revision", REVISION)
                self.assertEqual(code, 1, report)
                self.assertIn("missing-result", self.codes(report), report)
                receipt = read_json(evidence / "receipt.json")
                self.assertEqual(credit_in_process("credit", "--job", "miri", "--receipt", str(evidence / "receipt.json"),
                                                 "--evidence", str(evidence), "--revision", REVISION, "--read-only")[0], 1)
                lanes = self.dir / f"lanes-{name.replace(' ', '-')}"
                lanes.mkdir()
                shutil.copytree(evidence, lanes / f"evidence-miri-{RUN}-1")
                (lanes / f"evidence-miri-{RUN}-1" / "receipt.json").write_text(json.dumps({**receipt, "ci": {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}}))
                _, entries, _ = verify.aggregate(lanes, "schedule", expected(), INVENTORY)
                self.assertIn("credit refused", next(entry for entry in entries if entry["lane"] == "miri")["reason"])

    def test_native_evidence_that_passes_the_miri_ids_does_not_credit_the_miri_job(self):
        ignored = INVENTORY["ordinary"]["kestrike"]["ignored"]["kestrike"]
        runnable = sorted(set(module_witnesses()) | set(INVENTORY["miri"]["tests"]))
        native = self.evidence("native", runnable, ignored)
        self.assertTrue(json.loads((native / "report.json").read_text())["credited"])
        code, report = self.run_script("credit", "--job", "miri", "--evidence", str(native), "--revision", REVISION)
        self.assertEqual(code, 1, report)
        self.assertIn("raw-selection-mismatch", self.codes(report))
        self.assertTrue(any(r["code"] == "raw-selection-mismatch" and "'cfg'" in r["reason"] for r in report["refusals"]), report)
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(native), "--revision", REVISION)
        self.assertEqual(code, 1, report)
        self.assertFalse(any("'cfg'" in r["reason"] for r in report["refusals"] if r["code"] == "raw-selection-mismatch"), report)

    def genmc_evidence(self, outputs=None, profile="pr"):
        """Write synthetic GenMC evidence for every case of `profile` and judge it as the lane does."""
        evidence = self.dir / "genmc"
        evidence.mkdir(exist_ok=True)
        binary, library, std = self.dir / "genmc-bin/genmc", self.dir / "genmc-lib/libLLVM.so.22.1", self.dir / "genmc-std"
        for path, text in ((binary, "genmc\n"), (library, "libLLVM\n"), (std / "src/lib.rs", "pub use std::*;\n")):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text)
        sysroot = self.dir / "rust/toolchains/nightly-2026-07-27-x86_64-unknown-linux-gnu"
        rustc = genmc_fixture.write_rustc(sysroot)
        identity = {
            "upstream": GENMC["upstream"], "llvm": GENMC["llvm"], "clang": "clang version 22.1.8",
            "rustc": dict(GENMC["rustc"], name="nightly-2026-07-27", toolchain=str(sysroot), sha256=verify.sha256(rustc)),
            "cxx": "g++ (GCC) 14.2.1 20250110 (Red Hat 14.2.1-7)",
            "patches": {path.name: verify.sha256(path) for path in sorted((ROOT / "verification/genmc/patches").glob("*.patch"))},
            "recipe": verify.sha256(ROOT / "verification/genmc/provision.sh"),
            "binary": {"path": str(binary), "sha256": verify.sha256(binary)},
            "libllvm": {"path": str(library), "sha256": verify.sha256(library)},
            "genmc_std": {"path": str(std), "tree": genmc_fixture.tree(std)},
        }
        (evidence / "identity.json").write_text(json.dumps(identity))
        (self.dir / "identity.json").write_text(json.dumps(identity))
        (evidence / "pins.txt").write_text("\n".join(genmc_fixture.JUDGE.pin_lines(identity)) + "\n")
        (evidence / "cargo-config.json").write_text("{}\n")
        for name in genmc_fixture.profile(profile):
            declared = GENMC["cases"][name]
            positive = declared["expect"] == "positive"
            default = genmc_fixture.positive() if positive else genmc_fixture.violation(case=name)
            (evidence / f"genmc-{name}.txt").write_text((outputs or {}).get(name, default))
            (evidence / f"genmc-{name}.exit").write_text("0\n" if positive else "42\n")
            argv = [str(binary), *GENMC["options"], f"--dump-error-graph={evidence / f'genmc-{name}.dot'}",
                    str(ROOT / Path(GENMC["package"]).parent / f"run-{name}" / "Cargo.toml")]
            (evidence / f"genmc-{name}.argv").write_text("\n".join(argv) + "\n")
            (evidence / f"genmc-{name}.env").write_text(
                f"CASE={name}\nRUSTUP_TOOLCHAIN=nightly-2026-07-27\nRUSTC={identity['rustc']['toolchain']}/bin/rustc\n"
                "RUSTC_WRAPPER=\nRUSTC_WORKSPACE_WRAPPER=\n"
            )
            if "intrinsics" in declared:
                (evidence / f"genmc-{name}.intrinsics").write_text("\n".join(declared["intrinsics"]) + "\n")
            if not positive:
                (evidence / f"genmc-{name}.dot").write_text(genmc_fixture.graph_of((evidence / f"genmc-{name}.txt").read_text()))
        stub = self.dir / "genmc-bin/ldd"
        stub.write_text("#!/usr/bin/env bash\nprintf '\\tlibLLVM.so.22.1 => %s (0x00007f00)\\n' \"$STUB_LDD_LIBLLVM\"\n")
        stub.chmod(0o755)
        self.genmc_env = dict(os.environ, PATH=f"{stub.parent}:{os.environ['PATH']}", STUB_LDD_LIBLLVM=str(library))
        subprocess.run(
            [sys.executable, str(ROOT / "scripts/judge-genmc.py"), "judge", "--profile", profile, "--toolchain", str(self.dir),
             "--evidence", str(evidence), "--revision", REVISION],
            capture_output=True, text=True, check=False, env=self.genmc_env,
        )
        return evidence

    def genmc_credit(self, evidence, profile="pr", receipt="receipt.json"):
        return self.run_script("credit", "--job", "genmc", "--module", profile, "--receipt", str(evidence / receipt), "--evidence", str(evidence),
                               "--revision", REVISION, env=self.genmc_env)

    def test_an_imported_genmc_receipt_credits_only_when_its_evidence_derives_it(self):
        evidence = self.genmc_evidence()
        code, report = self.genmc_credit(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(report["obligations"], [r["id"] for r in CATALOG["records"] if r["job"] == "genmc" and r["module"] == "pr"])
        self.assertEqual(report["executions"], sum(3 if GENMC["cases"][name]["expect"] == "positive" else 1 for name in GENMC["profiles"]["pr"]))
        receipt = json.loads((evidence / "receipt.json").read_text())
        relabelled = dict(receipt, module="scheduled", lane="genmc scheduled", replay="bash scripts/rust-lane.sh genmc scheduled")
        (evidence / "relabelled.json").write_text(json.dumps(relabelled))
        code, report = self.genmc_credit(evidence, "scheduled", "relabelled.json")
        self.assertEqual(code, 1, report)
        self.assertIn("the imported receipt differs from the receipt derived from the evidence", json.dumps(report))
        swapped = json.loads((evidence / "report.json").read_text())
        (evidence / "report.json").write_text(json.dumps(dict(swapped, profile="scheduled")))
        (evidence / "swapped.json").write_text(json.dumps(dict(receipt, inputs=dict(receipt["inputs"], **{"report.json": verify.sha256(evidence / "report.json")}))))
        code, report = self.genmc_credit(evidence, receipt="swapped.json")
        self.assertEqual(code, 1, report)
        self.assertIn("report.json differs from the report derived from the evidence", json.dumps(report))
        (evidence / "report.json").write_text(json.dumps(swapped, indent=2, sort_keys=True) + "\n")
        refusals = self.admit(lambda c: next(r for r in c["records"] if r["job"] == "genmc" and r["module"] == "pr")["tests"].append("grace2-seq"))
        self.assertEqual([r["code"] for r in refusals], ["nonexistent-test"])
        receipt = json.loads((evidence / "receipt.json").read_text())
        package = ROOT / GENMC["package"]
        declared = list(dict.fromkeys([
            "verification/genmc/expected.json", "verification/genmc/provision.sh",
            *sorted(str(p.relative_to(ROOT)) for p in (ROOT / "verification/genmc/patches").glob("*.patch")),
            *sorted(str(p.relative_to(ROOT)) for p in package.rglob("*") if p.is_file() and "target" not in p.relative_to(package).parts),
            "crates/kestrike/src/index/sequence.rs",
            *(f"crates/kestrike/src/storage/{module}.rs" for module in ("credit", "fill", "grace", "row", "word")),
            *GENMC["transcribed"],
        ]))
        self.assertIn("verification/genmc/packages/kernels/src/qualification.rs", declared)
        self.assertIn("crates/kestrike/src/index/sequence.rs", declared)
        self.assertLessEqual(set(declared), set(receipt["inputs"]))
        unbound = {name: digest for name, digest in receipt["inputs"].items() if name not in declared}
        (evidence / "receipt.json").write_text(json.dumps(dict(receipt, inputs=unbound)))
        code, report = self.genmc_credit(evidence)
        self.assertEqual(code, 1, report)
        reasons = [r["reason"] for r in report["refusals"] if r["code"] == "unbound-input"]
        self.assertEqual(reasons[-len(declared):], [f"the receipt binds no digest for {name}" for name in declared])
        stale = dict(receipt, inputs=dict(receipt["inputs"], **{"crates/kestrike/src/storage/grace.rs": "0" * 64}))
        (evidence / "receipt.json").write_text(json.dumps(stale))
        code, report = self.genmc_credit(evidence)
        self.assertEqual(code, 1, report)
        self.assertIn("crates/kestrike/src/storage/grace.rs changed since the receipt or is missing",
                      [r["reason"] for r in report["refusals"]])
        stale = dict(receipt, inputs=dict(receipt["inputs"], **{"crates/kestrike/src/index/sequence.rs": "0" * 64}))
        (evidence / "receipt.json").write_text(json.dumps(stale))
        code, report = self.genmc_credit(evidence)
        self.assertEqual(code, 1, report)
        self.assertIn("crates/kestrike/src/index/sequence.rs changed since the receipt or is missing",
                      [r["reason"] for r in report["refusals"]])
        (evidence / "receipt.json").write_text(json.dumps(receipt))
        (evidence / "identity.json").write_text('{"binary": {}}\n')
        code, report = self.genmc_credit(evidence)
        self.assertEqual(code, 1, report)
        self.assertIn("unbound-input", self.codes(report))
        evidence = self.genmc_evidence({"sb_relaxed": genmc_fixture.positive()})
        self.assertFalse(json.loads((evidence / "report.json").read_text())["credited"])
        forged = json.loads((evidence / "receipt.json").read_text())
        forged.update(detail=None, selection={"credited": True, "reason": None}, executions=1, executed=GENMC["profiles"]["pr"])
        (evidence / "receipt.json").write_text(json.dumps(forged))
        code, report = self.genmc_credit(evidence)
        self.assertEqual(code, 1, report)
        self.assertIn(
            {"code": "unbound-input", "record": None, "reason": "the imported receipt differs from the receipt derived from the evidence"},
            report["refusals"],
        )

    def remove(self, path):
        """Delete a fixture file or tree; a deletion that fails is this test's failure, named by its path."""
        try:
            shutil.rmtree(path) if path.is_dir() else path.unlink()
        except OSError as error:
            self.fail(f"the fixture {path} cannot be removed: {error}")

    def test_an_imported_checker_receipt_runs_and_reads_no_tool_its_identity_names(self):
        """Import judges a GenMC or Kani receipt away from the lane's host: the judgment runs no program and reads no
        file that the receipt's identity.json names, so it credits once those files are gone and never runs the
        recorded `ldd` or `rustc`."""
        evidence = self.genmc_evidence()
        marker = self.dir / "ran"
        stub = self.dir / "genmc-bin/ldd"
        stub.write_text(f"#!/usr/bin/env bash\ntouch {marker}\n")
        rustc = Path(read_json(evidence / "identity.json")["rustc"]["toolchain"]) / "bin/rustc"
        rustc.write_text(f"#!/usr/bin/env bash\ntouch {marker}\n")
        for directory in ("genmc-lib", "genmc-std"):
            self.remove(self.dir / directory)
        code, report = credit_in_process("credit", "--job", "genmc", "--module", "pr", "--receipt", str(evidence / "receipt.json"),
                                       "--evidence", str(evidence), "--revision", REVISION, "--read-only", env=self.genmc_env)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertFalse(marker.exists(), "the import ran a program its receipt's identity names")
        fixture = load("kani_judge_fixture", ROOT / "scripts/test-judge-kani.py")
        case = fixture.JudgeKani("test_complete_runs_credit_the_profile")
        case.setUp()
        self.addCleanup(case.temp.cleanup)
        case.identify()
        case.write_runs("pr")
        case.write_record("pr", revision=REVISION)
        evidence = case.evidence
        judged = subprocess.run([sys.executable, str(ROOT / "scripts/judge-kani.py"), "judge", "--profile", "pr", "--kani-home",
                                 str(case.home), "--cargo-kani", str(case.cargo_kani), "--evidence",
                                 str(evidence), "--revision", REVISION], capture_output=True, text=True, check=False)
        self.assertEqual(judged.returncode, 0, judged.stderr)
        identity = read_json(evidence / "identity.json")
        for member in ("cargo_kani", "bundle"):
            self.remove(Path(identity[member]["path"]))
        code, report = credit_in_process("credit", "--job", "kani", "--module", "pr", "--receipt", str(evidence / "receipt.json"),
                                       "--evidence", str(evidence), "--revision", REVISION, "--read-only")
        self.assertEqual((code, report["refusals"]), (0, []), report)

    def test_a_kani_receipt_binds_the_root_manifest_as_a_repository_input(self):
        self.assertIn("Cargo.lock", verify.LANE_EVIDENCE["kani"], "a completed Kani receipt must bind the lock file its build resolved")
        inputs = verify.checker_inputs("kani")
        for name in ("Cargo.toml", "crates/kestrike/src/storage/layout.rs", "crates/spdk-sys/src/lib.rs",
                     "verification/verus/expected.json", "verification/verus/inventory.json"):
            self.assertIn(ROOT / name, inputs)
        receipt = {"job": "kani", "module": "pr", "revision": REVISION, "completion": "completed",
                   "inputs": {"Cargo.toml": verify.sha256(ROOT / "Cargo.toml")}, "selection": {"credited": True}}
        def reasons():
            return [r["reason"] for r in verify.credit(CATALOG, receipt, "kani", "pr", REVISION, str(self.dir), INVENTORY)[1]]
        self.assertNotIn("Cargo.toml changed since the receipt or is missing", reasons())
        receipt["inputs"]["Cargo.toml"] = "0" * 64
        self.assertIn("Cargo.toml changed since the receipt or is missing", reasons())

    def test_a_kani_receipt_that_lacks_one_batchs_digest_reads_as_an_unbound_input(self):
        """A completed Kani receipt binds the run record and every file of every declared batch; one batch's output
        left unbound refuses the receipt as an unbound input."""
        judge = verify.load_script("judge_kani", ROOT / "scripts/judge-kani.py")
        expected = judge.declaration()
        files = judge.evidence_files(expected, "scheduled")
        self.assertGreater(len(judge.batches(expected, "scheduled")), 1)
        self.assertEqual(set(verify.lane_evidence("kani", "scheduled")), {*verify.LANE_EVIDENCE["kani"], *files})
        self.assertEqual(set(verify.lane_evidence("kani", "pr")), {*verify.LANE_EVIDENCE["kani"], *judge.evidence_files(expected, "pr")})
        for name in files:
            (self.dir / name).write_text(f"{name}\n")
        receipt = {"job": "kani", "module": "scheduled", "revision": REVISION, "completion": "completed",
                   "inputs": {name: verify.sha256(self.dir / name) for name in files}, "selection": {"credited": True}}

        def reasons():
            return [r["reason"] for r in verify.credit(CATALOG, receipt, "kani", "scheduled", REVISION, str(self.dir), INVENTORY)[1]
                    if r["code"] == "unbound-input"]
        self.assertFalse([reason for reason in reasons() if any(name in reason for name in files)], reasons())
        del receipt["inputs"]["kani-2.txt"]
        self.assertIn("the receipt binds no digest for kani-2.txt", reasons())

    def test_an_imported_kani_receipt_of_several_batches_credits_only_when_every_batch_derives_it(self):
        """The workflow's import path: a judged scheduled run of several batches credits the pr and scheduled records.
        After the last batch fails as the lane records a failing batch, its output, exit code and record entry
        rewritten to match, the import's own judgment, away from the host, refuses that batch by name; a credited
        receipt kept over it, its every input digest rewritten to the current bytes, is then refused as differing from
        the receipt the evidence derives, by its verdict alone."""
        fixture = load("kani_judge_fixture", ROOT / "scripts/test-judge-kani.py")
        case = fixture.JudgeKani("test_complete_runs_credit_the_profile")
        case.setUp()
        self.addCleanup(case.temp.cleanup)
        case.identify()
        case.write_runs("scheduled")
        case.write_record("scheduled", revision=REVISION)
        evidence = case.evidence

        def judged():
            return subprocess.run([sys.executable, str(ROOT / "scripts/judge-kani.py"), "judge", "--profile", "scheduled", "--kani-home",
                                 str(case.home), "--cargo-kani", str(case.cargo_kani), "--evidence",
                                   str(evidence), "--revision", REVISION], capture_output=True, text=True, check=False).returncode
        self.assertEqual(judged(), 0)
        code, report = self.run_script("credit", "--job", "kani", "--module", "scheduled", "--receipt", str(evidence / "receipt.json"),
                                       "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        kani = {r["id"] for r in CATALOG["records"] if r["job"] == "kani"}
        self.assertEqual(set(report["obligations"]), kani)
        credited = (evidence / "receipt.json").read_text()
        planned = fixture.judge_kani.batches(fixture.EXPECTED, "scheduled")
        last = len(planned)
        name = planned[-1][0]
        failing = [line.replace(" ** 0 of", " ** 1 of", 1).replace("SUCCESSFUL", "FAILED") for line in fixture.verified(name)]
        (evidence / f"kani-{last}.txt").write_text(fixture.run_text(planned[-1], {name: failing}))
        (evidence / f"kani-{last}.exit").write_text("1\n")
        case.write_record("scheduled", revision=REVISION)
        self.assertEqual(judged(), 1)
        # The import judges the evidence itself, away from the host, and sees the last batch's mismatch by name.
        derived, reported = verify.derive_checker_receipt("kani", "scheduled", str(evidence), REVISION)
        self.assertTrue(reported)
        self.assertEqual((derived["completion"], derived["selection"]["credited"], derived["executed"]), ("completed", False, []))
        self.assertIn(f"{name} fails 1 of ", derived["detail"])
        self.assertTrue(derived["detail"].endswith(f"(batch {last} of {last})"), derived["detail"])
        # The forged receipt binds every input it names at its current bytes, so only the derived verdict differs.
        forged = json.loads(credited)
        forged["inputs"] = {key: verify.sha256(evidence / key) if (evidence / key).is_file() else verify.sha256(ROOT / key)
                            for key in forged["inputs"]}
        self.assertEqual(forged["inputs"], derived["inputs"])
        differing = sorted(key for key in derived if key != "ci" and forged.get(key) != derived[key])
        self.assertEqual(differing, ["bounds", "detail", "executed", "executions", "selection"])
        (evidence / "forged.json").write_text(json.dumps(forged))
        code, report = self.run_script("credit", "--job", "kani", "--module", "scheduled", "--receipt", str(evidence / "forged.json"),
                                       "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 1, report)
        self.assertIn({"code": "unbound-input", "record": None, "reason": "the imported receipt differs from the receipt derived from the evidence"},
                      report["refusals"])

    def test_a_quint_receipt_binds_the_sources_its_replays_compile(self):
        inputs = verify.checker_inputs("quint")
        for name in ("quint/keyops.qnt", "Cargo.toml", "crates/kestrike/src/storage/publish.rs",
                     "crates/kestrike/src/sim/round.rs", "crates/spdk-sys/src/lib.rs"):
            self.assertIn(ROOT / name, inputs)
        source = "crates/kestrike/src/storage/publish.rs"
        receipt = {"job": "quint", "module": None, "revision": REVISION, "completion": "completed", "inputs": {},
                   "selection": {"credited": True}}
        def reasons():
            return [r["reason"] for r in verify.credit(CATALOG, receipt, "quint", None, REVISION, str(self.dir), INVENTORY)[1]]
        self.assertIn(f"the receipt binds no digest for {source}", reasons())
        receipt["inputs"][source] = verify.sha256(ROOT / source)
        self.assertNotIn(f"{source} changed since the receipt or is missing", reasons())
        receipt["inputs"][source] = "0" * 64
        self.assertIn(f"{source} changed since the receipt or is missing", reasons())

    def test_a_scheduled_kani_receipt_credits_the_pr_records_and_a_pr_receipt_its_own(self):
        self.assertEqual(verify.credited_modules("kani", "scheduled"), {"pr", "scheduled"})
        self.assertEqual(verify.credited_modules("kani", "pr"), {"pr"})
        self.assertEqual(verify.credited_modules("verus", None), {None})

    def test_a_scheduled_tlc_receipt_credits_the_pr_records_and_a_pr_receipt_its_own(self):
        self.assertEqual(verify.credited_modules("tlc", "scheduled"), {"pr", "scheduled"})
        self.assertEqual(verify.credited_modules("tlc", "pr"), {"pr"})

    def test_a_scheduled_genmc_receipt_credits_every_record_its_run_judges(self):
        evidence = self.genmc_evidence(profile="scheduled")
        code, report = self.genmc_credit(evidence, "scheduled")
        self.assertEqual((code, report["refusals"]), (0, []), report)
        genmc = [r for r in CATALOG["records"] if r["job"] == "genmc"]
        self.assertEqual({r["module"] for r in genmc}, {"pr", "scheduled"})
        self.assertEqual(report["obligations"], [r["id"] for r in genmc])
        receipt = json.loads((evidence / "receipt.json").read_text())
        record = next(r for r in genmc if r["module"] == "pr" and r["tests"])
        missing = dict(receipt, executed=[name for name in receipt["executed"] if name != record["tests"][0]])
        records, refusals = verify.credit(CATALOG, missing, "genmc", "scheduled", REVISION, evidence, INVENTORY)
        self.assertEqual([r["id"] for r in records], [r["id"] for r in genmc])
        self.assertIn({"code": "missing-result", "record": record["id"], "reason": f"{record['tests'][0]} has no ok outcome"}, refusals)

    def test_a_receipt_without_the_binary_scan_leaves_the_chaos_record_uncredited(self):
        evidence = self.workspace_evidence()
        scan = "chaos::no_binary_holds_a_chaos_point"
        record = "chaos-points-are-cataloged-seeded-and-absent-outside-test-builds"
        executed = [name for target in WORKSPACE_TARGETS for name in module_witnesses(target)]
        self.assertIn(scan, executed)
        result, report = self.credit(evidence, "workspace", executed=[name for name in executed if name != scan])
        self.assertEqual(result, 1, report)
        self.assertEqual({r["record"] for r in report["refusals"] if r["code"] == "missing-result"}, {record}, report)

    def test_each_receipt_refusal_blocks_credit(self):
        evidence = self.workspace_evidence()
        control = CATALOG["records"][ORACLE_RECORD]["controls"][0]["test"]
        for changes, code in (
            ({"executed": [n for n in module_witnesses() if n != control]}, "missing-result"),
            ({"executions": 0}, "zero-executions"),
            ({"failed": [control]}, "raw-failed"),
            ({"completion": "timeout", "detail": "the run exited 124"}, "timeout"),
            ({"completion": "exhausted", "detail": "state limit"}, "exhausted"),
            ({"completion": "unsupported", "detail": "unsupported semantics"}, "unsupported"),
            ({"completion": "skipped"}, "skipped"),
            ({"completion": "tool failure", "detail": "inventory unreadable"}, "tool-failure"),
            ({"completion": "correspondence drift", "detail": "a binding moved"}, "correspondence-drift"),
            ({"completion": "violation", "violation": "another text"}, "wrong-violation"),
            ({"completion": None}, "tool-failure"),
            ({"revision": "f" * 40}, "unbound-revision"),
            ({"inputs": {"run.txt": "0" * 64}}, "unbound-input"),
            ({"selection": {"credited": False, "reason": "kestrike executed 2 of 3 runnable tests"}}, "selection-refused"),
        ):
            result, report = self.credit(evidence, "workspace", **changes)
            self.assertEqual(result, 1, (changes, report))
            self.assertIn(code, self.codes(report), (changes, report))
        result, report = self.credit(evidence, "workspace")
        self.assertEqual((result, report["refusals"]), (0, []), report)

    def main_with_catalog(self, catalog, *argv):
        """Run the script's `main` in-process against `catalog` written under the test directory; return (code, report)."""
        path = self.dir / "obligations.json"
        path.write_text(json.dumps(catalog))
        with mock.patch.object(verify, "CATALOG", path), contextlib.redirect_stdout(io.StringIO()) as stdout, \
                contextlib.redirect_stderr(io.StringIO()):
            code = verify.main(list(argv))
        try:
            return code, json.loads(stdout.getvalue())
        except ValueError:
            self.fail(f"no JSON report: {stdout.getvalue()!r}")

    def credit_with_catalog(self, catalog, evidence, *args):
        """Run `credit` in-process against `catalog` written beside the evidence; return (code, report)."""
        return self.main_with_catalog(catalog, "credit", *args, "--evidence", str(evidence), "--revision", REVISION)

    def test_admit_reports_a_malformed_record_instead_of_crashing_in_the_census(self):
        # `admit` reports every malformed record and goes on, so one run judges the three of the third catalog.
        first, unhashable = CATALOG["records"][0]["id"], [["x"], {"x": 1}]
        for edit, malformed in (
            (lambda c: c["records"][0].pop("job"), [first]),
            (lambda c: c["records"][0].pop("controls"), [first]),
            (lambda c: c["records"].extend(["not a record", *({**c["records"][0], "id": value} for value in unhashable)]),
             [len(CATALOG["records"]), *unhashable]),
        ):
            catalog = copy.deepcopy(CATALOG)
            edit(catalog)
            code, report = self.main_with_catalog(catalog, "admit")
            self.assertEqual((code, report.get("crash")), (1, None), report)
            self.assertEqual([r["record"] for r in report["refusals"] if r["code"] == "malformed-record"], malformed, report)

    def admit_with_list(self, catalog, listed):
        """Run `admit` in-process against `catalog` and a scratch control-less list of `listed`; return (code, report)."""
        path = self.dir / "control-less.json"
        path.write_text(json.dumps(sorted(listed)))
        with mock.patch.object(verify, "CONTROL_LESS", path):
            return self.main_with_catalog(catalog, "admit")

    def control_less_twin(self, name, **changes):
        """Return a copy of the committed catalog's first record that names a test, under the id `name`, without its
        controls or `no_control` reason and with `changes` applied."""
        template = copy.deepcopy(next(record for record in CATALOG["records"] if record["tests"]))
        template.pop("no_control", None)
        return {**template, "id": name, "controls": [], **changes}

    def test_a_control_less_twin_needs_no_entry_on_the_list(self):
        path = self.dir / "control-less.json"
        path.write_text("[]\n")
        with mock.patch.object(verify, "CONTROL_LESS", path):
            twin = self.control_less_twin("a-fresh-record")
        self.assertIsNone(verify.check_shape(twin))
        self.assertEqual((twin["id"], twin["controls"], "no_control" in twin), ("a-fresh-record", [], False))

    def test_admit_admits_a_new_control_less_record_whose_no_control_states_a_reason(self):
        listed = json.loads(verify.CONTROL_LESS.read_text())
        reasoned = self.control_less_twin("a-fresh-record-with-a-reason", no_control="its property has no violating input")
        self.assertIsNone(verify.check_shape(reasoned))
        code, report = self.admit_with_list({**CATALOG, "records": [*CATALOG["records"], reasoned]}, listed)
        self.assertEqual((code, report["refusals"], report["records"], report["control_less"]),
                         (0, [], len(CATALOG["records"]) + 1, len(listed)), report)

    def test_admit_gives_a_malformed_record_only_its_own_refusal_on_or_off_the_list(self):
        listed = json.loads(verify.CONTROL_LESS.read_text())
        malformed = self.control_less_twin("a-fresh-malformed-record")
        del malformed["transition"]
        bare = self.control_less_twin("a-fresh-record-without-a-reason")
        for entries in (listed, [*listed, malformed["id"]]):
            with self.subTest(listed=malformed["id"] in entries):
                code, report = self.admit_with_list({**CATALOG, "records": [*CATALOG["records"], malformed, bare]}, entries)
                self.assertEqual((code, report.get("crash")), (verify.REFUSED, None), report)
                self.assertEqual(sorted((r["code"], r["record"]) for r in report["refusals"]),
                                 [("control-ratchet", bare["id"]), ("malformed-record", malformed["id"])], report)

    def test_credit_refuses_an_inadmissible_catalog(self):
        evidence = self.workspace_evidence()
        catalog = copy.deepcopy(CATALOG)
        catalog["records"].append(copy.deepcopy(catalog["records"][0]))
        catalog["records"][1]["reference"] = " "
        code, report = self.credit_with_catalog(catalog, evidence, "--job", "workspace")
        self.assertEqual(code, 1, report)
        self.assertEqual(self.codes(report), ["duplicate-record", "missing-reference"])
        self.assertEqual(json.loads((evidence / "credit.json").read_text())["refusals"], report["refusals"])
        malformed = copy.deepcopy(CATALOG)
        malformed["records"].append("not a record")
        (evidence / "credit.json").unlink()
        code, report = self.credit_with_catalog(malformed, evidence, "--job", "workspace")
        self.assertEqual((code, self.codes(report), report["obligations"]), (1, ["malformed-record"], []), report)
        self.assertEqual(json.loads((evidence / "credit.json").read_text())["refusals"], report["refusals"])

    def test_credit_refuses_a_catalog_the_census_refuses(self):
        """A census refusal is an admission refusal at credit too, so a lane run outside the gate's dependency
        order credits nothing against a census with a dangling check."""
        evidence = self.workspace_evidence()
        catalog = copy.deepcopy(CATALOG)
        catalog["records"] = [r for r in catalog["records"] if r["id"] != "mc-gate-contention"]
        code, report = self.credit_with_catalog(catalog, evidence, "--job", "workspace")
        self.assertEqual((code, self.codes(report), report["obligations"]), (1, ["census"], []), report)
        self.assertIn("dangling-check", report["refusals"][0]["reason"])

    def test_a_lane_no_record_names_is_refused_at_credit(self):
        evidence = self.workspace_evidence()
        code, report = self.run_script("credit", "--job", "workspacex", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["obligations"]), (1, []), report)
        self.assertIn("uncovered-lane", self.codes(report))
        loom = self.loom_evidence("credit_model")
        code, report = self.run_script("credit", "--job", "loom", "--module", "no_such_model", "--evidence", str(loom), "--revision", REVISION)
        self.assertEqual((code, report["obligations"]), (1, []), report)
        self.assertIn("uncovered-lane", self.codes(report))

    def tag_compare_evidence(self, name, decision, control, built=REVISION, callers_ran=True):
        """A tag comparison lane's evidence over two recorded AArch64 extents, built at `built` and judged at
        `REVISION` into its report and receipt, with the declared callers' run recorded when `callers_ran`."""
        evidence = self.dir / name
        evidence.mkdir()
        fixtures = ROOT / "verification/tag-compare/fixtures"
        # The unfolded extent comes from a reproduction crate; its callees take the declared callers' names.
        sites = {site: {"address": "0x0", "size": 4, "disassembly": (fixtures / f"{listing}.txt").read_text()
                        .replace("tcx::", "kestrike::net::tag_compare_tests::")}
                 for site, listing in (("tag-decision", decision), ("early-return-control", control))}
        (evidence / "extents.json").write_text(json.dumps({"machine": "aarch64", "sha256": "d" * 64, "sites": sites}))
        (evidence / "identity.json").write_text(json.dumps({
            "revision": built, "ci": {"GITHUB_RUN_ID": "7"}, "executable": "kestrike", "sha256": "d" * 64,
            "profile": "release", "cargo_profile": {"opt_level": "3", "debug_assertions": False}, "lto": "false",
            "codegen_units": "16",
            "profile_env": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "CARGO_PROFILE_RELEASE_LTO": "false"},
            "rustflags": "-C symbol-mangling-version=v0",
            "target_features": ["neon"], "native_build": ["- pin"]}))
        (evidence / "pins.txt").write_text("- pin\n")
        if callers_ran:
            callers = read_json(verify.CHECKER_JOBS["tag-compare-aarch64"])["callers"]
            (evidence / "callers.txt").write_text("".join(f"test {name} ... ok\n" for name in callers)
                                                  + f"\ntest result: ok. {len(callers)} passed; 0 failed; 0 ignored; 0 measured\n")
            (evidence / "exit.txt").write_text("0\n")
        subprocess.run([sys.executable, str(ROOT / "scripts/scan-tag-compare.py"), "judge", "--evidence", str(evidence),
                        "--revision", REVISION], capture_output=True, check=False)
        return evidence

    def test_a_tag_compare_receipt_credits_its_own_architecture_only_with_the_control_flagged(self):
        evidence = self.tag_compare_evidence("tag", "aarch64-decision", "aarch64-early-return")
        credit = ("credit", "--receipt", str(evidence / "receipt.json"), "--evidence", str(evidence), "--revision", REVISION)
        code, report = self.run_script(*credit, "--job", "tag-compare-aarch64")
        self.assertEqual((code, report["obligations"], report["refusals"]), (0, ["tag-compare-control-flow-aarch64"], []))
        code, report = self.run_script(*credit, "--job", "tag-compare-x86-64")
        self.assertEqual(code, 1)
        self.assertIn("unbound-lane", self.codes(report))
        unflagged = self.tag_compare_evidence("unflagged", "aarch64-decision", "aarch64-decision")
        code, report = self.run_script("credit", "--receipt", str(unflagged / "receipt.json"), "--evidence", str(unflagged),
                                       "--revision", REVISION, "--job", "tag-compare-aarch64")
        self.assertEqual(code, 1)
        self.assertIn("selection-refused", self.codes(report))
        unfolded = self.tag_compare_evidence("unfolded", "aarch64-unfolded", "aarch64-early-return")
        code, report = self.run_script("credit", "--receipt", str(unfolded / "receipt.json"), "--evidence", str(unfolded),
                                       "--revision", REVISION, "--job", "tag-compare-aarch64")
        self.assertEqual(code, 1)
        self.assertIn("selection-refused", self.codes(report))
        stale = self.tag_compare_evidence("stale", "aarch64-decision", "aarch64-early-return", built="0" * 40)
        code, report = self.run_script("credit", "--receipt", str(stale / "receipt.json"), "--evidence", str(stale),
                                       "--revision", REVISION, "--job", "tag-compare-aarch64")
        self.assertEqual((code, report["obligations"]), (1, ["tag-compare-control-flow-aarch64"]))
        self.assertIn("tool-failure", self.codes(report))
        unrun = self.tag_compare_evidence("unrun", "aarch64-decision", "aarch64-early-return", callers_ran=False)
        code, report = self.run_script("credit", "--receipt", str(unrun / "receipt.json"), "--evidence", str(unrun),
                                       "--revision", REVISION, "--job", "tag-compare-aarch64")
        self.assertEqual(code, 1)
        self.assertIn("tool-failure", self.codes(report))
        self.assertIn("no recorded callers' run", json.dumps(report["refusals"]))

    def test_an_empty_catalog_or_a_lane_without_records_is_refused(self):
        refusals = self.admit(lambda c: c.update(records=[]))
        self.assertEqual({r["code"] for r in refusals}, {"uncovered-lane"})
        uncovered = {r["record"] for r in refusals}
        self.assertEqual(uncovered, {"workspace", "campaigns", "search", "fuzz-smoke", "search-nightly", "long-run", "miri", "sweep", "rc11", "verus", "genmc pr", "genmc scheduled", "kani pr", "kani scheduled", "tlc pr", "tlc scheduled", "quint", "fuzz", "isa-x86-64", "isa-aarch64", *verify.TAG_COMPARE, *(f"loom {module}" for module in INVENTORY["loom"])})
        refusals = self.admit(lambda c: c["records"].__delitem__(slice(0, len(c["records"]), 1)) or c["records"].extend(r for r in CATALOG["records"] if r["job"] != "fuzz"))
        self.assertEqual([(r["code"], r["record"]) for r in refusals], [("uncovered-lane", "fuzz")])
        refusals = self.admit(lambda c: c["records"].__delitem__(slice(0, len(c["records"]), 1)) or c["records"].extend(r for r in CATALOG["records"] if r.get("module") != "grace_model"))
        self.assertEqual([(r["code"], r["record"]) for r in refusals], [("uncovered-lane", "loom grace_model")])
        evidence = self.workspace_evidence()
        code, report = self.credit_with_catalog({"baseline": CATALOG["baseline"], "records": []}, evidence, "--job", "workspace")
        self.assertEqual((code, report["obligations"]), (1, []), report)
        self.assertIn("uncovered-lane", self.codes(report))

    def test_the_self_checks_leave_the_step_summary_alone(self):
        summary = self.dir / "summary.md"
        result = subprocess.run(
            [sys.executable, __file__, "VerifyReceipts.test_a_completed_positive_receipt_credits_every_workspace_record"],
            capture_output=True, text=True, check=False, env=dict(os.environ, GITHUB_STEP_SUMMARY=str(summary)),
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertFalse(summary.exists(), summary.read_text() if summary.exists() else "")

    def test_read_only_credit_judges_an_imported_receipt_and_writes_nothing(self):
        evidence = self.workspace_evidence()
        code, _ = self.run_script("receipt", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 0)
        before = sorted(p.name for p in evidence.iterdir())
        summary = self.dir / "summary.md"
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(evidence), "--revision",
                                       REVISION, "--receipt", str(evidence / "receipt.json"), "--read-only",
                                       env=dict(os.environ, GITHUB_STEP_SUMMARY=str(summary)))
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(set(report["obligations"]), {r["id"] for r in CATALOG["records"] if r["job"] == "workspace"})
        self.assertEqual(sorted(p.name for p in evidence.iterdir()), before)
        self.assertNotIn("credit.json", before)
        self.assertFalse(summary.exists())
        result = subprocess.run([sys.executable, str(SCRIPT), "credit", "--job", "workspace", "--evidence",
                                 str(evidence), "--revision", REVISION, "--read-only"],
                                capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 2)
        self.assertIn("--read-only judges an imported receipt", result.stderr)

    def test_credit_appends_its_verdict_to_the_step_summary(self):
        evidence = self.workspace_evidence()
        summary = self.dir / "summary.md"
        env = dict(os.environ, GITHUB_STEP_SUMMARY=str(summary))
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "credit", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION],
            capture_output=True, text=True, check=False, env=env,
        )
        self.assertEqual(result.returncode, 0, result.stdout)
        count = len([r for r in CATALOG["records"] if r["job"] == "workspace"])
        self.assertEqual(summary.read_text(), f"- obligations for workspace: credited {count}\n")
        (evidence / "pins.txt").unlink()
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "credit", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION],
            capture_output=True, text=True, check=False, env=env,
        )
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertEqual(summary.read_text().splitlines()[-1], f"- obligations for workspace: refused missing-provenance unbound-input; {count} judged")

    def test_a_receipt_without_tool_provenance_is_refused(self):
        evidence = self.workspace_evidence()
        for tool in ({"name": "cargo test", "provenance": []}, {"name": "cargo test"}, None):
            result, report = self.credit(evidence, "workspace", tool=tool)
            self.assertEqual(result, 1, (tool, report))
            self.assertEqual(self.codes(report), ["missing-provenance", "unbound-input"], (tool, report))
        result, report = self.credit(evidence, "workspace", tool={"name": "cargo test", "provenance": ["- rustc 1.98.0 (claimed, unpinned)"]})
        self.assertEqual((result, self.codes(report)), (1, ["missing-provenance", "unbound-input"]), report)
        (evidence / "pins.txt").unlink()
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, sorted(set(self.codes(report)))), (1, ["missing-provenance", "unbound-input"]), report)
        self.assertEqual(self.receipt_of(evidence)["tool"]["provenance"], [])

    def test_a_receipt_that_omits_an_input_digest_is_refused(self):
        evidence = self.workspace_evidence()
        code, report = self.run_script("receipt", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 0, report)
        bound = self.receipt_of(evidence)["inputs"]
        for dropped in (set(bound), {"verification/obligations.json"}, {"scripts/test-registry.json"}, {"run.txt"}, {"report.json"}, {"pins.txt"}):
            result, report = self.credit(evidence, "workspace", inputs={k: v for k, v in bound.items() if k not in dropped})
            self.assertEqual(result, 1, (dropped, report))
            self.assertIn("unbound-input", self.codes(report), (dropped, report))
        fuzz = self.dir / "fuzz"
        fuzz.mkdir()
        (fuzz / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(fuzz)
        code, report = self.run_script("receipt", "--job", "fuzz", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual(code, 0, report)
        receipt = self.receipt_of(fuzz)
        for edit in (lambda r: r.pop("inputs"), lambda r: r["inputs"].pop("fuzz.json")):
            judged = copy.deepcopy(receipt)
            edit(judged)
            (fuzz / "judged.json").write_text(json.dumps(judged))
            code, report = self.run_script(
                "credit", "--job", "fuzz", "--evidence", str(self.dir / "elsewhere"), "--revision", REVISION, "--receipt", str(fuzz / "judged.json"),
            )
            self.assertEqual(code, 1, report)
            self.assertIn("unbound-input", self.codes(report), report)
            self.assertEqual(report["obligations"], ["frame-parse-never-panics-and-reencodes"])

    def test_an_imported_cargo_receipt_is_rederived_from_its_evidence(self):
        evidence = self.workspace_evidence()
        code, report = self.run_script("receipt", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 0, report)
        claimed = self.receipt_of(evidence)
        (evidence / "run.txt").write_text("not cargo output\n")
        (evidence / "report.json").write_text('{"code": 4, "credited": false, "reason": "kestrike failed 1 tests", "targets": {}}')
        claimed["inputs"]["run.txt"] = verify.sha256(evidence / "run.txt")
        claimed["inputs"]["report.json"] = verify.sha256(evidence / "report.json")
        path = evidence / "claimed.json"
        path.write_text(json.dumps(claimed))
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION, "--receipt", str(path))
        self.assertEqual(code, 1, report)
        self.assertIn("unbound-input", self.codes(report))
        self.assertTrue(any("differs from the receipt derived" in r["reason"] for r in report["refusals"]), report)
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual(code, 1, report)
        self.assertIn("selection-refused", self.codes(report))
        honest = self.workspace_evidence("honest")
        code, report = self.run_script("receipt", "--job", "workspace", "--evidence", str(honest), "--revision", REVISION)
        self.assertEqual(code, 0, report)
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(honest), "--revision", REVISION, "--receipt", str(honest / "receipt.json"))
        self.assertEqual((code, report["refusals"]), (0, []), report)

    def test_a_receipt_judged_under_another_lane_is_refused(self):
        workspace = self.workspace_evidence()
        loom = self.loom_evidence("credit_model")
        for evidence, args in ((workspace, ["--job", "workspace"]), (loom, ["--job", "loom", "--module", "credit_model"])):
            code, report = self.run_script("receipt", *args, "--evidence", str(evidence), "--revision", REVISION)
            self.assertEqual(code, 0, report)
        for evidence, args in (
            (workspace, ["--job", "fuzz"]),
            (workspace, ["--job", "loom", "--module", "credit_model"]),
            (loom, ["--job", "loom", "--module", "grace_model"]),
            (loom, ["--job", "workspace"]),
        ):
            code, report = self.run_script(
                "credit", *args, "--evidence", str(evidence), "--revision", REVISION, "--receipt", str(evidence / "receipt.json"),
            )
            self.assertEqual(code, 1, (args, report))
            self.assertIn("unbound-lane", self.codes(report), (args, report))
        code, report = self.run_script(
            "credit", "--job", "loom", "--module", "credit_model", "--evidence", str(loom), "--revision", REVISION, "--receipt", str(loom / "receipt.json"),
        )
        self.assertEqual((code, report["refusals"]), (0, []), report)

    def test_a_timeout_a_skip_a_tool_failure_and_a_raw_failed_line_refuse_from_the_evidence(self):
        control = CATALOG["records"][ORACLE_RECORD]["controls"][0]["test"]
        timed_out = self.workspace_evidence("timeout", exit_code=124)
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(timed_out), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        self.assertIn("timeout", self.codes(report))
        cancelled = self.workspace_evidence("cancelled", extra_output="##[error]The operation was canceled.\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(cancelled), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        skipped = self.dir / "skipped"
        skipped.mkdir()
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(skipped), "--revision", REVISION)
        self.assertEqual((code, report["completion"], self.codes(report)), (1, "skipped", ["missing-provenance", "missing-result", "skipped", "zero-executions"]), report)
        failed_setup = self.dir / "setup"
        failed_setup.mkdir()
        (failed_setup / "failure.txt").write_text("check failed; see check.txt in the evidence\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(failed_setup), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "tool failure"), report)
        self.assertIn("tool-failure", self.codes(report))
        self.assertIn("failure.txt", self.receipt_of(failed_setup)["inputs"])
        (failed_setup / "failure.txt").write_text("another failure\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(failed_setup), "--revision", REVISION, "--receipt", str(failed_setup / "receipt.json"))
        self.assertIn("unbound-input", self.codes(report))
        (failed_setup / "exit.txt").write_text("124\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(failed_setup), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        self.assertEqual(self.receipt_of(failed_setup)["detail"], "another failure")
        summary_failed = self.workspace_evidence("summary-failed")
        (summary_failed / "failure.txt").write_text("rust-lane.sh failed at line 300: python3 - ...\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(summary_failed), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "tool failure"), report)
        self.assertEqual(self.codes(report), ["tool-failure"])
        self.assertIn("line 300", self.receipt_of(summary_failed)["detail"])
        failing = self.workspace_evidence("failed", failed=(control,), exit_code=101)
        (failing / "failure.txt").write_text("rust-lane.sh failed at line 146: python3 scripts/select-tests.py run --cfg ordinary\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(failing), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "completed"), report)
        self.assertLessEqual({"raw-failed", "selection-refused"}, set(self.codes(report)))
        self.assertNotIn("tool-failure", self.codes(report))
        self.assertIn("failed 1 tests", next(r["reason"] for r in report["refusals"] if r["code"] == "selection-refused"))
        unreadable = self.workspace_evidence("unreadable")
        (unreadable / "report.json").write_text('{"code": 2, "credited": false, "reason": "unreadable inventory", "targets": {}}')
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(unreadable), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "tool failure"), report)
        self.assertNotIn("missing-result", self.codes(report))
        malformed = self.workspace_evidence("malformed")
        (malformed / "run.txt").write_text(f"{HEADER}\ntest result: ok. 2 passed; 0 failed\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(malformed), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "tool failure"), report)
        killed = self.workspace_evidence("killed-malformed", exit_code=124)
        (killed / "run.txt").write_text(f"{HEADER}\ntest result: ok. 2 passed; 0 failed\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(killed), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        (killed / "exit.txt").unlink()
        (killed / "report.json").unlink()
        (killed / "run.txt").write_text(f"{HEADER}\ntest a::b ... ok\n##[error]The operation was canceled.\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(killed), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        unjudged = self.workspace_evidence("unjudged")
        (unjudged / "report.json").unlink()
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(unjudged), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "tool failure"), report)

    def test_an_interrupted_lane_is_a_timeout_and_a_failed_fuzz_setup_is_a_tool_failure(self):
        interrupted = self.workspace_evidence("interrupted", exit_code=143)
        (interrupted / "run.txt").write_text(f"{HEADER}\ntest a::b ... ok\n")
        (interrupted / "report.json").unlink()
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(interrupted), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        self.assertIn("timeout", self.codes(report))
        self.assertEqual(self.receipt_of(interrupted)["bounds"]["exit"], 143)
        early = self.dir / "early"
        early.mkdir()
        (early / "exit.txt").write_text("143\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(early), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        (early / "exit.txt").write_text("130\n")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(early), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)
        fuzz_setup = self.dir / "fuzz-setup"
        fuzz_setup.mkdir()
        (fuzz_setup / "failure.txt").write_text("toolchains failed; see toolchains.txt in the evidence\n")
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz_setup), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "tool failure"), report)
        self.assertIn("tool-failure", self.codes(report))
        (fuzz_setup / "exit.txt").write_text("143\n")
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz_setup), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "timeout"), report)

    def test_a_defect_receipt_credits_only_its_named_violation(self):
        catalog = {"baseline": CATALOG["baseline"], "records": [{
            "id": "grace-control", "property": "#8 P-E-122", "transition": "t", "invariant": "i", "job": "loom",
            "module": "grace_model", "tests": [],
            "controls": [{"test": "storage::grace_model::negative_control_an_uncharged_busy_attempt_fails", "violation": "protection violated"}],
            "reference": "r",
        }]}
        receipt = {
            "job": "loom", "module": "grace_model", "revision": REVISION, "inputs": verify.committed_inputs(),
            "tool": {"name": "loom", "provenance": ["- loom v0.7.2"]},
            "completion": "violation", "violation": "protection violated",
            "selection": {"credited": True, "cfg": "loom"}, "executions": 1, "executed": [], "failed": [],
        }
        records, refusals = verify.credit(catalog, receipt, "loom", "grace_model", REVISION, self.dir, INVENTORY)
        self.assertEqual(([r["id"] for r in records], refusals), (["grace-control"], []))
        receipt["violation"] = "a park lost its bit"
        _, refusals = verify.credit(catalog, receipt, "loom", "grace_model", REVISION, self.dir, INVENTORY)
        self.assertEqual([r["code"] for r in refusals], ["wrong-violation"])
        receipt.update(completion="tool failure", detail="the checker could not parse the model")
        _, refusals = verify.credit(catalog, receipt, "loom", "grace_model", REVISION, self.dir, INVENTORY)
        self.assertEqual([r["code"] for r in refusals], ["tool-failure", "missing-result"])
        receipt.update(completion="completed", executions=0)
        _, refusals = verify.credit(catalog, receipt, "loom", "grace_model", REVISION, self.dir, INVENTORY)
        self.assertEqual({r["code"] for r in refusals}, {"zero-executions", "missing-result", "unbound-input", "selection-refused"})
        receipt.update(completion="violation", executions=1, violation="protection violated")
        catalog["records"][0]["tests"] = ["storage::grace_model::pinned_readers_never_observe_a_released_anchor_or_a_reused_slot"]
        _, refusals = verify.credit(catalog, receipt, "loom", "grace_model", REVISION, self.dir, INVENTORY)
        self.assertEqual([r["code"] for r in refusals], ["missing-result", "wrong-violation"])

    def test_a_campaign_failure_is_a_violation_named_by_its_retained_files(self):
        """The campaign run leaves a failure's files in campaign-artifacts/; the wrong-byte control's
        intentional crash in campaign-control/ is not a violation."""
        fuzz = self.dir / "fuzz"
        (fuzz / "campaign-artifacts").mkdir(parents=True)
        (fuzz / "campaign-control").mkdir()
        (fuzz / "fuzz.json").write_text('{"seeds": 22, "runs": 184733, "seconds": 61}')
        (fuzz / "campaign-control" / "first-failure.input").write_bytes(b"planted")
        failure = "the campaign fuzz run exited 77; its first failure is in campaign-artifacts/"
        self.assertEqual(verify.fuzz_completion(fuzz, failure, 77, FUZZ_ROWS), ("tool failure", failure))
        for name in ("first-failure.input", "first-failure.claim", "crash-0f"):
            (fuzz / "campaign-artifacts" / name).write_bytes(b"x")
        self.assertEqual(
            verify.fuzz_completion(fuzz, failure, 77, FUZZ_ROWS),
            ("violation", "crash inputs ['crash-0f', 'first-failure.claim', 'first-failure.input']"),
        )
        (fuzz / "artifacts").mkdir()
        (fuzz / "artifacts" / "crash-aa").write_bytes(b"x")
        self.assertEqual(
            verify.fuzz_completion(fuzz, failure, 77, FUZZ_ROWS),
            ("violation", "crash inputs ['crash-aa', 'crash-0f', 'first-failure.claim', 'first-failure.input']"),
        )

    def test_a_slow_unit_is_a_timing_note_and_leaves_a_passing_run_completed(self):
        """libFuzzer writes an input past -report_slow_units as slow-unit-<sha> under -artifact_prefix and
        keeps running; the lane exits 0 and the receipt stays completed."""
        fuzz = self.dir / "fuzz"
        (fuzz / "campaign-artifacts").mkdir(parents=True)
        (fuzz / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(fuzz)
        (fuzz / "campaign-artifacts" / "slow-unit-0f").write_bytes(b"x")
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS), ("completed", None))
        (fuzz / "campaign-artifacts" / "crash-0a").write_bytes(b"x")
        self.assertEqual(verify.fuzz_completion(fuzz, None, 77, FUZZ_ROWS), ("violation", "crash inputs ['crash-0a']"))

    def test_a_fuzz_run_without_its_campaign_record_did_not_finish(self):
        """The frame run records its executions before the campaign runs, so a run that ends between
        them has runs and no campaign record; it completed nothing."""
        fuzz = self.dir / "fuzz"
        fuzz.mkdir()
        (fuzz / "fuzz.json").write_text('{"seeds": 22, "runs": 184733, "seconds": 61}')
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS), ("tool failure", "the campaign run did not finish"))
        (fuzz / "fuzz.json").write_text(
            '{"seeds": 22, "runs": 184733, "seconds": 61, "campaign": {"seeds": 4, "runs": 5832, "seconds": 121}}'
        )
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS), ("tool failure", "the parser runs did not finish"))
        parser = '{"seeds": 22, "runs": 40383, "seconds": 61}'
        (fuzz / "fuzz.json").write_text(
            '{"seeds": 22, "runs": 184733, "seconds": 61, "campaign": {"seeds": 4, "runs": 5832, "seconds": 121}, '
            f'"parsers": {{"record": {parser}}}}}'
        )
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS), ("tool failure", "the parser runs did not finish"))
        (fuzz / "fuzz.json").write_text(
            '{"seeds": 22, "runs": 184733, "seconds": 61, "campaign": {"seeds": 4, "runs": 5832, "seconds": 121}, '
            f'"parsers": {{"record": {parser}, "wire": {parser}}}}}'
        )
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS),
                         ("tool failure", "unmet fuzz checkpoints: " + " | ".join(
                             f"{target} reports no {list(verify.FUZZ_FIELDS)} counts" for target in ("campaign", "record", "wire"))))
        (fuzz / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(fuzz)
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS), ("completed", None))

    def test_a_zero_input_fuzz_target_blocks_its_row_and_the_lane(self):
        """A target that ran its seeds and libFuzzer's empty input and nothing past them earns no credit, and
        the completion names each blocked row; the smoke lane judges its own rows."""
        fuzz = self.dir / "fuzz"
        fuzz.mkdir()
        for lane in ("fuzz", "fuzz-smoke"):
            rows = select.load_inventory(select.INVENTORY)["qualified"][lane]["rows"]
            names = {row["target"]: row["id"] for row in rows}
            for target, edit in (("frame", lambda r: r.update(runs=r["seeds"] + 1)),
                                 ("campaign", lambda r: r["campaign"].update(runs=0)),
                                 ("wire", lambda r: r["parsers"]["wire"].update(runs=r["parsers"]["wire"]["seeds"]))):
                with self.subTest(lane=lane, target=target):
                    record = copy.deepcopy(COMPLETED_FUZZ)
                    edit(record)
                    (fuzz / "fuzz.json").write_text(json.dumps(record))
                    completion, detail = verify.fuzz_completion(fuzz, None, 0, rows)
                    self.assertEqual(completion, "tool failure")
                    self.assertEqual(detail, f"blocked fuzz rows: {names[target]} ran 0 inputs past its seeds, declared at least 1")
            (fuzz / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
            fuzz_logs(fuzz)
            self.assertEqual(verify.fuzz_completion(fuzz, None, 0, rows), ("completed", None))
        record = copy.deepcopy(COMPLETED_FUZZ)
        record["campaign"]["runs"] = 0
        (fuzz / "fuzz.json").write_text(json.dumps(record))
        (fuzz / "pins.txt").write_text("- cargo-fuzz 0.13.2; host Linux\n")
        code, report = self.run_script("credit", "--job", "fuzz-smoke", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual((code, report["completion"], self.codes(report)), (1, "tool failure", ["tool-failure"]), report)
        self.assertEqual(report["obligations"], ["fuzz-smoke-runs-every-target-past-its-seeds"])

    def test_fuzz_replay_holds_the_worker_floor_the_row_budget_and_the_counts_shape(self):
        """Smoke-length evidence credits fuzz-smoke and not fuzz; a worker target must report every count, execute past
        its seeds and pass no more than it executed; a counts line holds exactly the worker's fields, so it cannot
        stand in for libFuzzer's seeds, runs or seconds, a malformed count is no count, and a long word run reads in
        linear time; each seed pass must pass every seed."""
        fuzz = self.dir / "fuzz"
        fuzz.mkdir()
        smoke = copy.deepcopy(COMPLETED_FUZZ)
        smoke.update(seconds=11)
        smoke["campaign"]["seconds"] = 21
        for run in smoke["parsers"].values():
            run["seconds"] = 11
        (fuzz / "fuzz.json").write_text(json.dumps(smoke))
        fuzz_logs(fuzz, smoke)
        smoke_rows = select.load_inventory(select.INVENTORY)["qualified"]["fuzz-smoke"]["rows"]
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, smoke_rows), ("completed", None))
        completion, detail = verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS)
        self.assertEqual(completion, "tool failure")
        self.assertIn("frame-fuzz ran 11 seconds, declared at least 60", detail)
        self.assertIn("campaign-fuzz ran 21 seconds, declared at least 120", detail)
        for name, edit, reason in (
                ("no executed count", lambda r: r["campaign"].pop("executed"), "campaign reports no ['executed'] counts"),
                ("executed only the seeds", lambda r: r["parsers"]["wire"].update(executed=10), "wire executed 10 inputs, not past its 9 seeds"),
                ("more generated passes than passes", lambda r: r["campaign"].update(nonseed_pass=5001), "campaign reports 5001 generated passes, 5000 passes"),
                ("more passes than executed", lambda r: r["parsers"]["record"].update(**{"pass": 50000}), "record reports 900 generated passes, 50000 passes")):
            with self.subTest(name):
                record = copy.deepcopy(COMPLETED_FUZZ)
                edit(record)
                (fuzz / "fuzz.json").write_text(json.dumps(record))
                fuzz_logs(fuzz, record)
                completion, detail = verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS)
                self.assertEqual(completion, "tool failure")
                self.assertIn(reason, detail)
        (fuzz / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(fuzz)
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS), ("completed", None))
        line = (fuzz / "campaign.txt").read_text().splitlines()[-1]
        for name, text in (("a counts line naming runs", line + " runs=5832"),
                           ("a fractional failure", line.replace("failure=0", "failure=0.5")),
                           ("a repeated field", line.replace(" failure=0", " failure=1 failure=0")),
                           ("a long word run", "fuzz: campaign " + "x" * 400_000)):
            with self.subTest(name):
                fuzz_logs(fuzz)
                with (fuzz / "campaign.txt").open("a") as log:
                    log.write(text + "\n")
                started = time.monotonic()
                completion, detail = verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS)
                self.assertLess(time.monotonic() - started, 2)
                self.assertEqual(completion, "tool failure")
                self.assertIn("campaign.txt shows None", detail)
        for name, text in (("a missing seed pass", None), ("a seed that failed", "executed=9 pass=8"), ("too few seeds", "executed=8 pass=8")):
            with self.subTest(name):
                fuzz_logs(fuzz)
                seeded = fuzz / "record-seeded.txt"
                if text is None:
                    seeded.unlink()
                else:
                    seeded.write_text(re.sub(r"executed=\d+ pass=\d+", text, seeded.read_text()))
                completion, detail = verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS)
                self.assertEqual(completion, "tool failure")
                self.assertIn("record-seeded.txt shows", detail)

    def test_a_worker_target_without_a_generated_pass_blocks_the_lane(self):
        """The record carries each worker target's checkpoint count, and the completion judges it itself: the
        campaign and each parser need a positive count of generated passes; a record lacking one earned no credit
        whatever its executions."""
        fuzz = self.dir / "fuzz"
        fuzz.mkdir()
        cases = (
            ("the campaign at zero", lambda r: r["campaign"].update(nonseed_pass=0), "campaign"),
            ("the campaign count missing", lambda r: r["campaign"].pop("nonseed_pass"), "campaign"),
            ("a parser at zero", lambda r: r["parsers"]["wire"].update(nonseed_pass=0), "wire"),
            ("a parser count missing", lambda r: r["parsers"]["record"].pop("nonseed_pass"), "record"),
            ("a campaign count that is true", lambda r: r["campaign"].update(nonseed_pass=True), "campaign"),
            ("a parser count that is true", lambda r: r["parsers"]["wire"].update(nonseed_pass=True), "wire"),
        )
        for name, edit, target in cases:
            with self.subTest(name):
                record = copy.deepcopy(COMPLETED_FUZZ)
                edit(record)
                (fuzz / "fuzz.json").write_text(json.dumps(record))
                completion, detail = verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS)
                self.assertEqual(completion, "tool failure")
                self.assertEqual(detail, f"fuzz.json's {target} counts ['nonseed_pass'] are no integers from 0 below {verify.FUZZ_COUNT}"
                                 if "true" in name else f"unmet fuzz checkpoints: {target} reports no ['nonseed_pass'] counts"
                                 if "missing" in name else f"unmet fuzz checkpoints: no generated input passed the oracle for {target}")
        record = copy.deepcopy(COMPLETED_FUZZ)
        record["campaign"]["nonseed_pass"] = 0
        record["parsers"]["record"]["nonseed_pass"] = 0
        (fuzz / "fuzz.json").write_text(json.dumps(record))
        self.assertEqual(
            verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS),
            ("tool failure", "unmet fuzz checkpoints: no generated input passed the oracle for campaign"
             " | no generated input passed the oracle for record"),
        )
        (fuzz / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(fuzz)
        self.assertEqual(verify.fuzz_completion(fuzz, None, 0, FUZZ_ROWS), ("completed", None))

    def test_a_parser_failure_is_a_violation_named_by_its_retained_files(self):
        """A parser target's failure leaves its files in TARGET-artifacts/, which the completion scans."""
        fuzz = self.dir / "fuzz"
        for target in ("record", "wire"):
            (fuzz / f"{target}-artifacts").mkdir(parents=True)
        (fuzz / "wire-artifacts" / "first-failure.input").write_bytes(b"x")
        failure = "the wire fuzz run exited 77; its first failure is in wire-artifacts/"
        self.assertEqual(
            verify.fuzz_completion(fuzz, failure, 77, FUZZ_ROWS), ("violation", "crash inputs ['first-failure.input']")
        )

    def test_the_fuzz_lane_credits_a_nonzero_run_count_without_crash_inputs(self):
        fuzz = self.dir / "fuzz"
        fuzz.mkdir()
        (fuzz / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(fuzz)
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual((code, self.codes(report)), (1, ["missing-provenance", "unbound-input"]), report)
        (fuzz / "pins.txt").write_text("- cargo-fuzz 0.13.2; host Linux\n")
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual((code, report["refusals"], report["executions"]), (0, [], 184733), report)
        self.assertEqual(report["obligations"], ["frame-parse-never-panics-and-reencodes"])
        (fuzz / "fuzz.json").write_text('{"seeds": 22}')
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "tool failure"), report)
        (fuzz / "exit.txt").write_text("124\n")
        (fuzz / "failure.txt").write_text("the fuzz run exited 124; crash inputs are in artifacts/\n")
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual((code, report["completion"], self.codes(report)), (1, "timeout", ["timeout", "zero-executions"]), report)
        (fuzz / "exit.txt").unlink()
        (fuzz / "failure.txt").unlink()
        (fuzz / "fuzz.json").write_text(json.dumps({**COMPLETED_FUZZ, "runs": 0}))
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual((code, self.codes(report)), (1, ["tool-failure", "zero-executions"]), report)
        (fuzz / "fuzz.json").write_text('{"seeds": 22, "runs": 9, "seconds": 61}')
        (fuzz / "artifacts").mkdir()
        (fuzz / "artifacts" / "crash-0a").write_bytes(b"\x00")
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(fuzz), "--revision", REVISION)
        self.assertEqual((code, report["completion"], self.codes(report)), (1, "violation", ["wrong-violation"]), report)
        empty = self.dir / "fuzz-skipped"
        empty.mkdir()
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(empty), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (1, "skipped"), report)

    def test_an_unreadable_receipt_or_a_bad_argument_is_a_crash_or_usage_error(self):
        broken = self.dir / "broken.json"
        broken.write_text("{")
        code, report = self.run_script("credit", "--job", "workspace", "--evidence", str(self.dir), "--revision", REVISION, "--receipt", str(broken))
        self.assertEqual((code, report["credited"]), (2, False), report)
        self.assertIn("crash", report)
        receipt = self.dir / "checker.json"
        receipt.write_text(json.dumps({
            "job": "fuzz", "revision": REVISION, "inputs": verify.committed_inputs(),
            "tool": {"name": "checker", "provenance": ["- checker 1.0"]},
            "completion": "exhausted", "detail": "state limit", "executions": 0,
        }))
        code, report = self.run_script("credit", "--job", "fuzz", "--evidence", str(self.dir / "absent"), "--revision", REVISION, "--receipt", str(receipt))
        self.assertEqual((code, self.codes(report)), (1, ["exhausted", "unbound-input", "zero-executions"]), report)
        self.assertTrue((self.dir / "absent" / "credit.json").exists())
        result = subprocess.run([sys.executable, str(SCRIPT), "credit", "--job", "loom", "--evidence", str(self.dir)], capture_output=True, text=True, check=False)
        self.assertEqual(result.returncode, 2)
        self.assertIn("needs --module", result.stderr)

    def test_the_receipt_command_writes_the_receipt_and_judges_nothing(self):
        evidence = self.workspace_evidence("receipt-only", exit_code=124)
        code, report = self.run_script("receipt", "--job", "workspace", "--evidence", str(evidence), "--revision", REVISION)
        self.assertEqual((code, report["completion"]), (0, "timeout"), report)
        self.assertTrue((evidence / "receipt.json").exists())
        with mock.patch.object(verify, "admit", side_effect=AssertionError("receipt must not admit")), \
                mock.patch.object(verify, "census_judgment", side_effect=AssertionError("receipt must not judge the census")), \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(verify.main(["receipt", "--job", "workspace", "--evidence", str(evidence),
                                          "--revision", REVISION]), 0)



# The identity the workflow passes the aggregate: the checked-out revision, the run and its attempt.
RUN = "7"
IDENTITY = ("--revision", REVISION, "--run", RUN, "--run-attempt", "1")


def expected(attempt="1"):
    return {"revision": REVISION, "run": RUN, "attempt": attempt}


select_fixture = load("test_select_tests", ROOT / "scripts/test-select-tests.py")
REJUDGED_LANE = "search-nightly"
REJUDGED_ROW = "fleet-scheduled-roots"
MEMBER_LINE = "fleet: scheduled zone loss root 2: pass"
WITNESS_LINE = next(line for line in select_fixture.ROW_LINES[REJUDGED_ROW]
                    if line.startswith("fleet: scheduled zone: "))
# The witness pattern `REJUDGED_ROW` declares for `WITNESS_LINE`. The judge matches a row's patterns among the lines of
# the row's own tests, so it names this pattern when the line is gone, whatever another row's pattern matches.
WITNESS = next(witness for row in INVENTORY["qualified"][REJUDGED_LANE]["rows"] if row["id"] == REJUDGED_ROW
               for witness in row.get("witnesses", []) if re.search(witness, WITNESS_LINE))


def miri_control_log(control, diagnostic=True, failed=True):
    """A `cargo miri test` log of one inventory control's run: the interpreter's error naming the control's
    diagnostic unless `diagnostic` is false, then cargo's line for a failed test executable unless `failed` is false."""
    found = f"error: Undefined Behavior: {control['diagnostic']} at alloc1\n" if diagnostic else "error: aborting\n"
    tail = "\nerror: test failed, to rerun pass `-p kestrike --lib`\n" if failed else ""
    return f"running 1 test\ntest {control['test']} ... {found}{tail}"


def qualified_evidence(evidence, lane, ran=None, drop=None):
    """Write qualified test lane `lane`'s evidence into the new directory `evidence`: its listings, a run that
    executes `ran` (the lane's selection by default) with every row's lines, its exit code, its pins and the report
    `select-tests.py run` writes for them. `drop` then removes that line from `run.txt`, so the report is stale
    against the run beside it. Return the report."""
    evidence.mkdir()
    header = select_fixture.QUALIFIED_HEADERS[lane]
    selection = select.selection_of(INVENTORY["qualified"][lane])
    ran = selection if ran is None else list(ran)
    lines = [line for row in INVENTORY["qualified"][lane]["rows"] for line in select_fixture.ROW_LINES[row["id"]]]
    filtered = len(select_fixture.QUALIFIED_LISTED[lane]) - len(ran)
    run = (f"{header}\n\nrunning {len(ran)} tests\n" + select_fixture.placed_outcomes(lane, ran, lines)
           + f"\n{summary(len(ran), 0, 0, filtered)}\n")
    (evidence / "list.txt").write_text(select_fixture.listing(select_fixture.QUALIFIED_LISTED[lane], header))
    (evidence / "ignored.txt").write_text(select_fixture.listing(select_fixture.QUALIFIED_IGNORED[lane], header))
    (evidence / "run.txt").write_text(run)
    (evidence / "exit.txt").write_text("0\n")
    (evidence / "pins.txt").write_text("- rustc 1.99.0 (b940084d7 2026-09-28)\n")
    common = ["--cfg", "qualified", "--module", lane, "--list", str(evidence / "list.txt"), "--ignored", str(evidence / "ignored.txt")]
    report, _ = select.verdict(["run", *common, "--output", str(evidence / "run.txt"), "--exit", "0"])
    (evidence / "report.json").write_text(json.dumps(report, sort_keys=True) + "\n")
    if drop is not None:
        if f"{drop}\n" not in run:
            raise AssertionError(f"the {lane} run prints no line {drop!r}")
        (evidence / "run.txt").write_text(run.replace(f"{drop}\n", ""))
    return report


COMPLETE = Path(tempfile.mkdtemp(prefix="kestrike-complete-"))
atexit.register(shutil.rmtree, COMPLETE, ignore_errors=True)


def complete_evidence(job, module=None):
    """Return a directory of evidence that credits lane `job` (and Loom `module`), written once a process by the
    `VerifyReceipts` builders, which run `select-tests.py` on it as the lane does."""
    return built_evidence(job, module)


@functools.cache
def built_evidence(job, module):
    builder = VerifyReceipts("test_the_committed_catalog_is_admitted_and_covers_every_lane")
    builder.dir = COMPLETE
    name = f"{job}-{module}" if module else job
    build = {"workspace": lambda: builder.workspace_evidence(name), "loom": lambda: builder.loom_evidence(module, name=name),
             "miri": lambda: builder.miri_evidence(name), "sweep": lambda: builder.sweep_evidence(name),
             "asan": lambda: builder.asan_evidence(name), "qemu": lambda: builder.qemu_evidence(name)}[job]
    return build()


def lane_receipt(job, module, evidence):
    """The receipt `verify-receipts.py receipt` writes for `evidence` under run 7, attempt 1."""
    with mock.patch.dict(os.environ, {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}):
        return verify.build_receipt(select, job, module, evidence, REVISION)


scan_barriers = load("scan_barriers", ROOT / "scripts/scan-barriers.py")
NOP_WORD, ISH_WORD = 0xD503201F, 0xD5033BBF


def barrier_extents(credited=True):
    """An extents record of every declared barrier site: each extent holds a `DMB ISH`, the first one a `NOP` in its
    place when `credited` is false."""
    sites = read_json(verify.BARRIERS)["sites"]
    return {"machine": "aarch64", "sha256": "e" * 64, "sites": {
        site["site"]: {"address": hex(0x1000 + 16 * index), "size": 8, "calls": [],
                       "words": [f"{NOP_WORD:#010x}", f"{(ISH_WORD if credited or index else NOP_WORD):#010x}"]}
        for index, site in enumerate(sites)}}


def barrier_evidence(path, credited=True):
    """Write the barrier lane's evidence into the new directory `path`: `barrier_extents(credited)`, the report
    `scan-barriers.py` judges from it under run 7, attempt 1, the build identity the report embeds and the pins."""
    path.mkdir()
    extents = barrier_extents(credited)
    _, sites, passed = scan_barriers.judge(extents, read_json(verify.BARRIERS)["sites"])
    ci = {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": "barriers"}
    identity = {"revision": REVISION, "ci": dict(ci), "executable": "/build/kestrike-1", "sha256": extents["sha256"]}
    report = {"credited": passed, "sha256": extents["sha256"], "sites": sites, "ci": dict(ci), "identity": identity,
              "executable": identity["executable"], "machine": "aarch64"}
    (path / "extents.json").write_text(json.dumps(extents, indent=2, sort_keys=True) + "\n")
    (path / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
    (path / "identity.json").write_text(json.dumps(identity, indent=2) + "\n")
    (path / "pins.txt").write_text("- rustc 1.99.0 (b940084d7 2026-09-28)\n")
    callers = read_json(verify.BARRIERS)["callers"]
    (path / "callers.txt").write_text(f"\nrunning {len(callers)} tests\n" + "".join(f"test {name} ... ok\n" for name in callers)
                                      + f"\ntest result: ok. {len(callers)} passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.01s\n")
    (path / "exit.txt").write_text("0\n")
    return report


class BarrierRejudge(unittest.TestCase):
    """Credit of the barrier lane judges its bound extents record again with `scan-barriers.py`'s judgment and refuses
    a saved positive report that disagrees, on the direct path, the import path and aggregation."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-barriers-")
        self.addCleanup(self.temp.cleanup)
        self.lanes = Path(self.temp.name) / "lanes"
        self.lanes.mkdir()
        self.path = self.lanes / "evidence-barriers-7-1"

    def stale(self):
        """Write credited evidence, then replace its extents record with one whose first site has no barrier, so the
        saved report that says credited is stale against the extents beside it."""
        barrier_evidence(self.path)
        (self.path / "extents.json").write_text(json.dumps(barrier_extents(credited=False)))

    def run_script(self, *args):
        return credit_in_process(*args)

    def credit(self, *extra):
        return self.run_script("credit", "--job", "barriers", "--evidence", str(self.path), "--revision", REVISION, *extra)

    def aggregate(self):
        with mock.patch.object(verify, "FAST_JOBS", (*verify.FAST_JOBS, "barriers")), \
                mock.patch.object(verify, "PENDING_JOBS", {k: v for k, v in verify.PENDING_JOBS.items() if k != "barriers"}):
            _, entries, _ = verify.aggregate(self.lanes, "pull_request", expected(), INVENTORY)
        return next(entry for entry in entries if entry["lane"] == "barriers")

    def codes(self, report):
        return {refusal["code"] for refusal in report["refusals"]}

    def test_a_report_of_another_or_no_machine_is_a_scan_mismatch(self):
        """The scan report's machine is one of the fields judged again from the extents record, so a report naming
        another machine, or none, is raw-scan-mismatch."""
        for name, machine in (("another machine", "x86_64"), ("no machine", None)):
            with self.subTest(name):
                shutil.rmtree(self.path, ignore_errors=True)
                report = barrier_evidence(self.path)
                report.pop("machine") if machine is None else report.update(machine=machine)
                (self.path / "report.json").write_text(json.dumps(report))
                code, result = self.credit()
                self.assertEqual(code, 1, result)
                self.assertIn("raw-scan-mismatch", self.codes(result))

    def test_a_failed_or_missing_callers_run_refuses_on_each_path(self):
        """The lane scans only after the declared callers pass, so a caller run that exited nonzero, lacks a caller's
        ok line or is missing refuses the barrier lane on direct credit, import and aggregation."""
        callers = read_json(verify.BARRIERS)["callers"]
        for name, damage in (("a nonzero exit", lambda path: (path / "exit.txt").write_text("101\n")),
                             ("a caller that did not pass", lambda path: (path / "callers.txt").write_text(
                                 (path / "callers.txt").read_text().replace(f"test {callers[0]} ... ok", f"test {callers[0]} ... FAILED"))),
                             ("no callers' run", lambda path: (path / "callers.txt").unlink())):
            with self.subTest(name):
                shutil.rmtree(self.path, ignore_errors=True)
                barrier_evidence(self.path)
                code, report = self.credit()
                self.assertEqual(code, 0, report)
                damage(self.path)
                code, report = self.credit()
                self.assertEqual(code, 1, report)
                self.assertIn("raw-failed", self.codes(report))
                code, report = self.credit("--receipt", str(self.path / "receipt.json"), "--read-only")
                self.assertIn("raw-failed", self.codes(report))
                self.assertIn("raw-failed", self.aggregate()["reason"])

    def test_a_malformed_derived_ci_or_a_null_receipt_refuses_only_the_barrier_lane(self):
        """A build identity whose ci is no object makes the derived receipt malformed: aggregation refuses the barrier
        artifact and the direct path refuses it without a write; a receipt.json holding null is no absent receipt."""
        barrier_evidence(self.path)
        report, identity = read_json(self.path / "report.json"), read_json(self.path / "identity.json")
        identity["ci"] = "x"
        (self.path / "identity.json").write_text(json.dumps(identity))
        (self.path / "report.json").write_text(json.dumps({**report, "ci": "x", "identity": identity}))
        entry = self.aggregate()
        self.assertIn("derived from the barrier lane's evidence", entry["reason"])
        code, report = self.credit()
        self.assertEqual(code, verify.CRASHED, report)
        self.assertFalse((self.path / "receipt.json").exists())
        shutil.rmtree(self.path)
        barrier_evidence(self.path)
        self.assertEqual(self.credit()[0], 0)
        self.assertIsNone(self.aggregate()["reason"])
        (self.path / "receipt.json").write_text("null\n")
        self.assertIn("unbound-input", self.aggregate()["reason"])

    def test_a_saved_scan_report_or_receipt_that_differs_from_the_derived_one_by_type_alone_is_refused(self):
        """`1` for `true` and `4.0` for `4` are equal under `==` and are other JSON values: a saved report whose
        `credited` is `1` is `raw-scan-mismatch`, and a saved receipt whose count is a float is `unbound-input` at
        aggregation."""
        report = barrier_evidence(self.path)
        self.assertIs(report["credited"], True)
        (self.path / "report.json").write_text(json.dumps({**report, "credited": 1}, indent=2, sort_keys=True) + "\n")
        code, result = self.credit()
        self.assertEqual((code, self.codes(result)), (verify.REFUSED, {"raw-scan-mismatch"}), result)
        self.assertIn("in ['credited']", result["refusals"][0]["reason"])
        (self.path / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
        self.assertEqual(self.credit()[0], verify.ADMITTED)
        self.assertIsNone(self.aggregate()["reason"])
        receipt = read_json(self.path / "receipt.json")
        self.assertIs(type(receipt["executions"]), int)
        (self.path / "receipt.json").write_text(json.dumps({**receipt, "executions": float(receipt["executions"])}))
        self.assertEqual(self.aggregate()["reason"], "credit refused: ['unbound-input']")

    def test_a_scan_judged_again_from_its_extents_credits_on_each_path(self):
        barrier_evidence(self.path)
        code, report = self.credit()
        self.assertEqual((code, report["refusals"]), (verify.ADMITTED, []), report)
        receipt = read_json(self.path / "receipt.json")
        self.assertEqual(receipt["executed"], sorted(site["site"] for site in read_json(verify.BARRIERS)["sites"]))
        self.assertIn("extents.json", receipt["inputs"])
        code, report = self.credit("--receipt", str(self.path / "receipt.json"), "--read-only")
        self.assertEqual((code, report["refusals"]), (verify.ADMITTED, []), report)
        self.assertIsNone(self.aggregate()["reason"])

    def test_a_stale_credited_scan_report_is_refused_on_the_direct_path(self):
        self.stale()
        code, report = self.credit()
        self.assertEqual(code, verify.REFUSED)
        self.assertEqual(self.codes(report), {"raw-scan-mismatch"}, report)

    def test_a_stale_credited_scan_report_is_refused_on_import(self):
        barrier_evidence(self.path)
        self.assertEqual(self.credit()[0], verify.ADMITTED)
        (self.path / "extents.json").write_text(json.dumps(barrier_extents(credited=False)))
        code, report = self.credit("--receipt", str(self.path / "receipt.json"), "--read-only")
        self.assertEqual(code, verify.REFUSED)
        self.assertEqual(self.codes(report), {"raw-scan-mismatch", "unbound-input"}, report)

    def test_a_stale_credited_scan_report_is_refused_at_aggregation(self):
        self.stale()
        self.assertIn("raw-scan-mismatch", self.aggregate()["reason"])
        receipt = barrier_evidence(Path(self.temp.name) / "fresh")
        self.assertTrue(receipt["credited"])
        shutil.rmtree(self.path)
        shutil.copytree(Path(self.temp.name) / "fresh", self.path)
        self.assertEqual(self.credit()[0], verify.ADMITTED)
        (self.path / "extents.json").write_text(json.dumps(barrier_extents(credited=False)))
        self.assertIn("raw-scan-mismatch", self.aggregate()["reason"])

    def test_a_saved_refusal_stays_refused_whatever_the_extents_judge(self):
        barrier_evidence(self.path, credited=False)
        (self.path / "extents.json").write_text(json.dumps(barrier_extents()))
        code, report = self.credit()
        self.assertEqual(code, verify.REFUSED)
        self.assertIn("raw-failed", self.codes(report))
        self.assertNotIn("raw-scan-mismatch", self.codes(report))
        self.assertIn("raw-failed", self.aggregate()["reason"])

    def test_a_receipt_input_outside_the_checkout_and_the_lane_is_never_opened(self):
        barrier_evidence(self.path)
        workspace = VerifyReceipts("test_the_committed_catalog_is_admitted_and_covers_every_lane")
        receipt = {"job": "workspace", "module": None, "revision": REVISION, "completion": "completed",
                   "inputs": {"/dev/zero": "0" * 64, "../outside.txt": "0" * 64, "crates/undeclared/file.rs": "0" * 64}}
        with mock.patch.object(verify, "sha256", side_effect=AssertionError("opened")) as hashed:
            refusals = verify.credit(CATALOG, receipt, "workspace", None, REVISION, str(self.path), INVENTORY)[1]
        self.assertEqual(hashed.call_count, 0)
        reasons = [r["reason"] for r in refusals if r["code"] == "unbound-input"]
        for name in receipt["inputs"]:
            self.assertIn(f"the receipt binds {name!r}, no committed or declared input of the lane", reasons)
        del workspace

    def test_a_saved_report_whose_executable_digest_alone_differs_is_a_scan_mismatch(self):
        report = barrier_evidence(self.path)
        self.assertEqual(self.credit()[0], verify.ADMITTED)
        (self.path / "report.json").write_text(json.dumps({**report, "sha256": "d" * 64}, indent=2, sort_keys=True) + "\n")
        code, credited = self.credit()
        self.assertEqual(code, verify.REFUSED)
        self.assertIn("raw-scan-mismatch", self.codes(credited), credited)
        self.assertTrue(any("['sha256']" in r["reason"] for r in credited["refusals"]), credited)

    def test_a_scan_of_another_executable_than_its_build_identity_is_refused_on_each_path(self):
        for name, edit in (("digest", lambda identity: identity.update(sha256="f" * 64)),
                           ("no digest", lambda identity: identity.pop("sha256")),
                           ("executable", lambda identity: identity.update(executable="/build/other"))):
            with self.subTest(name):
                shutil.rmtree(self.path, ignore_errors=True)
                report = barrier_evidence(self.path)
                edit(report["identity"])
                (self.path / "identity.json").write_text(json.dumps(report["identity"], indent=2) + "\n")
                (self.path / "report.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
                code, credited = self.credit()
                self.assertEqual(code, verify.REFUSED)
                self.assertEqual(self.codes(credited), {"identity"}, credited)
                code, imported = self.credit("--receipt", str(self.path / "receipt.json"), "--read-only")
                self.assertEqual(self.codes(imported), {"identity"}, imported)
                self.assertIn("identity", self.aggregate()["reason"])

    def test_a_saved_receipt_of_another_run_or_revision_is_refused(self):
        barrier_evidence(self.path)
        self.assertEqual(self.credit()[0], verify.ADMITTED)
        receipt = read_json(self.path / "receipt.json")
        (self.path / "receipt.json").write_text(json.dumps({**receipt, "ci": {**receipt["ci"], "GITHUB_RUN_ATTEMPT": "2"}}))
        code, report = self.credit("--receipt", str(self.path / "receipt.json"), "--read-only")
        self.assertEqual(self.codes(report), {"unbound-input"}, report)
        self.assertIn("unbound-input", self.aggregate()["reason"])
        (self.path / "receipt.json").write_text(json.dumps(receipt))
        code, report = self.run_script("credit", "--job", "barriers", "--evidence", str(self.path), "--revision", "f" * 40)
        self.assertEqual(self.codes(report), {"unbound-revision"}, report)
        receipt = read_json(self.path / "receipt.json")
        self.assertEqual(receipt["revision"], REVISION)
        report = read_json(self.path / "report.json")
        identity = {**report["identity"], "revision": "f" * 40}
        (self.path / "identity.json").write_text(json.dumps(identity, indent=2) + "\n")
        (self.path / "report.json").write_text(json.dumps({**report, "identity": identity}, indent=2, sort_keys=True) + "\n")
        (self.path / "receipt.json").unlink()
        self.assertIn("revision", self.aggregate()["reason"])

    def test_a_barrier_receipt_without_its_scan_report_is_refused_at_aggregation(self):
        barrier_evidence(self.path)
        self.assertEqual(self.credit()[0], verify.ADMITTED)
        (self.path / "report.json").unlink()
        self.assertIn("unbound-input", self.aggregate()["reason"])
        renamed = self.lanes / "evidence-scan-7-1"
        self.path.rename(renamed)
        with mock.patch.object(verify, "FAST_JOBS", (*verify.FAST_JOBS, "barriers")), \
                mock.patch.object(verify, "PENDING_JOBS", {k: v for k, v in verify.PENDING_JOBS.items() if k != "barriers"}):
            _, entries, _ = verify.aggregate(self.lanes, "pull_request", expected(), INVENTORY)
        self.assertIn("unbound-input", next(entry for entry in entries if entry["lane"] == "barriers")["reason"])

    def test_a_credit_write_through_a_link_is_refused_and_leaves_the_target(self):
        target = Path(self.temp.name) / "target"
        for name in ("receipt.json", "credit.json"):
            with self.subTest(name):
                shutil.rmtree(self.path, ignore_errors=True)
                barrier_evidence(self.path)
                target.write_text("kept\n")
                (self.path / name).symlink_to(target)
                code, report = self.credit()
                self.assertEqual(code, verify.CRASHED, report)
                self.assertRegex(report["crash"], "not a regular file|a symbolic link or special file")
                self.assertEqual(target.read_text(), "kept\n")
        shutil.rmtree(self.path)
        real = Path(self.temp.name) / "real"
        barrier_evidence(real)
        self.path.symlink_to(real)
        code, report = self.credit()
        self.assertEqual(code, verify.CRASHED, report)
        self.assertFalse((real / "receipt.json").exists())

    def test_direct_credit_and_import_read_no_link_or_pipe_in_the_evidence(self):
        for name, make in (("report.json", lambda path: path.symlink_to(Path(self.temp.name) / "elsewhere.json")),
                           ("extents.json", os.mkfifo), ("controls.txt", os.mkfifo)):
            with self.subTest(name):
                shutil.rmtree(self.path, ignore_errors=True)
                barrier_evidence(self.path)
                (Path(self.temp.name) / "elsewhere.json").write_text((self.path / "report.json").read_text())
                self.assertEqual(self.credit()[0], verify.ADMITTED)
                (self.path / name).unlink(missing_ok=True)
                make(self.path / name)
                for extra in ((), ("--receipt", str(self.path / "receipt.json"), "--read-only")):
                    code, report = self.credit(*extra)
                    self.assertEqual(code, verify.CRASHED, report)
                    self.assertIn("a symbolic link or special file", report["crash"])

    def test_an_imported_receipt_outside_the_evidence_is_read_without_a_link_pipe_or_oversize(self):
        """The --receipt file may lie outside the evidence tree; its read refuses a link, a FIFO and a file past the
        guard's byte limit with a report, and reads a regular receipt there."""
        barrier_evidence(self.path)
        self.assertEqual(self.credit()[0], verify.ADMITTED)
        outside = Path(self.temp.name) / "outside"
        outside.mkdir()
        shutil.copy(self.path / "receipt.json", outside / "receipt.json")
        self.assertEqual(self.credit("--receipt", str(outside / "receipt.json"), "--read-only")[0], verify.ADMITTED)
        (outside / "linked.json").symlink_to(outside / "receipt.json")
        os.mkfifo(outside / "pipe.json")
        guards = verify.lane_guards()
        for name, reason in (("linked.json", "is a symbolic link"), ("pipe.json", "is not a regular file")):
            with self.subTest(name):
                code, report = self.credit("--receipt", str(outside / name), "--read-only")
                self.assertEqual(code, verify.CRASHED, report)
                self.assertIn(reason, report["crash"])
        with mock.patch.object(guards, "READ_LIMIT", 16):
            code, report = self.credit("--receipt", str(outside / "receipt.json"), "--read-only")
        self.assertEqual(code, verify.CRASHED, report)
        self.assertIn("exceeds 16 bytes", report["crash"])

    def test_a_missing_or_malformed_extents_record_is_unbound(self):
        for name, damage in (("missing", lambda path: path.unlink()), ("not JSON", lambda path: path.write_text("{")),
                             ("a word that is no hex", lambda path: path.write_text(json.dumps(
                                 {**barrier_extents(), "sites": {site: {**extent, "words": ["x"]} for site, extent in barrier_extents()["sites"].items()}}))),
                             ("a list", lambda path: path.write_text("[]"))):
            with self.subTest(name):
                shutil.rmtree(self.path, ignore_errors=True)
                barrier_evidence(self.path)
                damage(self.path / "extents.json")
                code, report = self.credit()
                self.assertEqual(code, verify.REFUSED)
                self.assertIn("unbound-input", self.codes(report), report)
                self.assertIn("unbound-input", self.aggregate()["reason"])


class CheckerRejudge(unittest.TestCase):
    """Aggregation judges a checker lane's and a fuzz lane's evidence again in process, away from the lane's host,
    and leaves the saved `credit.json` unread."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-checkers-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.lanes = self.root / "lanes"
        self.lanes.mkdir()
        self.builder = VerifyReceipts("test_the_committed_catalog_is_admitted_and_covers_every_lane")
        self.builder.dir = self.root / "host"
        self.builder.dir.mkdir()

    def download(self, evidence, job):
        """Move the lane's evidence to where aggregation downloads it, with the receipt naming run 7, attempt 1, and a
        saved `credit.json` that credits."""
        path = self.lanes / f"evidence-{job}-7-1"
        shutil.copytree(evidence, path)
        receipt = read_json(path / "receipt.json")
        receipt["ci"] = {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1", "GITHUB_JOB": job}
        (path / "receipt.json").write_text(json.dumps(receipt))
        (path / "credit.json").write_text(json.dumps({"refusals": []}))
        return path

    def entry(self, name, event="schedule"):
        _, entries, _ = verify.aggregate(self.lanes, event, expected(), INVENTORY)
        return next(entry for entry in entries if entry["lane"] == name)

    def test_a_judge_output_through_a_link_is_refused_by_the_writer_and_leaves_the_target(self):
        """Each checker judge and the tag-compare scan write report.json and receipt.json through hit-gate.py's
        write_receipt, so a link planted at either name in a reused evidence directory refuses the write and keeps the
        file it names."""
        flags = {"judge-genmc": ("--profile", "pr", "--toolchain", str(self.root)),
                 "judge-kani": ("--profile", "pr", "--kani-home", str(self.root), "--cargo-kani", str(self.root / "cargo-kani")),
                 "judge-tlc": ("--profile", "pr")}
        for script in ("judge-rc11", "judge-genmc", "judge-kani", "judge-tlc", "judge-quint", "judge-verus",
                       "scan-tag-compare"):
            for name in ("report.json", "receipt.json"):
                with self.subTest(script=script, name=name):
                    evidence, target = self.root / f"{script}-{name}", self.root / f"{script}-{name}.target"
                    evidence.mkdir()
                    target.write_text("kept\n")
                    (evidence / name).symlink_to(target)
                    result = subprocess.run([sys.executable, str(ROOT / f"scripts/{script}.py"), "judge", "--evidence",
                                             str(evidence), "--revision", "0" * 40, *flags.get(script, ())],
                                            capture_output=True, text=True, check=False)
                    self.assertNotEqual(result.returncode, 0, result.stderr)
                    self.assertRegex(result.stderr, "not a regular file|a symbolic link")
                    self.assertEqual(target.read_text(), "kept\n")
                    self.assertTrue((evidence / name).is_symlink())

    def test_an_import_judges_the_derived_receipt_after_a_mismatch(self):
        """An imported receipt that differs from the derived one in a nested field or by an extra input is refused as
        unbound-input in a normal report: a receipt credit cannot read is judged over the derived receipt, and an
        input name no lane declares is refused before it is hashed."""
        evidence = self.builder.rc11_evidence()
        saved = read_json(evidence / "receipt.json")
        hashed = []
        sha256 = verify.sha256

        def recording(path):
            hashed.append(str(path))
            return sha256(path)

        for name, edit in (("a null selection", lambda r: r.update(selection=None)),
                           ("an extra input", lambda r: r["inputs"].update({"scripts/extra-input.txt": "0" * 64}))):
            with self.subTest(name):
                receipt = copy.deepcopy(saved)
                edit(receipt)
                (evidence / "imported.json").write_text(json.dumps(receipt))
                hashed.clear()
                with mock.patch.object(verify, "sha256", recording):
                    code, report = credit_in_process("credit", "--job", "rc11", "--receipt", str(evidence / "imported.json"),
                                                     "--evidence", str(evidence), "--revision", REVISION, "--read-only")
                self.assertEqual(code, 1, report)
                self.assertNotIn("crash", report)
                self.assertEqual({r["code"] for r in report["refusals"]}, {"unbound-input"}, report)
                self.assertFalse([path for path in hashed if "extra-input" in path], hashed)

    def test_an_rc11_lane_is_judged_again_from_its_downloaded_evidence(self):
        path = self.download(self.builder.rc11_evidence(), "rc11")
        self.assertIsNone(self.entry("rc11", "pull_request")["reason"])
        name = sorted(RC11["tests"])[0]
        (path / f"herd-{name}.exit").write_text("1\n")
        self.assertIn("unbound-input", self.entry("rc11", "pull_request")["reason"])

    def test_a_genmc_lane_is_judged_again_without_its_toolchain_or_its_evidence_path(self):
        path = self.download(self.builder.genmc_evidence(), "genmc")
        for directory in ("genmc-bin", "genmc-lib", "genmc-std", "rust", "genmc"):
            shutil.rmtree(self.builder.dir / directory)
        self.assertIsNone(self.entry("genmc pr", "workflow_dispatch")["reason"])
        name = genmc_fixture.profile("pr")[0]
        (path / f"genmc-{name}.exit").write_text("7\n")
        self.assertIn("unbound-input", self.entry("genmc pr", "workflow_dispatch")["reason"])

    def test_a_crediting_receipt_whose_digests_match_refusing_raw_evidence_is_refused_by_the_judgment(self):
        """The receipt's digests match the files on disk, so only the re-judgment can refuse: raw RC11 or GenMC
        evidence that refuses beside a saved receipt and report that credit, and a report.json whose digest the
        receipt refreshes, are each refused by the comparison with the derived report and receipt."""
        cases = (("rc11", None, "pull_request", lambda builder: builder.rc11_evidence(), lambda path: next(path.glob("herd-*.exit"))),
                 ("genmc", "pr", "workflow_dispatch", lambda builder: builder.genmc_evidence(), lambda path: next(path.glob("genmc-*.exit"))))
        for job, module, event, build, raw in cases:
            with self.subTest(job):
                path = self.download(build(self.builder), job)
                self.assertIsNone(self.entry(f"{job} {module}" if module else job, event)["reason"])
                receipt = read_json(path / "receipt.json")
                changed = raw(path)
                changed.write_text("7\n")
                refreshed = {**receipt, "inputs": {**receipt["inputs"], changed.name: verify.sha256(changed)}}
                (path / "receipt.json").write_text(json.dumps(refreshed))
                refusals = verify.recredit(select, CATALOG, INVENTORY, refreshed, path, expected())
                reasons = [r["reason"] for r in refusals if r["code"] == "unbound-input"]
                self.assertIn("report.json differs from the report derived from the evidence", reasons)
                self.assertIn("the receipt differs from the receipt derived from the evidence", reasons)
                self.assertFalse([r for r in refusals if "changed since the receipt" in r["reason"]], refusals)
                shutil.rmtree(path)
        path = self.download(self.builder.rc11_evidence(), "rc11")
        receipt = read_json(path / "receipt.json")
        (path / "report.json").write_text(json.dumps({**read_json(path / "report.json"), "verdict": "edited"}))
        refreshed = {**receipt, "inputs": {**receipt["inputs"], "report.json": verify.sha256(path / "report.json")}}
        refusals = verify.recredit(select, CATALOG, INVENTORY, refreshed, path, expected())
        self.assertEqual([r["reason"] for r in refusals], ["report.json differs from the report derived from the evidence"])

    def test_a_checker_lanes_saved_report_that_differs_from_the_derived_one_by_type_alone_is_refused(self):
        """`false` equals `0` under `==` and is another JSON value, so a saved report whose `code` is `false`, bound by
        a refreshed digest, is not the report the judgment derives."""
        path = self.download(self.builder.rc11_evidence(), "rc11")
        receipt, report = read_json(path / "receipt.json"), read_json(path / "report.json")
        self.assertEqual(verify.recredit(select, CATALOG, INVENTORY, receipt, path, expected()), [])
        self.assertIs(report["code"], 0)
        (path / "report.json").write_text(json.dumps({**report, "code": False}))
        refreshed = {**receipt, "inputs": {**receipt["inputs"], "report.json": verify.sha256(path / "report.json")}}
        refusals = verify.recredit(select, CATALOG, INVENTORY, refreshed, path, expected())
        self.assertEqual([r["reason"] for r in refusals], ["report.json differs from the report derived from the evidence"])

    def test_a_checker_lanes_saved_refusal_is_unread_and_its_saved_credit_too(self):
        path = self.download(self.builder.rc11_evidence(), "rc11")
        (path / "credit.json").write_text(json.dumps({"refusals": [{"code": "raw-failed", "reason": "x"}]}))
        self.assertIsNone(self.entry("rc11", "pull_request")["reason"])
        (path / "credit.json").unlink()
        self.assertIsNone(self.entry("rc11", "pull_request")["reason"])
        (path / "report.json").write_text(json.dumps({**read_json(path / "report.json"), "credited": False}))
        self.assertIn("unbound-input", self.entry("rc11", "pull_request")["reason"])

    def test_a_fuzz_lane_is_judged_again_from_its_record(self):
        path = self.lanes / "evidence-fuzz-7-1"
        path.mkdir()
        (path / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(path)
        (path / "pins.txt").write_text("- cargo-fuzz 0.13.2\n")
        receipt = lane_receipt("fuzz", None, path)
        (path / "receipt.json").write_text(json.dumps(receipt))
        (path / "credit.json").write_text(json.dumps({"refusals": []}))
        self.assertIsNone(self.entry("fuzz")["reason"])
        (path / "fuzz.json").write_text(json.dumps({**COMPLETED_FUZZ, "campaign": {**COMPLETED_FUZZ["campaign"], "nonseed_pass": 0}}))
        self.assertIn("credit refused", self.entry("fuzz")["reason"])

    def test_a_fuzz_record_its_logs_or_counts_do_not_support_is_refused_on_each_path(self):
        path = self.lanes / "evidence-fuzz-7-1"
        path.mkdir()
        (path / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
        fuzz_logs(path)
        (path / "pins.txt").write_text("- cargo-fuzz 0.13.2\n")
        (path / "receipt.json").write_text(json.dumps(lane_receipt("fuzz", None, path)))
        self.assertIsNone(self.entry("fuzz")["reason"])
        saved = {name: (path / name).read_bytes() for name in ("fuzz.json", "campaign.txt", "exit.txt")}
        damages = {
            "negative seeds": ("fuzz.json", json.dumps({**COMPLETED_FUZZ, "campaign": {**COMPLETED_FUZZ["campaign"], "seeds": -5832, "runs": 3}})),
            "infinite runs": ("fuzz.json", json.dumps(COMPLETED_FUZZ).replace('"runs": 184733', '"runs": Infinity')),
            "a huge count": ("fuzz.json", json.dumps(COMPLETED_FUZZ).replace('"runs": 184733', '"runs": 1e400')),
            "a list": ("fuzz.json", "[]"),
            "a failed worker": ("fuzz.json", json.dumps({**COMPLETED_FUZZ, "campaign": {**COMPLETED_FUZZ["campaign"], "failure": 1}})),
            "a failed exit": ("exit.txt", "1\n"),
            "a log of other counts": ("campaign.txt", saved["campaign.txt"].decode().replace("nonseed_pass=63", "nonseed_pass=62")),
        }
        for name, (file, text) in damages.items():
            with self.subTest(name):
                (path / file).write_text(text)
                receipt = {**read_json(path / "receipt.json"), "inputs": {**read_json(path / "receipt.json")["inputs"], file: verify.sha256(path / file)}}
                (path / "forged.json").write_text(json.dumps(receipt))
                code, report = credit_in_process("credit", "--job", "fuzz", "--receipt", str(path / "forged.json"), "--evidence", str(path),
                                                       "--revision", REVISION, "--read-only")
                self.assertEqual(code, verify.REFUSED, report)
                (path / "forged.json").unlink()
                (path / "receipt.json").write_text(json.dumps(receipt))
                self.assertIn("unbound-input", self.entry("fuzz")["reason"])
                (path / file).write_bytes(saved[file])
                (path / "receipt.json").write_text(json.dumps(lane_receipt("fuzz", None, path)))
        (path / "campaign.txt").unlink()
        self.assertIn("unbound-input", self.entry("fuzz")["reason"])

    def quint_join(self, run=None):
        """A credited quint join of both shard artifacts of `run`, by default run 7, attempt 1, downloaded as
        aggregation reads the join of run 7, attempt 1, with a saved `credit.json` that credits."""
        fixture = load("quint_gate_fixture", ROOT / "scripts/test-judge-quint.py")
        judge, run = fixture.judge_quint, run or {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}
        produced = self.root.resolve() / "produced"
        (produced / "shards").mkdir(parents=True)
        for index in judge.SHARDS:
            fixture.shard_artifact(self.root.resolve() / str(index), produced / "shards" / fixture.shard_directory(index, run), index,
                                   list(judge.shard_cases(fixture.CASES, index)), run, REVISION)
        with mock.patch.dict(os.environ, fixture.run_environment(run), clear=True), \
                contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(judge.main(["judge", "--evidence", str(produced), "--revision", REVISION]), 0)
        path = self.lanes / f"evidence-quint-{RUN}-1"
        produced.rename(path)
        (path / "credit.json").write_text(json.dumps({"refusals": []}))
        return path

    def test_a_quint_join_is_judged_from_the_shard_runs_of_the_expected_run(self):
        """A quint join is judged from the shard runs its artifact holds, under the expected run and attempt whatever
        run the aggregating process's environment names. A shard run whose exit differs from the run the saved join
        report and manifest describe, one of another attempt, or one missing refuses the lane, though the report and
        manifest still agree with each other."""
        path = self.quint_join()
        kept = {key: value for key, value in os.environ.items() if key not in ("GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT")}
        with mock.patch.dict(os.environ, kept, clear=True):
            self.assertIsNone(self.entry("quint")["reason"])
            with mock.patch.dict(os.environ, {"GITHUB_RUN_ID": "8", "GITHUB_RUN_ATTEMPT": "1"}):
                self.assertIsNone(self.entry("quint")["reason"])
            shard = path / verify.QUINT_SHARDS / f"quint-shard-0-{RUN}-1"
            (shard / "quint.exit").write_text("1\n")
            self.assertIn("unbound-input", self.entry("quint")["reason"] or "credited")
            (shard / "quint.exit").write_text("0\n")
            self.assertIsNone(self.entry("quint")["reason"])
            moved = shard.with_name(shard.name.replace(f"-{RUN}-1", f"-{RUN}-2"))
            shard.rename(moved)
            self.assertIn("unbound-input", self.entry("quint")["reason"] or "credited")
            shutil.rmtree(moved)
            self.assertIn("unbound-input", self.entry("quint")["reason"] or "credited")

    def test_a_host_joins_receipt_is_no_lane_of_the_workflows_run(self):
        """The aggregate credits a lane from a receipt of the workflow's run alone. A host join's receipt, in an
        artifact named for the expected run, leaves the lane incomplete with a reason that names the host run. With
        the expected run and attempt written into its `ci` it names both kinds and is left unread, and with its
        `host` member taken out as well its shards are judged under the workflow's run, which they are not of."""
        name = "host-20261204T112307Z-9f2c61ab"
        path = self.quint_join({"QUINT_HOST_RUN": name})
        entry = self.entry("quint")
        self.assertEqual((entry["complete"], entry["reason"]),
                         (False, f"the receipt is of the host run {name!r}; the aggregate credits a receipt of the workflow's run alone"))
        receipt = read_json(path / "receipt.json")
        dressed = {**receipt, "ci": {**receipt["ci"], "GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}}
        (path / "receipt.json").write_text(json.dumps(dressed))
        entry = self.entry("quint")
        self.assertEqual((entry["complete"], entry["reason"]),
                         (False, f"the lane's artifact evidence-quint-{RUN}-1 is left unread: "
                                 "the receipt names a host run beside a CI run, attempt or job"))
        (path / "receipt.json").write_text(json.dumps({key: value for key, value in dressed.items() if key != "host"}))
        entry = self.entry("quint")
        self.assertFalse(entry["complete"], entry)
        self.assertTrue(entry["reason"].startswith("credit refused: ") and "'unbound-input'" in entry["reason"], entry)

    def test_a_quint_join_without_its_shard_runs_is_saved_join_only(self):
        """A join artifact without `shards/` holds the join's saved report and manifest alone, which agree with each
        other and with its receipt, and its lane is refused as `saved-join-only`. While the committed upload leaves
        out `shards/`, `admit` reports every quint record no external gate withholds under that name, and none once
        the upload carries them."""
        path = self.quint_join()
        shutil.rmtree(path / verify.QUINT_SHARDS)
        entry = self.entry("quint")
        self.assertFalse(entry["complete"], entry)
        self.assertEqual((entry["complete"], entry["reason"]), (False, f"credit refused: ['{verify.SAVED_JOIN_ONLY}']"))
        self.assertIn(verify.SAVED_JOIN_ONLY, verify.REFUSALS)
        records = sorted({r["id"] for r in CATALOG["records"] if r["job"] == "quint"} - set(verify.quint_blocks(CATALOG)))
        self.assertTrue(records)
        for uploaded, listed in ((False, records), (True, [])):
            with self.subTest(uploaded=uploaded), mock.patch.object(verify, "quint_shards_uploaded", return_value=uploaded):
                self.assertEqual(verify.saved_join_only(CATALOG), listed)


class QualifiedRejudge(unittest.TestCase):
    """Credit of a qualified test lane judges its bound listings, run and exit code again and refuses a saved positive
    report or receipt that disagrees, on the direct path, the import path and aggregation."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-rejudge-")
        self.addCleanup(self.temp.cleanup)

    def evidence(self, drop=None, lane=REJUDGED_LANE):
        """Write a passing run of `lane` with its report into a lanes directory of its own, then remove the line
        `drop` from `run.txt`, so the report that says credited is stale against the run beside it."""
        evidence = Path(tempfile.mkdtemp(dir=self.temp.name)) / f"evidence-{lane}-{RUN}-1"
        report = qualified_evidence(evidence, lane, drop=drop)
        self.assertTrue(report["credited"], report)
        return evidence

    def main(self, *argv):
        """Run the script in-process under run 7, attempt 1, with the catalog admission and the census, which this
        evidence does not reach, left out; return (code, report)."""
        ci = {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}
        with mock.patch.dict(os.environ, ci), mock.patch.object(verify, "admit", return_value=[]), \
                mock.patch.object(verify, "census_judgment", return_value=([], [])), \
                contextlib.redirect_stdout(io.StringIO()) as stdout, contextlib.redirect_stderr(io.StringIO()):
            code = verify.main([*argv, "--job", REJUDGED_LANE, "--revision", REVISION])
        try:
            return code, json.loads(stdout.getvalue())
        except ValueError:
            self.fail(f"no JSON report: {stdout.getvalue()!r}")

    def credit(self, evidence, *extra):
        return self.main("credit", "--evidence", str(evidence), *extra)

    def imported(self, evidence):
        """Write the lane's receipt, then credit it as an imported receipt, read-only."""
        code, report = self.main("receipt", "--evidence", str(evidence))
        self.assertEqual(code, 0, report)
        return self.credit(evidence, "--receipt", str(evidence / "receipt.json"), "--read-only")

    def aggregated(self, evidence):
        _, entries, _ = verify.aggregate(evidence.parent, "schedule", expected(), INVENTORY)
        return {entry["lane"]: entry for entry in entries}[REJUDGED_LANE]

    def codes(self, report):
        return sorted({refusal["code"] for refusal in report["refusals"]})

    STALE = (("a missing member", MEMBER_LINE, "skipped members ['zone loss root 2']"),
             ("a missing witness", WITNESS_LINE, f"missing witness {WITNESS!r}"))

    def test_the_honest_run_credits_on_each_path(self):
        evidence = self.evidence()
        code, report = self.credit(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        code, report = self.imported(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertTrue(self.aggregated(evidence)["complete"], self.aggregated(evidence))

    def test_a_saved_refusal_stays_refused_and_saved_credit_refusals_are_left_unread(self):
        """A `report.json` that refused keeps the lane refused though its run judged again credits it, and
        aggregation judges the lane from its evidence, so a saved `credit.json` neither refuses nor credits it."""
        evidence = self.evidence()
        saved = json.loads((evidence / "report.json").read_text())
        (evidence / "report.json").write_text(json.dumps({**saved, "code": 4, "credited": False, "reason": "stale refusal"}))
        code, report = self.credit(evidence)
        self.assertEqual((code, self.codes(report)), (1, ["selection-refused"]), report)
        self.assertEqual(report["refusals"][0]["reason"], "stale refusal")
        self.assertFalse(self.aggregated(evidence)["complete"])
        (evidence / "report.json").write_text(json.dumps(saved))
        self.assertEqual(self.credit(evidence)[0], 0)
        (evidence / "credit.json").write_text(json.dumps({"refusals": [{"code": "selection-refused", "reason": "x"}]}))
        self.assertTrue(self.aggregated(evidence)["complete"], self.aggregated(evidence))

    def test_aggregation_leaves_an_unreadable_credit_file_unread_and_keeps_a_lane_read_failure_local(self):
        """A selection lane's `credit.json` is left unread, so an unreadable one changes nothing; a lane whose raw
        evidence cannot be read is that lane's `unbound-input`, and the aggregate judges the other lanes."""
        evidence = self.evidence()
        self.assertEqual(self.credit(evidence)[0], 0)
        (evidence / "credit.json").write_text("{")
        self.assertTrue(self.aggregated(evidence)["complete"], self.aggregated(evidence))
        (evidence / "report.json").write_text("{")
        entry = self.aggregated(evidence)
        self.assertEqual((entry["complete"], entry["reason"]), (False, "credit refused: ['unbound-input']"), entry)

    def test_a_saved_report_whose_targets_are_malformed_is_the_lanes_own_refusal(self):
        """A saved report of a tool failure is the receipt's basis as written. A `targets` field that is no object
        of objects reads as holding no count, and so does a target whose `executed` is no positive integer, JSON
        `true` included, so the receipt step and direct credit end in their JSON report with a count of 0, and
        aggregation refuses that lane and judges the others."""
        counts = [{"kestrike": {"executed": count}} for count in ("x", None, [], {}, True, 1.5, -1)]
        for targets in ([], "kestrike", {"kestrike": []}, *counts):
            with self.subTest(targets=targets):
                evidence = self.evidence()
                self.assertEqual(self.credit(evidence)[0], 0)
                (evidence / "report.json").write_text(json.dumps({"code": 2, "targets": targets}))
                entry = self.aggregated(evidence)
                self.assertFalse(entry["complete"], entry)
                self.assertIn("unbound-input", entry["reason"])
                code, report = self.credit(evidence)
                self.assertEqual((code, report["executions"]), (1, 0), report)
                self.assertIn("tool-failure", self.codes(report))

    def test_a_saved_report_whose_targets_are_malformed_is_the_asan_lanes_own_refusal(self):
        """The ASan envelope reads each required target's witnesses from the receipt's bounds, which a saved report
        of a tool failure supplies as written. A target, its witnesses or its executed modules in another shape
        than an object attributes no executed test, so aggregation refuses the ASan lane, direct credit and import
        end in their JSON report, and the other lanes are judged."""
        shapes = ("kestrike", {"spdk_sys": "x"}, {"kestrike": {"witnesses": "x"}},
                  {"kestrike": {"witnesses": {"executed_modules": "x"}}})
        for targets in shapes:
            with self.subTest(targets=targets):
                lanes = Path(tempfile.mkdtemp(dir=self.temp.name))
                evidence = lanes / f"evidence-asan-{RUN}-1"
                shutil.copytree(complete_evidence("asan"), evidence)
                (evidence / "receipt.json").write_text(json.dumps(lane_receipt("asan", None, evidence)))
                (evidence / "report.json").write_text(json.dumps({"code": 2, "targets": targets}))
                _, entries, _ = verify.aggregate(lanes, "schedule", expected(), INVENTORY)
                entry = next(entry for entry in entries if entry.get("artifact") == evidence.name)
                self.assertFalse(entry["complete"], entry)
                self.assertIn("unbound-input", entry["reason"])
                argv = ["credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION]
                ci = {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}
                with mock.patch.dict(os.environ, ci), mock.patch.object(verify, "admit", return_value=[]), \
                        mock.patch.object(verify, "census_judgment", return_value=([], [])), \
                        contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()):
                    verify.main(argv)
                    verify.main([*argv, "--receipt", str(evidence / "receipt.json"), "--read-only"])
                try:
                    reports = [json.loads(line) for line in out.getvalue().splitlines()]
                except ValueError:
                    self.fail(f"no JSON report: {out.getvalue()!r}")
                self.assertEqual(len(reports), 2, reports)
                for report in reports:
                    self.assertIn("tool-failure", self.codes(report), report)

    def test_a_measured_figure_at_or_past_its_bound_is_unqualified_on_each_path(self):
        """A measured figure no deadline can be computed from, an infinite float, is the envelope's own gap: direct
        credit and import end in their JSON report with `unqualified` alone, and aggregation refuses the ASan lane
        under that code."""
        lanes = Path(tempfile.mkdtemp(dir=self.temp.name))
        evidence = lanes / f"evidence-asan-{RUN}-1"
        shutil.copytree(complete_evidence("asan"), evidence)
        envelope = read_json(evidence / "qualified.json")
        envelope["measured"]["build_seconds"] = float("inf")
        (evidence / "qualified.json").write_text(json.dumps(envelope))
        (evidence / "receipt.json").write_text(json.dumps(lane_receipt("asan", None, evidence)))
        with self.subTest(path="aggregation"):
            _, entries, _ = verify.aggregate(lanes, "schedule", expected(), INVENTORY)
            entry = next(entry for entry in entries if entry.get("artifact") == evidence.name)
            self.assertEqual((entry["complete"], entry["reason"]), (False, "credit refused: ['unqualified']"), entry)
        argv = ["credit", "--job", "asan", "--evidence", str(evidence), "--revision", REVISION]
        ci = {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}
        for path, extra in (("import", ["--receipt", str(evidence / "receipt.json"), "--read-only"]), ("direct", [])):
            with self.subTest(path=path):
                code, report = credit_in_process(*argv, *extra, env={**os.environ, **ci})
                self.assertEqual((code, self.codes(report)), (1, ["unqualified"]), report)
                self.assertEqual([refusal["reason"] for refusal in report["refusals"]],
                                 ["the measurement records build_seconds as inf; a figure below 9007199254740992 is required"])

    def test_a_saved_positive_report_that_differs_in_one_verdict_field_is_refused(self):
        """The honest run credits, so each edited field of the saved credited report differs from the judgment
        alone, in its value or, for `code` and `credited`, in its type alone (`false` for `0`, `1` for `true`), and
        the receipt's execution count is the judgment's."""
        honest = self.evidence()
        code, report = self.credit(honest)
        self.assertEqual((code, report["executions"]), (0, len(select.selection_of(INVENTORY["qualified"][REJUDGED_LANE]))), report)
        edits = {"rows": lambda r: r["rows"][0].update(id="another-row"), "module": lambda r: r.update(module="search"),
                 "targets": lambda r: next(iter(r["targets"].values())).update(executed=1000),
                 "code": lambda r: r.update(code=False), "credited": lambda r: r.update(credited=1)}
        for field, edit in edits.items():
            with self.subTest(field=field):
                evidence = self.evidence()
                saved = json.loads((evidence / "report.json").read_text())
                edit(saved)
                (evidence / "report.json").write_text(json.dumps(saved))
                code, report = self.credit(evidence)
                self.assertEqual((code, self.codes(report)), (1, ["raw-selection-mismatch"]), report)
                self.assertIn(f"in ['{field}']", report["refusals"][0]["reason"])
                self.assertEqual(report["executions"], len(select.selection_of(INVENTORY["qualified"][REJUDGED_LANE])))
                code, report = self.credit(evidence, "--receipt", str(evidence / "receipt.json"), "--read-only")
                self.assertEqual(self.codes(report), ["raw-selection-mismatch"], report)
                self.assertIn("raw-selection-mismatch", self.aggregated(evidence)["reason"])

    def test_a_saved_receipt_that_differs_from_the_derived_one_by_type_alone_is_refused(self):
        """A saved receipt whose nested member is `false` for the derived `0`, or `1` for the derived `true`, equals
        the derived receipt under `==` and is not that receipt: aggregation and import refuse it as `unbound-input`."""
        swaps = {"false for 0": lambda r: r["bounds"].update(exit=False), "1 for true": lambda r: r["selection"].update(credited=1)}
        for name, swap in swaps.items():
            with self.subTest(name):
                evidence = self.evidence()
                self.assertEqual(self.main("receipt", "--evidence", str(evidence))[0], 0)
                receipt = read_json(evidence / "receipt.json")
                self.assertEqual((receipt["bounds"]["exit"], receipt["selection"]["credited"]), (0, True))
                self.assertIsNone(self.aggregated(evidence)["reason"])
                swap(receipt)
                (evidence / "receipt.json").write_text(json.dumps(receipt))
                self.assertEqual(self.aggregated(evidence)["reason"], "credit refused: ['unbound-input']")
                code, report = self.credit(evidence, "--receipt", str(evidence / "receipt.json"), "--read-only")
                self.assertEqual((code, self.codes(report)), (1, ["unbound-input"]), report)
                self.assertEqual([refusal["reason"] for refusal in report["refusals"]],
                                 ["the imported receipt differs from the receipt derived from the evidence"])

    def test_an_option_like_loom_module_is_the_lanes_own_refusal(self):
        """A receipt's module reaches the selection judge as one `--module=` token, so a module that reads as an
        option is judged as a module name, which the inventory lacks: the judge takes its arguments and returns a
        tool failure that names the module. At aggregation the event selects no such lane, so the receipt is
        refused before any judgment, and the other lanes are still judged."""
        evidence = self.evidence()
        self.assertEqual(self.credit(evidence)[0], 0)
        loom = evidence.parent / f"evidence-loom-credit_model-{RUN}-1"
        shutil.copytree(complete_evidence("loom", "credit_model"), loom)
        judged, _, unbound = verify.judged_selection(verify.load_select_tests(), verify.selection_args("loom", "--help"), loom, "0")
        self.assertEqual(unbound, [])
        self.assertEqual((judged["code"], judged["credited"]), (select.TOOL_FAILURE, False), judged)
        self.assertEqual(judged["reason"], "the loom cfg needs --module; module '--help' is not in the inventory")
        self.assertEqual(verify.selection_args("loom", "--help"), ["--cfg=loom", "--module=--help"])
        receipt = {**lane_receipt("loom", "credit_model", loom), "module": "--help"}
        (loom / "receipt.json").write_text(json.dumps(receipt))
        _, entries, _ = verify.aggregate(evidence.parent, "schedule", expected(), INVENTORY)
        lanes = {entry["lane"]: entry for entry in entries}
        self.assertIn("a receipt for loom --help", lanes["loom --help"]["reason"])
        self.assertTrue(lanes[REJUDGED_LANE]["complete"], lanes[REJUDGED_LANE])

    def test_a_selection_whose_unbound_is_no_list_is_one_unbound_reason(self):
        """The judgment writes a receipt's `selection.unbound` as a list, one reason an item. An imported receipt
        can hold text, a number or a boolean there: each is one `unbound-input` reason, not one a character and not
        an error, beside the import's own refusal."""
        gaps = {"abc": [("unbound-input", "abc")], 123: [("unbound-input", "123")], True: [("unbound-input", "True")]}
        for unbound, refusals in gaps.items():
            with self.subTest(unbound=unbound):
                self.assertEqual(verify.raw_gaps({"selection": {"unbound": unbound}}), refusals)
        self.assertEqual(verify.raw_gaps({"selection": {"unbound": ["x", "y"]}}), [("unbound-input", "x"), ("unbound-input", "y")])
        evidence = self.evidence()
        self.assertEqual(self.main("receipt", "--evidence", str(evidence))[0], 0)
        receipt = read_json(evidence / "receipt.json")
        self.assertEqual(receipt["selection"]["unbound"], [])
        for unbound in ("abc", 123):
            with self.subTest(imported=unbound):
                (evidence / "imported.json").write_text(json.dumps({**receipt, "selection": {**receipt["selection"], "unbound": unbound}}))
                code, report = self.credit(evidence, "--receipt", str(evidence / "imported.json"), "--read-only")
                self.assertEqual(code, 1, report)
                self.assertEqual([(refusal["code"], refusal["reason"]) for refusal in report["refusals"]],
                                 [("unbound-input", "the imported receipt differs from the receipt derived from the evidence"),
                                  ("unbound-input", str(unbound))])

    def test_an_evidence_path_that_reads_as_an_option_reaches_the_judge_as_a_path(self):
        """The lane's files reach the selection judge each in its option's own token, so evidence under a relative
        path that starts with `-` is judged as the same evidence under any other name is: the judge takes its
        arguments, and direct credit of that directory credits the run."""
        evidence = self.evidence().rename(Path(self.temp.name) / "-lane")
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(evidence.parent)
        judged, _, unbound = verify.judged_selection(verify.load_select_tests(), verify.selection_args(REJUDGED_LANE, None),
                                                     Path("-lane"), "0")
        self.assertEqual(unbound, [])
        self.assertTrue(judged["credited"], judged)
        code, report = self.main("credit", "--evidence=-lane")
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertEqual(report["executions"], len(select.selection_of(INVENTORY["qualified"][REJUDGED_LANE])))

    def test_a_missing_or_malformed_raw_input_is_unbound(self):
        cases = (("no listing", lambda e: (e / "list.txt").unlink(), "the lane holds no list.txt"),
                 ("no ignored listing", lambda e: (e / "ignored.txt").unlink(), "the lane holds no ignored.txt"),
                 ("no exit code", lambda e: (e / "exit.txt").unlink(), "the lane holds no exit.txt"),
                 ("a malformed exit code", lambda e: (e / "exit.txt").write_text("zero\n"), "exit.txt holds 'zero'"))
        for name, edit, reason in cases:
            with self.subTest(name):
                evidence = self.evidence()
                edit(evidence)
                code, report = self.credit(evidence)
                self.assertEqual(code, 1, report)
                self.assertTrue(any(refusal["code"] == "unbound-input" and reason in refusal["reason"]
                                    for refusal in report["refusals"]), report)

    def test_a_stale_credited_report_beside_a_run_short_of_its_row_is_refused_on_the_direct_path(self):
        for name, drop, reason in self.STALE:
            with self.subTest(name):
                evidence = self.evidence(drop)
                code, report = self.credit(evidence)
                self.assertEqual((code, self.codes(report)), (1, ["raw-selection-mismatch"]), report)
                self.assertTrue(any(reason in refusal["reason"] for refusal in report["refusals"]), report)

    def test_a_stale_credited_report_beside_a_run_short_of_its_row_is_refused_on_import(self):
        for name, drop, reason in self.STALE:
            with self.subTest(name):
                evidence = self.evidence(drop)
                code, report = self.imported(evidence)
                self.assertEqual((code, self.codes(report)), (1, ["raw-selection-mismatch"]), report)
                self.assertTrue(any(reason in refusal["reason"] for refusal in report["refusals"]), report)

    def test_a_stale_credited_report_of_each_selection_lane_is_refused_on_each_path(self):
        """A lane whose saved report says credited while the exit code beside it is a failing one is refused on the
        direct path, on import and at aggregation: the run judged again is an execution mismatch."""
        for job, module in (("workspace", None), ("loom", "credit_model"), ("miri", None), ("sweep", None), ("asan", None),
                            ("qemu", None)):
            with self.subTest(job=job):
                lanes = Path(tempfile.mkdtemp(dir=self.temp.name))
                evidence = lanes / f"evidence-{job}-{RUN}-1"
                shutil.copytree(complete_evidence(job, module), evidence)
                (evidence / "exit.txt").write_text("1\n")
                argv = ["--job", job, *(["--module", module] if module else []), "--evidence", str(evidence), "--revision", REVISION]
                ci = {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}
                with mock.patch.dict(os.environ, ci), mock.patch.object(verify, "admit", return_value=[]), \
                        mock.patch.object(verify, "census_judgment", return_value=([], [])), \
                        contextlib.redirect_stdout(io.StringIO()) as direct, contextlib.redirect_stderr(io.StringIO()):
                    verify.main(["credit", *argv])
                    verify.main(["credit", *argv, "--receipt", str(evidence / "receipt.json"), "--read-only"])
                reports = [json.loads(line) for line in direct.getvalue().splitlines()]
                for path, report in zip(("direct", "import"), reports):
                    self.assertIn("raw-selection-mismatch", self.codes(report), (path, report))
                (evidence / "credit.json").write_text(json.dumps({"refusals": []}))
                _, entries, _ = verify.aggregate(lanes, "schedule", expected(), INVENTORY)
                entry = next(entry for entry in entries if entry.get("artifact") == evidence.name)
                self.assertIn("raw-selection-mismatch", entry["reason"] or "", entry)

    def test_a_stale_credited_report_beside_a_run_short_of_its_row_is_refused_at_aggregation(self):
        """The lane's saved `credit.json` holds no refusal, as a credit step that judged the run before the line was
        lost writes; aggregation judges the run again and refuses the lane."""
        for name, drop, _ in self.STALE:
            with self.subTest(name):
                evidence = self.evidence(drop)
                self.assertEqual(self.main("receipt", "--evidence", str(evidence))[0], 0)
                (evidence / "credit.json").write_text(json.dumps({"refusals": []}))
                entry = self.aggregated(evidence)
                self.assertEqual((entry["complete"], entry["reason"]), (False, "credit refused: ['raw-selection-mismatch']"), entry)

    def test_a_valid_credit_beside_a_deleted_run_is_refused_at_aggregation(self):
        """Aggregation reads no saved verdict alone: after a valid receipt and credit, deleting the bound run.txt
        leaves the lane `unbound-input`, since its receipt is derived again from the evidence."""
        evidence = self.evidence(None)
        self.assertEqual(self.main("receipt", "--evidence", str(evidence))[0], 0)
        (evidence / "credit.json").write_text(json.dumps({"refusals": []}))
        self.assertIsNone(self.aggregated(evidence)["reason"])
        (evidence / "run.txt").unlink()
        entry = self.aggregated(evidence)
        self.assertFalse(entry["complete"], entry)
        self.assertIn("unbound-input", entry["reason"])


class WorkspaceCredit(unittest.TestCase):
    """The paths a workspace lane's evidence takes to credit, for the cases of the files the lane's own guards read: the
    direct path, the import path and aggregation."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="kestrike-workspace-")
        self.addCleanup(self.temp.cleanup)

    def evidence(self):
        """A copy of a passing workspace lane's evidence, in a lanes directory of its own under its artifact's name."""
        evidence = Path(tempfile.mkdtemp(dir=self.temp.name)) / f"evidence-workspace-{RUN}-1"
        shutil.copytree(complete_evidence("workspace"), evidence)
        return evidence

    def main(self, *argv):
        """Run the script in-process under run 7, attempt 1, with the catalog admission and the census, which this
        evidence does not reach, left out; return (code, report)."""
        ci = {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}
        with mock.patch.dict(os.environ, ci), mock.patch.object(verify, "admit", return_value=[]), \
                mock.patch.object(verify, "census_judgment", return_value=([], [])), \
                contextlib.redirect_stdout(io.StringIO()) as stdout, contextlib.redirect_stderr(io.StringIO()):
            code = verify.main([*argv, "--job", "workspace", "--revision", REVISION])
        try:
            return code, json.loads(stdout.getvalue())
        except ValueError:
            self.fail(f"no JSON report: {stdout.getvalue()!r}")

    def credit(self, evidence):
        return self.main("credit", "--evidence", str(evidence))

    def saved(self, evidence):
        """Credit the lane's saved receipt as an imported one, read-only."""
        return self.main("credit", "--evidence", str(evidence), "--receipt", str(evidence / "receipt.json"), "--read-only")

    def imported(self, evidence):
        """Write the lane's receipt from the evidence as it stands, then credit it as an imported receipt."""
        code, report = self.main("receipt", "--evidence", str(evidence))
        self.assertEqual(code, 0, report)
        return self.saved(evidence)

    def aggregated(self, evidence):
        """The lane's entry at aggregation, beside a saved `credit.json` that holds no refusal."""
        (evidence / "credit.json").write_text(json.dumps({"refusals": []}))
        _, entries, _ = verify.aggregate(evidence.parent, "pull_request", expected(), INVENTORY)
        return {entry["lane"]: entry for entry in entries}["workspace"]

    def codes(self, report):
        return sorted({refusal["code"] for refusal in report["refusals"]})

    def reasons(self, report, code):
        """The reasons of the lane's own refusals under `code`, those that name no record."""
        return [refusal["reason"] for refusal in report["refusals"] if refusal["code"] == code and refusal["record"] is None]


class WorkspaceContract(WorkspaceCredit):
    """Credit of the workspace lane binds `contract.txt`, the output of the lane's protocol contract step, and reads the
    case's passing line from it again, on the direct path, the import path and at aggregation."""

    ABSENT = f"the protocol contract case {CONTRACT_CASE} has no passing line in the contract.txt the receipt binds"

    def test_the_honest_run_credits_on_each_path_and_its_receipt_binds_the_contract_output(self):
        evidence = self.evidence()
        code, report = self.credit(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        code, report = self.imported(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        self.assertTrue(self.aggregated(evidence)["complete"], self.aggregated(evidence))
        self.assertEqual(read_json(evidence / "receipt.json")["inputs"].get("contract.txt"), verify.sha256(evidence / "contract.txt"))

    def test_a_contract_output_that_changes_behind_the_lane_s_read_refuses_the_receipt_written_before_it(self):
        """The lane read the passing line, and the receipt holds the digest of the bytes it read. A later write that
        keeps the line, which a reader of the file as it stands passes, refuses that receipt on import: the file is
        `unbound-input`, and the bytes the receipt binds are gone, so no passing line is read from them. Aggregation
        derives a receipt from the changed file and refuses the saved one, which differs."""
        evidence = self.evidence()
        code, report = self.imported(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        with (evidence / "contract.txt").open("a") as out:
            out.write("a line written behind the lane's read\n")
        self.assertIn(f"test {CONTRACT_CASE} ... ok\n", (evidence / "contract.txt").read_text())
        code, report = self.saved(evidence)
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        self.assertIn("contract.txt changed since the receipt or is missing", self.reasons(report, "unbound-input"))
        self.assertEqual(self.reasons(report, "missing-result"), [self.ABSENT], report)
        entry = self.aggregated(evidence)
        self.assertEqual((entry["complete"], entry["reason"]), (False, "credit refused: ['unbound-input']"), entry)

    def test_a_contract_output_without_the_case_s_passing_line_is_refused_on_each_path(self):
        """Each file holds no line equal to the case's passing line: the run of a filter that selects no case, which
        exits 0, a failed case, the passing line with a word behind it, with a module before the case's name, with
        a carriage return at its end, and no file. The lane's failure record is absent, as it is where the file
        changed behind the lane's read, so the receipt completes, and credit's own read of the bound file refuses it."""
        whole = contract_output()
        files = (("no case", contract_output(None)), ("a failed case", contract_output("FAILED")),
                 ("a word behind the line", contract_output("ok (cached)")),
                 ("a longer case name", whole.replace(f"test {CONTRACT_CASE}", f"test outer::{CONTRACT_CASE}")),
                 ("carriage returns", whole.replace("\n", "\r\n")), ("no file", None))
        for name, text in files:
            with self.subTest(name):
                evidence = self.evidence()
                if text is None:
                    (evidence / "contract.txt").unlink()
                else:
                    (evidence / "contract.txt").write_bytes(text.encode())
                codes = ["missing-result"] if text is not None else ["missing-result", "unbound-input"]
                for path, (code, report) in (("direct", self.credit(evidence)), ("import", self.imported(evidence))):
                    self.assertEqual((code, report["completion"], self.codes(report)), (1, "completed", codes), (path, report))
                    self.assertEqual(self.reasons(report, "missing-result"), [self.ABSENT], (path, report))
                entry = self.aggregated(evidence)
                self.assertEqual((entry["complete"], entry["reason"]), (False, f"credit refused: {codes}"), entry)

    def test_a_receipt_that_binds_no_contract_output_is_refused_on_import_and_at_aggregation(self):
        """A completed workspace receipt names a digest for `contract.txt`. One that names none, as a receipt written
        before the file was a bound input does, is `unbound-input` beside evidence that holds the passing line, and
        binds no bytes to read the line from."""
        evidence = self.evidence()
        code, report = self.imported(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        receipt = read_json(evidence / "receipt.json")
        receipt["inputs"].pop("contract.txt", None)
        (evidence / "receipt.json").write_text(json.dumps(receipt))
        code, report = self.saved(evidence)
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        self.assertIn("the receipt binds no digest for contract.txt", self.reasons(report, "unbound-input"))
        self.assertEqual(self.reasons(report, "missing-result"), [self.ABSENT], report)
        entry = self.aggregated(evidence)
        self.assertEqual((entry["complete"], entry["reason"]), (False, "credit refused: ['unbound-input']"), entry)

    def test_a_lane_its_own_guard_failed_stays_a_tool_failure_under_the_lane_s_reason(self):
        """Where the contract run selects no case, the lane's guard fails the lane and records its reason. The receipt
        is then a tool failure under that reason, and credit adds no reading of its own to a lane that did not
        complete."""
        evidence = self.evidence()
        (evidence / "contract.txt").write_text(contract_output(None))
        reason = f"the protocol contract case {CONTRACT_CASE} did not run and pass; see contract.txt in the evidence"
        (evidence / "failure.txt").write_text(reason + "\n")
        for path, (code, report) in (("direct", self.credit(evidence)), ("import", self.imported(evidence))):
            self.assertEqual((code, report["completion"]), (1, "tool failure"), (path, report))
            self.assertEqual([(refusal["code"], refusal["reason"]) for refusal in report["refusals"]], [("tool-failure", reason)], (path, report))


class WorkspacePeak(WorkspaceCredit):
    """Credit of the workspace lane binds `peak-rss.txt`, the peak runner's record of the suite's test processes, and
    holds the library's test process to the lane's bound in it again, on the direct path, the import path and at
    aggregation."""

    NO_PEAK = f"the library's test process has no peak within its bound of {LIBRARY_PEAK_MIB} MiB in the peak-rss.txt the receipt binds"
    # One KiB over the bound, the least peak the bound refuses, and the line the lane's check prints for it.
    OVER = (LIBRARY_PEAK_MIB << 10) + 1
    ABOVE = (f"the library's test process {LIBRARY_BINARY} (exit 0) peaked at {LIBRARY_PEAK_MIB + 1} MiB resident, above its "
             f"bound of {LIBRARY_PEAK_MIB} MiB")

    def test_the_honest_run_credits_on_each_path_and_its_receipt_binds_the_peak_record(self):
        """A lane that ran clean credits, and its receipt names the record's digest: with the library's process at half
        its bound, at the bound itself, which the bound admits, and beside another target's process over the bound,
        since the bound holds the library's process alone."""
        other = f"kestrike_bind-2c3d4e5f6a7b8c9d\texit 0\t{self.OVER}\n"
        for name, record in (("half the bound", peak_record()), ("the bound", peak_record(LIBRARY_PEAK_MIB << 10)),
                             ("another process over the bound", peak_record() + other)):
            with self.subTest(name):
                evidence = self.evidence()
                (evidence / "peak-rss.txt").write_text(record)
                code, report = self.credit(evidence)
                self.assertEqual((code, report["refusals"]), (0, []), report)
                code, report = self.imported(evidence)
                self.assertEqual((code, report["refusals"]), (0, []), report)
                self.assertTrue(self.aggregated(evidence)["complete"], self.aggregated(evidence))
                self.assertEqual(read_json(evidence / "receipt.json")["inputs"].get("peak-rss.txt"), verify.sha256(evidence / "peak-rss.txt"))

    def test_a_peak_record_that_changes_behind_the_lane_s_read_refuses_the_receipt_written_before_it(self):
        """The lane held the library's process to its bound in the record, and the receipt holds the digest of the bytes
        it read. A later write that adds another process's row, which the lane's check of the file as it stands
        passes, refuses that receipt on import: the file is `unbound-input`, and the bytes the receipt binds are gone,
        so no peak is read from them. Aggregation derives a receipt from the changed file and refuses the saved one,
        which differs."""
        evidence = self.evidence()
        code, report = self.imported(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        with (evidence / "peak-rss.txt").open("a") as out:
            out.write("soak_cli-5b1f0c7d2a9e4c36\texit 0\t65536\n")
        check = [sys.executable, str(ROOT / "scripts/peak-rss.py"), "check", str(evidence / "peak-rss.txt"), "kestrike-[0-9a-f]+", str(LIBRARY_PEAK_MIB)]
        self.assertEqual(subprocess.run(check, capture_output=True, timeout=60, check=False).returncode, 0)
        code, report = self.saved(evidence)
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        self.assertIn("peak-rss.txt changed since the receipt or is missing", self.reasons(report, "unbound-input"))
        self.assertEqual(self.reasons(report, "missing-result"), [self.NO_PEAK], report)
        entry = self.aggregated(evidence)
        self.assertEqual((entry["complete"], entry["reason"]), (False, "credit refused: ['unbound-input']"), entry)

    def test_a_peak_record_without_the_library_s_process_within_its_bound_is_refused_on_each_path(self):
        """Each record holds no peak of the library's process within the bound: the process one KiB over the bound, alone
        and beside a second row of it within the bound, no row of it, the process of `net_unit` or of `failover_unit`,
        which run the library's unit tests of `net` and of `failover`, one KiB over the bound beside the others within
        it, no row of one of the two beside the others' within the bound, a last row cut short, a carriage return
        at each row's end, and no file. The lane's failure record is absent, as it is where the file changed behind the lane's
        read, so the receipt completes, and credit's own check of the bound file refuses it with the check's line."""
        whole, no_row = peak_record(), "is not a file name, an end and a peak in KiB parted by tabs"
        rows, returned = whole.splitlines(), whole.splitlines()[0] + "\r"

        def without(binary):
            return "".join(f"{row}\n" for row in rows if not row.startswith(binary))
        files = (("over the bound", peak_record(self.OVER), self.ABOVE),
                 ("over the bound beside a row within it", peak_record(self.OVER) + f"{LIBRARY_BINARY}\texit 0\t1024\n", self.ABOVE),
                 ("no row of the library's process", whole.split("\n", 1)[1],
                  "no peak resident memory recorded for a test process named kestrike-[0-9a-f]+ in peak-rss.txt"),
                 ("the process of net_unit over the bound", whole + f"{NET_UNIT_BINARY}\texit 0\t{self.OVER}\n",
                  f"the library's test process {NET_UNIT_BINARY} (exit 0) peaked at {LIBRARY_PEAK_MIB + 1} MiB resident, "
                  f"above its bound of {LIBRARY_PEAK_MIB} MiB"),
                 ("no row of the process of net_unit", without(NET_UNIT_BINARY),
                  "no peak resident memory recorded for a test process named net_unit-[0-9a-f]+ in peak-rss.txt"),
                 ("the process of failover_unit over the bound", whole + f"{FAILOVER_UNIT_BINARY}\texit 0\t{self.OVER}\n",
                  f"the library's test process {FAILOVER_UNIT_BINARY} (exit 0) peaked at {LIBRARY_PEAK_MIB + 1} MiB resident, "
                  f"above its bound of {LIBRARY_PEAK_MIB} MiB"),
                 ("no row of the process of failover_unit", without(FAILOVER_UNIT_BINARY),
                  "no peak resident memory recorded for a test process named failover_unit-[0-9a-f]+ in peak-rss.txt"),
                 ("a row cut short", whole[:-1], f"peak-rss.txt line 5 ends with no newline, as a row cut short does: {rows[4]!r}"),
                 ("carriage returns", whole.replace("\n", "\r\n"), f"peak-rss.txt line 1 {no_row}: {returned!r}"),
                 ("no file", None, None))
        for name, text, line in files:
            with self.subTest(name):
                evidence = self.evidence()
                if text is None:
                    (evidence / "peak-rss.txt").unlink()
                else:
                    (evidence / "peak-rss.txt").write_bytes(text.encode())
                codes = ["missing-result"] if text is not None else ["missing-result", "unbound-input"]
                reason = self.NO_PEAK if line is None else f"{self.NO_PEAK}: {line}"
                for path, (code, report) in (("direct", self.credit(evidence)), ("import", self.imported(evidence))):
                    self.assertEqual((code, report["completion"], self.codes(report)), (1, "completed", codes), (path, report))
                    self.assertEqual(self.reasons(report, "missing-result"), [reason], (path, report))
                entry = self.aggregated(evidence)
                self.assertEqual((entry["complete"], entry["reason"]), (False, f"credit refused: {codes}"), entry)

    def test_a_receipt_that_binds_no_peak_record_is_refused_on_import_and_at_aggregation(self):
        """A completed workspace receipt names a digest for `peak-rss.txt`. One that names none, as a receipt written
        before the file was a bound input does, is `unbound-input` beside evidence whose record holds the library's
        process within its bound, and binds no bytes to hold the process to the bound in."""
        evidence = self.evidence()
        code, report = self.imported(evidence)
        self.assertEqual((code, report["refusals"]), (0, []), report)
        receipt = read_json(evidence / "receipt.json")
        receipt["inputs"].pop("peak-rss.txt", None)
        (evidence / "receipt.json").write_text(json.dumps(receipt))
        code, report = self.saved(evidence)
        self.assertEqual((code, self.codes(report)), (1, ["missing-result", "unbound-input"]), report)
        self.assertIn("the receipt binds no digest for peak-rss.txt", self.reasons(report, "unbound-input"))
        self.assertEqual(self.reasons(report, "missing-result"), [self.NO_PEAK], report)
        entry = self.aggregated(evidence)
        self.assertEqual((entry["complete"], entry["reason"]), (False, "credit refused: ['unbound-input']"), entry)

    def test_a_lane_its_own_bound_failed_stays_a_tool_failure_under_the_lane_s_reason(self):
        """Where the library's process peaked over the bound, the lane's check fails the lane ahead of the contract
        step and records its line. The receipt is then a tool failure under that line, and credit adds no check of its
        own to a lane that did not complete."""
        evidence = self.evidence()
        (evidence / "peak-rss.txt").write_text(peak_record(self.OVER))
        (evidence / "contract.txt").unlink()
        (evidence / "failure.txt").write_text(self.ABOVE + "\n")
        for path, (code, report) in (("direct", self.credit(evidence)), ("import", self.imported(evidence))):
            self.assertEqual((code, report["completion"]), (1, "tool failure"), (path, report))
            self.assertEqual([(refusal["code"], refusal["reason"]) for refusal in report["refusals"]], [("tool-failure", self.ABOVE)], (path, report))


def synthetic_checker_judge(job, module, evidence, revision, ci=None):
    """A checker judge over the evidence `Aggregate.checker_lane` writes: the receipt it derives is the lane's
    `judged.json`, and the lane's `report.json` is its report when it credits exactly a completed judgment, beside, for
    quint, the join's `shards` and `cases`."""
    judged, report = read_json(Path(evidence) / "judged.json"), read_json(Path(evidence) / "report.json")
    if job == "quint":
        report = {key: value for key, value in report.items() if key not in ("shards", "cases")}
    return judged, report == {"credited": judged["completion"] == "completed"}


class Aggregate(unittest.TestCase):
    """The aggregate gate over downloaded lane evidence."""

    INVENTORY = select.load_inventory(select.INVENTORY)

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.lanes = Path(self.tmp.name)
        judge = mock.patch.object(verify, "derive_checker_receipt", synthetic_checker_judge)
        judge.start()
        self.addCleanup(judge.stop)

    def tearDown(self):
        self.tmp.cleanup()

    def checker_lane(self, path, job, module, executed, completion, attempt, executions):
        """Write a checker lane's synthetic evidence: a placeholder for each file the receipt binds, the report and
        `judged.json`, the receipt `synthetic_checker_judge` derives, which credits every record of the job and its
        credited modules besides the `executed` names, and the same receipt as the lane's `receipt.json`. A quint lane
        also holds an empty directory under `shards/` for each shard artifact its manifest names."""
        path.mkdir()
        files = verify.lane_evidence(job, module)
        for name in files:
            (path / name).write_text(f"{name}\n")
        (path / "pins.txt").write_text("- pinned\n")
        (path / "report.json").write_text(json.dumps({"credited": completion == "completed"}))
        modules = verify.credited_modules(job, module) if job in verify.PROFILED else {None}
        records = [r for r in CATALOG["records"] if r["job"] == job and (job not in verify.PROFILED or r.get("module") in modules)]
        names = {*executed, *(test for r in records for test in r["tests"]), *(c["test"] for r in records for c in r["controls"])}
        if job == "quint":
            names -= set(read_json(verify.CHECKER_JOBS["quint"]).get("blocked", {}))
            # The join's report names its cases and the manifest of both shard artifacts of this run and attempt.
            shards = {f"quint-shard-{index}-{RUN}-{attempt}": {"cases": 1} for index in (0, 1)}
            (path / "quint-shards.json").write_text(json.dumps(shards))
            for shard in shards:
                (path / verify.QUINT_SHARDS / shard).mkdir(parents=True)
            (path / "report.json").write_text(json.dumps({"credited": completion == "completed", "shards": shards,
                                                          "cases": {name: {} for name in names}}))
        inputs = {str(committed.relative_to(ROOT)): verify.sha256(committed)
                  for committed in (*verify.COMMITTED, *verify.checker_inputs(job))}
        inputs.update({name: verify.sha256(path / name) for name in files})
        if job == "quint":
            inputs.update({name: verify.sha256(path / name) for name in ("report.json", "quint-shards.json")})
        receipt = {"job": job, "module": module, "completion": completion, "executed": sorted(names),
                   "executions": len(names) if executions is None else executions, "revision": REVISION, "failed": [],
                   "inputs": inputs, "tool": {"provenance": ["- pinned"]}, "selection": {"credited": True},
                   "ci": {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": attempt}}
        (path / "judged.json").write_text(json.dumps(receipt))
        (path / "receipt.json").write_text(json.dumps(receipt))
        (path / "credit.json").write_text(json.dumps({"refusals": []}))

    @staticmethod
    def judged_refusal(path):
        """Drop one record's test from the checker lane's derived and saved receipts alike, so the judgment refuses
        while the lane's `credit.json` holds no refusal."""
        for name in ("judged.json", "receipt.json"):
            receipt = read_json(path / name)
            job = receipt["job"]
            test = next(t for r in CATALOG["records"] if r["job"] == job for t in r["tests"])
            receipt["executed"].remove(test)
            (path / name).write_text(json.dumps(receipt))

    def lane(self, name, job, module=None, executed=(), executions=None, completion="completed", attempt="1", drop=None,
             edit=None):
        """Write a lane's receipt, and for a lane of a job no judge derives a `credit.json` with no refusals. A lane whose report a selection judge writes
        holds complete evidence, a qualified test lane's a run of `executed` and `drop` removed from its run after
        its report is written, and every other's the evidence `complete_evidence` writes, which `edit` then changes;
        the tool derives its receipt, whose `executions`, `completion` and `attempt` the arguments then replace,
        and its `executed` too where they differ."""
        path = self.lanes / name
        if verify.selection_args(job, module) is not None:
            if job in verify.QUALIFIED:
                qualified_evidence(path, job, ran=executed, drop=drop)
            else:
                shutil.copytree(complete_evidence(job, module), path)
                if edit is not None:
                    edit(path)
            receipt = lane_receipt(job, module, path)
            receipt["completion"] = completion
            receipt["ci"]["GITHUB_RUN_ATTEMPT"] = attempt
            if executions is not None:
                receipt["executions"] = executions
            if job not in verify.QUALIFIED and executed and sorted(executed) != receipt["executed"]:
                receipt["executed"] = sorted(executed)
            (path / "receipt.json").write_text(json.dumps(receipt))
            return
        if job in verify.CHECKER_JOBS:
            self.checker_lane(path, job, module, executed, completion, attempt, executions)
            if edit is not None:
                edit(path)
            return
        if job in verify.FUZZ:
            path.mkdir()
            (path / "fuzz.json").write_text(json.dumps(COMPLETED_FUZZ))
            fuzz_logs(path)
            (path / "pins.txt").write_text("- cargo-fuzz 0.13.2\n")
            receipt = lane_receipt(job, module, path)
            receipt["completion"] = completion
            receipt["ci"]["GITHUB_RUN_ATTEMPT"] = attempt
            if executions is not None:
                receipt["executions"] = executions
            (path / "receipt.json").write_text(json.dumps(receipt))
            return
        path.mkdir()
        receipt = {"job": job, "module": module, "completion": completion, "executed": sorted(executed),
                   "executions": len(executed) if executions is None else executions, "revision": REVISION,
                   "ci": {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": attempt}}
        (path / "receipt.json").write_text(json.dumps(receipt))
        (path / "credit.json").write_text(json.dumps({"refusals": []}))

    def activate(self, jobs, tier):
        name = "FAST_JOBS" if tier == "fast" else "HEAVY_JOBS"
        patch = mock.patch.object(verify, name, (*getattr(verify, name), *jobs))
        patch.start()
        self.addCleanup(patch.stop)
        pending = mock.patch.object(verify, "PENDING_JOBS", {key: reason for key, reason in verify.PENDING_JOBS.items() if key not in jobs})
        pending.start()
        self.addCleanup(pending.stop)

    def barriers(self, credited=True):
        """Write the barrier lane's evidence: an extents record whose every site holds a sufficient barrier, the
        first site's none when `credited` is false, and the report, identity and pins the lane writes beside it."""
        path = self.lanes / "evidence-barriers-7-1"
        barrier_evidence(path, credited)

    def fast(self, rc11=None):
        self.lane("evidence-workspace-7-1", "workspace")
        self.lane("evidence-rc11-7-1", "rc11", executed=rc11 or read_json(verify.CHECKER_JOBS["rc11"])["tests"])
        if "barriers" in verify.FAST_JOBS:
            self.barriers()
        for lane in ("campaigns", "search"):
            self.lane(f"evidence-{lane}-7-1", lane, executed=select.selection_of(self.INVENTORY["qualified"][lane]))
        self.lane("evidence-fuzz-smoke-7-1", "fuzz-smoke", executed=["x"])

    def heavy(self, profile):
        inventory = self.INVENTORY
        sweep = inventory["miri_sweep"]
        for lane in ("long-run", "search-nightly", "isa-x86-64", "isa-aarch64"):
            if lane not in verify.HEAVY_JOBS:
                continue
            self.lane(f"evidence-{lane}-7-1", lane, executed=select.selection_of(inventory["qualified"][lane]))
        self.lane("evidence-miri-7-1", "miri")
        self.lane("evidence-sweep-7-1", "sweep")
        for module in inventory["loom"]:
            self.lane(f"evidence-loom-{module}-7-1", "loom", module)
        profiles = read_json(verify.CHECKER_JOBS["genmc"])["profiles"]
        cases = profiles["pr"] + (profiles["scheduled"] if profile == "scheduled" else [])
        self.lane("evidence-genmc-7-1", "genmc", profile, executed=cases)
        for job in ("fuzz", "verus"):
            self.lane(f"evidence-{job}-7-1", job, executed=["x"])
        self.lane("evidence-asan-7-1", "asan")
        for job in ("kani", "tlc"):
            self.lane(f"evidence-{job}-7-1", job, profile, executed=["x"])
        self.lane("evidence-quint-7-1", "quint", executed=sorted(set(read_json(verify.CHECKER_JOBS["quint"])["tests"]) - set(read_json(verify.CHECKER_JOBS["quint"]).get("blocked", {}))))
        if "qemu" in verify.HEAVY_JOBS:
            self.lane("evidence-qemu-7-1", "qemu")

    def verdict(self, event="pull_request", attempt="1"):
        complete, entries, other = verify.aggregate(self.lanes, event, expected(attempt), self.INVENTORY)
        return complete, {entry["lane"]: entry for entry in entries}, other

    def test_quint_aggregation_accepts_the_unblocked_domain_and_reports_the_gate(self):
        self.fast()
        self.heavy("scheduled")
        complete, entries, _ = self.verdict("schedule")
        self.assertTrue(complete, entries)
        self.assertTrue(entries["quint"]["complete"])
        self.assertEqual(set(entries["quint"]["blocked"]),
                         {"detect-fixed-incident-progress", "detect-declared-progress", "preserve-p4-retention-proposed"})

    def test_a_complete_pull_request_run_reports_each_lanes_executed_domain(self):
        self.fast()
        complete, lanes, _ = self.verdict()
        self.assertTrue(complete, lanes)
        self.assertEqual(set(lanes), {"workspace", "rc11", "campaigns", "search", "fuzz-smoke", *verify.PENDING_JOBS})
        self.assertEqual(lanes["campaigns"]["executed"], len(select.selection_of(self.INVENTORY["qualified"]["campaigns"])))
        self.assertTrue(lanes["barriers"]["pending"])
        self.assertFalse(lanes["barriers"]["complete"])
        self.assertNotIn("executions", lanes["barriers"])
        self.assertEqual(lanes["rc11"]["executed"], len(read_json(verify.CHECKER_JOBS["rc11"])["tests"]))

    def test_a_complete_scheduled_run_credits_every_domain_and_the_two_reader_cases(self):
        self.fast()
        self.heavy("scheduled")
        complete, lanes, _ = self.verdict("schedule")
        self.assertTrue(complete, {name: entry["reason"] for name, entry in lanes.items() if entry["reason"]})
        sweep = INVENTORY["miri_sweep"]
        self.assertEqual(lanes["sweep"]["executions"], sweep["seeds"] * len(sweep["tests"]))
        self.assertEqual(lanes["miri"]["executed"], len(INVENTORY["miri"]["tests"]))
        self.assertEqual({name for name in lanes if name.startswith("loom ")}, {f"loom {module}" for module in INVENTORY["loom"]})
        self.assertIn("genmc scheduled", lanes)
        long_run = len(select.selection_of(INVENTORY["qualified"]["long-run"]))
        self.assertEqual((lanes["long-run"]["executions"], lanes["long-run"]["executed"]), (long_run, long_run))
        nightly = len(select.selection_of(INVENTORY["qualified"]["search-nightly"]))
        self.assertEqual((lanes["search-nightly"]["executions"], lanes["search-nightly"]["executed"]), (nightly, nightly))

    def test_a_pull_request_lane_that_did_not_run_or_ran_short_leaves_the_gate_incomplete(self):
        selection = select.selection_of(self.INVENTORY["qualified"]["campaigns"])
        for event in ("pull_request", "push", "schedule"):
            for name, receipt, reason in (
                ("missing artifact", None, "no receipt"),
                ("skipped selection", dict(executed=selection[1:]), "'selection-refused'"),
                ("repeated run", dict(executed=selection, executions=len(selection) + 1), "credit refused: ['unbound-input']"),
                ("blocked row", dict(executed=selection, drop=select_fixture.ROW_LINES["fleet-replay"][-1]),
                 "credit refused: ['raw-selection-mismatch']"),
            ):
                with self.subTest(event=event, case=name):
                    for path in list(self.lanes.iterdir()):
                        shutil.rmtree(path)
                    self.fast()
                    if event == "schedule":
                        self.heavy("scheduled")
                    shutil.rmtree(self.lanes / "evidence-campaigns-7-1")
                    if receipt is not None:
                        self.lane("evidence-campaigns-7-1", "campaigns", **receipt)
                    complete, lanes, _ = self.verdict(event)
                    self.assertFalse(complete)
                    self.assertIn(reason, lanes["campaigns"]["reason"])

    def test_the_long_run_lane_credits_its_cases_executed_once_on_heavy_events_only(self):
        gate = select.selection_of(self.INVENTORY["qualified"]["long-run"])
        cases = {
            "zero selection": (dict(executed=(), executions=0), "'selection-refused', 'zero-executions'"),
            "a repeated run": (dict(executed=gate, executions=len(gate) + 1), "credit refused: ['unbound-input']"),
            "another case": (dict(executed=["long_run::another"]), "'selection-refused'"),
            "interrupted": (dict(executed=gate, completion="timeout"), "completion timeout"),
            "refused selection": (dict(executed=gate, drop=select_fixture.ROW_LINES["long-run-gate"][0]),
                                  "credit refused: ['raw-selection-mismatch']"),
        }
        for event in ("schedule", "workflow_dispatch"):
            for name, (receipt, reason) in cases.items():
                with self.subTest(event=event, case=name):
                    for path in list(self.lanes.iterdir()):
                        shutil.rmtree(path)
                    self.fast()
                    self.heavy("scheduled" if event == "schedule" else "pr")
                    shutil.rmtree(self.lanes / "evidence-long-run-7-1")
                    self.lane("evidence-long-run-7-1", "long-run", **receipt)
                    complete, lanes, _ = self.verdict(event)
                    self.assertFalse(complete)
                    self.assertIn(reason, lanes["long-run"]["reason"])
            with self.subTest(event=event, case="missing artifact"):
                shutil.rmtree(self.lanes / "evidence-long-run-7-1")
                complete, lanes, _ = self.verdict(event)
                self.assertFalse(complete)
                self.assertIn("no receipt", lanes["long-run"]["reason"])
        for event in ("pull_request", "push"):
            with self.subTest(event=event):
                for path in list(self.lanes.iterdir()):
                    shutil.rmtree(path)
                self.fast()
                complete, lanes, _ = self.verdict(event)
                self.assertTrue(complete, lanes)
                self.assertNotIn("long-run", lanes)
                self.lane("evidence-long-run-7-1", "long-run", executed=gate)
                self.lane("evidence-search-nightly-7-1", "search-nightly",
                          executed=select.selection_of(self.INVENTORY["qualified"]["search-nightly"]))
                complete, lanes, _ = self.verdict(event)
                self.assertFalse(complete)
                self.assertIn("does not select", lanes["long-run"]["reason"])
                self.assertIn("does not select", lanes["search-nightly"]["reason"])

    def test_a_dispatched_run_needs_the_pr_profile_and_refuses_two_reader_cases(self):
        self.fast()
        self.heavy("scheduled")
        complete, lanes, _ = self.verdict("workflow_dispatch")
        self.assertFalse(complete)
        self.assertIn("does not select", lanes["genmc scheduled"]["reason"])
        self.assertIn("no receipt", lanes["genmc pr"]["reason"])

    def test_a_pr_genmc_receipt_with_a_two_reader_case_is_outside_its_domain(self):
        self.fast()
        self.heavy("pr")
        profiles = read_json(verify.CHECKER_JOBS["genmc"])["profiles"]
        for name in ("receipt.json", "judged.json"):
            receipt = self.lanes / "evidence-genmc-7-1" / name
            data = json.loads(receipt.read_text())
            data["executed"] = sorted(profiles["pr"] + profiles["scheduled"][:1])
            receipt.write_text(json.dumps(data))
        complete, lanes, _ = self.verdict("workflow_dispatch")
        self.assertFalse(complete)
        self.assertIn("outside the domain", lanes["genmc pr"]["reason"])

    def test_each_incomplete_lane_leaves_the_gate_unsuccessful(self):
        tests = sorted(read_json(verify.CHECKER_JOBS["rc11"])["tests"])
        cases = {
            "skipped prerequisite": (lambda: None, "no receipt"),
            "zero execution": (lambda: self.lane("evidence-rc11-7-1", "rc11", executed=tests, executions=0), "zero-executions"),
            "refused credit": (lambda: self.lane("evidence-rc11-7-1", "rc11", executed=tests, edit=self.judged_refusal), "credit refused"),
            "checker cutoff": (lambda: self.lane("evidence-rc11-7-1", "rc11", executed=tests, completion="exhausted"), "completion exhausted"),
            "canceled process group": (lambda: self.lane("evidence-rc11-7-1", "rc11", executed=tests, completion="timeout"), "completion timeout"),
            "count-matched wrong domain": (lambda: self.lane("evidence-rc11-7-1", "rc11", executed=tests[1:] + ["another"]), "outside the domain"),
        }
        for name, (make, reason) in cases.items():
            with self.subTest(case=name):
                for path in self.lanes.iterdir():
                    for item in path.iterdir():
                        item.unlink()
                    path.rmdir()
                self.lane("evidence-workspace-7-1", "workspace", executed=["a"], executions=1)
                make()
                complete, lanes, _ = self.verdict()
                self.assertFalse(complete)
                self.assertIn(reason, lanes["rc11"]["reason"])

    def test_a_partial_seed_range_and_a_missing_artifact_are_incomplete(self):
        """A sweep whose run lost its last seed block beside the report that judged the whole range is refused."""
        self.fast()
        self.heavy("scheduled")
        shutil.rmtree(self.lanes / "evidence-sweep-7-1")
        last = f"Trying seed: {INVENTORY['miri_sweep']['seeds'] - 1}\n"

        def cut(path):
            run = (path / "run.txt").read_text()
            (path / "run.txt").write_text(run[:run.index(last)])

        self.lane("evidence-sweep-7-1", "sweep", edit=cut)
        for item in (self.lanes / "evidence-loom-fill_model-7-1").iterdir():
            item.unlink()
        complete, lanes, _ = self.verdict("schedule")
        self.assertFalse(complete)
        self.assertIn("'raw-selection-mismatch'", lanes["sweep"]["reason"])
        self.assertIn("no receipt", lanes["loom fill_model"]["reason"])

    def test_a_declared_loom_ignore_leaves_the_module_domain(self):
        """The module's domain is its declared tests less its declared ignores; the lane's credit, judged from its
        evidence against the committed inventory, is the selection judge's."""
        inventory = copy.deepcopy(self.INVENTORY)
        declared = inventory["loom"]["fill_model"]
        declared["ignored"] = declared["tests"][:1]
        domain, count = verify.lane_domains("schedule", inventory)[("loom", "fill_model")]
        self.assertEqual((domain, count), (set(declared["tests"][1:]), None))

    def test_an_uncredited_barrier_scan_is_incomplete(self):
        self.activate(("barriers",), "fast")
        self.lane("evidence-workspace-7-1", "workspace", executed=["a"], executions=1)
        self.lane("evidence-rc11-7-1", "rc11", executed=read_json(verify.CHECKER_JOBS["rc11"])["tests"])
        self.barriers(credited=False)
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("credit refused", lanes["barriers"]["reason"])

    def test_a_lane_credits_only_under_the_complete_expected_identity(self):
        self.activate(("barriers",), "fast")

        def edit(path, change):
            data = json.loads(path.read_text())
            change(data)
            path.write_text(json.dumps(data))

        receipt = self.lanes / "evidence-rc11-7-1" / "receipt.json"
        report = self.lanes / "evidence-barriers-7-1" / "report.json"
        identity = self.lanes / "evidence-barriers-7-1" / "identity.json"
        for name, path, change, lane, reason in (
            ("no revision", receipt, lambda data: data.pop("revision"), "rc11",
             f"records revision None, not the expected {REVISION!r}"),
            ("another revision", receipt, lambda data: data.update(revision="b" * 40), "rc11",
             f"records revision {'b' * 40!r}, not the expected {REVISION!r}"),
            ("no run", receipt, lambda data: data["ci"].pop("GITHUB_RUN_ID"), "rc11", "records run None, not the expected '7'"),
            ("another run", receipt, lambda data: data["ci"].update(GITHUB_RUN_ID="8"), "rc11",
             "records run '8', not the expected '7'"),
            ("no attempt", receipt, lambda data: data["ci"].pop("GITHUB_RUN_ATTEMPT"), "rc11",
             "records attempt None, not the expected '1'"),
            ("a barrier report without its revision", report, lambda data: data.pop("identity"), "barriers",
             f"records revision None, not the expected {REVISION!r}"),
            ("a barrier report whose build identity names another run", report,
             lambda data: data["identity"]["ci"].update(GITHUB_RUN_ID="8"), "barriers", "records run '8', not the expected '7'"),
            ("a barrier report whose scan names another run than its build identity", report,
             lambda data: data["ci"].update(GITHUB_RUN_ID="8"), "barriers", "credit refused: ['identity']"),
            ("a barrier identity file naming another revision than the report embeds", identity,
             lambda data: data.update(revision="b" * 40), "barriers", "credit refused: ['identity']"),
            ("a barrier identity file naming another run than the report embeds", identity,
             lambda data: data["ci"].update(GITHUB_RUN_ID="8"), "barriers", "credit refused: ['identity']"),
            ("a barrier identity file with a build field the report does not embed", identity,
             lambda data: data.update(lto="fat"), "barriers", "credit refused: ['identity']"),
        ):
            with self.subTest(name):
                shutil.rmtree(self.lanes)
                self.lanes.mkdir()
                self.fast()
                complete, lanes, _ = self.verdict()
                self.assertTrue(complete, lanes)
                edit(path, change)
                complete, lanes, other = self.verdict()
                self.assertFalse(complete)
                self.assertEqual(other, [])
                self.assertIn(reason, lanes[lane]["reason"])
        for name, damage in (("a barrier report without its identity file", Path.unlink),
                             ("a barrier report beside an unreadable identity file", lambda path: path.write_text("{"))):
            with self.subTest(name):
                shutil.rmtree(self.lanes)
                self.lanes.mkdir()
                self.fast()
                damage(identity)
                complete, lanes, other = self.verdict()
                self.assertFalse(complete)
                self.assertEqual(other, [])
                self.assertIn("credit refused: ['identity']", lanes["barriers"]["reason"])
        with self.subTest("an advisory lane of another run"):
            shutil.rmtree(self.lanes)
            self.lanes.mkdir()
            self.fast()
            self.heavy("scheduled")
            edit(self.lanes / "evidence-asan-7-1" / "receipt.json", lambda data: data["ci"].update(GITHUB_RUN_ID="8"))
            complete, lanes, _ = self.verdict("schedule")
            self.assertTrue(complete, lanes)
            self.assertEqual((lanes["asan"]["complete"], lanes["asan"]["advisory"]), (False, True))
            self.assertIn("records run '8'", lanes["asan"]["reason"])
        for missing in ("--revision", "--run", "--run-attempt"):
            with self.subTest(f"no {missing}"):
                argv = list(IDENTITY)
                del argv[argv.index(missing):argv.index(missing) + 2]
                out, err = io.StringIO(), io.StringIO()
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as stop:
                    verify.main(["aggregate", "--lanes", str(self.lanes), "--event", "pull_request", *argv])
                self.assertEqual(stop.exception.code, 2)
                self.assertEqual(out.getvalue(), "", "a usage error prints no credit report")
                self.assertIn("aggregate needs the expected --revision, --run and --run-attempt", err.getvalue())
        with self.assertRaises(ValueError):
            verify.aggregate(self.lanes, "pull_request", {"revision": "", "run": RUN, "attempt": "1"}, self.INVENTORY)

    def test_a_rerun_reads_only_its_own_attempt_and_keeps_the_first_failure(self):
        self.fast()
        self.lane("evidence-workspace-7-2", "workspace", executed=["a"], executions=1, attempt="2")
        complete, lanes, other = self.verdict(attempt="1")
        self.assertTrue(complete)
        self.assertEqual(other, [{"lane": "evidence-workspace-7-2", "attempt": "2"}])
        complete, lanes, other = self.verdict(attempt="2")
        self.assertFalse(complete)
        self.assertIn("no receipt", lanes["rc11"]["reason"])
        self.assertIn("no receipt", lanes["campaigns"]["reason"])
        self.assertEqual(len(other), 5)

    def test_a_scheduled_run_refuses_a_pr_profile_genmc_receipt(self):
        self.fast()
        self.heavy("pr")
        complete, lanes, _ = self.verdict("schedule")
        self.assertFalse(complete)
        self.assertIn("does not select", lanes["genmc pr"]["reason"])
        self.assertIn("no receipt", lanes["genmc scheduled"]["reason"])

    def test_a_barrier_report_short_of_the_declared_sites_is_incomplete(self):
        self.activate(("barriers",), "fast")
        self.fast()
        report = self.lanes / "evidence-barriers-7-1" / "report.json"
        data = json.loads(report.read_text())
        data["sites"] = data["sites"][:-1]
        report.write_text(json.dumps(data))
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("raw-scan-mismatch", lanes["barriers"]["reason"])

    def test_an_artifact_without_its_receipt_is_told_apart_from_a_lane_that_never_ran(self):
        self.fast()
        for item in (self.lanes / "evidence-rc11-7-1").iterdir():
            item.unlink()
        (self.lanes / "evidence-preflight-7-1").mkdir()
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("evidence-rc11-7-1 holds no receipt", lanes["rc11"]["reason"])
        self.assertNotIn("preflight", lanes)

    def test_a_truncated_receipt_is_only_its_lanes_incomplete_entry(self):
        self.fast()
        (self.lanes / "evidence-rc11-7-1" / "receipt.json").write_text("{")
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO()):
            code = verify.main(["aggregate", "--lanes", str(self.lanes), "--event", "pull_request", *IDENTITY])
        self.assertEqual(code, verify.REFUSED)
        lanes = {entry["lane"]: entry for entry in json.loads(out.getvalue())["lanes"]}
        self.assertIn("evidence-rc11-7-1 is left unread", lanes["rc11"]["reason"])
        self.assertIsNone(lanes["workspace"]["reason"])

    def test_a_wrong_shape_receipt_is_its_own_lanes_incomplete_entry(self):
        """A saved receipt that parses and is no receipt, as a whole or in its `ci`, `job`, `module` or `executed`,
        leaves its own lane incomplete; the aggregate returns and judges the other lanes. A null module is a
        receipt's own shape. A receipt without a `job`, or with an empty one, names no lane: its artifact is left
        unread under its own lane's entry with that reason, no entry is listed under a null or empty lane, and an
        import of it is refused as `unbound-input` with the same gap."""
        self.fast()
        path = self.lanes / "evidence-workspace-7-1" / "receipt.json"
        saved = verify.read_json(path)
        for field in (None, "ci", "job", "module", "executed"):
            for value in (None, [], "x", 7, {"a": []}, {"a": "x"}, [[]], True):
                if field == "module" and value is None:
                    continue
                with self.subTest(field=field, value=value):
                    path.write_text(json.dumps(value if field is None else {**saved, field: value}))
                    complete, lanes, _ = self.verdict()
                    self.assertFalse(complete)
                    self.assertFalse(lanes["workspace"]["complete"], lanes["workspace"])
                    self.assertEqual([lanes[lane]["reason"] for lane in ("rc11", "campaigns", "search")], [None] * 3)
        for value in ([], "x", 7, True):
            with self.subTest(document=value):
                path.write_text(json.dumps(value))
                self.assertIn("evidence-workspace-7-1 is left unread", self.verdict()[1]["workspace"]["reason"])
        unnamed = {"no job": {key: value for key, value in saved.items() if key != "job"}, "an empty job": {**saved, "job": ""}}
        for name, receipt in unnamed.items():
            path.write_text(json.dumps(receipt))
            complete, lanes, _ = self.verdict()
            with self.subTest(name, entry="its own lane's"):
                self.assertFalse(complete)
                self.assertEqual(lanes["workspace"]["reason"],
                                 "the lane's artifact evidence-workspace-7-1 is left unread: the receipt names no job")
                self.assertEqual([lanes[lane]["reason"] for lane in ("rc11", "campaigns", "search")], [None] * 3)
            with self.subTest(name, entry="none under a lane without a name"):
                self.assertFalse({None, ""} & set(lanes))
            with self.subTest(name, path="import"):
                code, report = credit_in_process("credit", "--job", "workspace", "--evidence", str(path.parent), "--revision", REVISION,
                                                 "--receipt", str(path), "--read-only")
                self.assertEqual(code, 1, report)
                self.assertIn(("unbound-input", "the imported receipt has no receipt's shape: the receipt names no job"),
                              [(refusal["code"], refusal["reason"]) for refusal in report["refusals"]])

    def test_a_lane_of_a_job_no_judge_derives_is_unbound_lane_whatever_its_saved_credit_holds(self):
        """No credited workflow job and no lane an event selects lacks a judge in this checkout, and a lane of a job
        without one is `unbound-lane` at aggregation: its saved `credit.json` is left unread, one that credits
        included."""
        select = verify.load_select_tests()
        lanes = [(job, module) for job, declared in JOBS.items() if declared["credit"]
                 for module in verify.modules_of(job, self.INVENTORY)]
        lanes += [key for event in verify.EVENT_HEAVY for key in verify.lane_domains(event, self.INVENTORY) if key[0] != "barriers"]
        self.assertEqual([key for key in lanes if key[0] not in verify.CHECKER_JOBS and key[0] not in verify.FUZZ
                          and verify.selection_args(*key) is None], [])
        path = self.lanes / "evidence-other-7-1"
        path.mkdir()
        receipt = {"job": "other", "module": None, "completion": "completed", "executed": ["x"], "executions": 1,
                   "revision": REVISION, "ci": {"GITHUB_RUN_ID": RUN, "GITHUB_RUN_ATTEMPT": "1"}}
        for saved in ({"refusals": []}, None):
            with self.subTest(saved=saved):
                if saved is not None:
                    (path / "credit.json").write_text(json.dumps(saved))
                else:
                    (path / "credit.json").unlink()
                refusals = verify.recredit(select, CATALOG, self.INVENTORY, receipt, path, expected())
                self.assertEqual([r["code"] for r in refusals], ["unbound-lane"], refusals)

    def test_an_advisory_lane_reports_its_gap_without_holding_the_gate(self):
        def repeated():
            self.lane("evidence-asan-7-1-again", "asan", executed=["x"])

        def refused():
            shutil.rmtree(self.lanes / "evidence-asan-7-1")
            self.lane("evidence-asan-7-1", "asan", edit=lambda path: (path / "qualified.json").write_text("{}"))

        def absent():
            shutil.rmtree(self.lanes / "evidence-asan-7-1")

        def truncated():
            (self.lanes / "evidence-asan-7-1" / "report.json").write_text("{")

        for name, edit, reason in (("repeated", repeated, "2 receipts"), ("refused", refused, "'unqualified'"),
                                   ("absent", absent, "no receipt"), ("truncated report", truncated, "'unbound-input'")):
            with self.subTest(case=name):
                shutil.rmtree(self.lanes)
                self.lanes.mkdir()
                self.fast()
                self.heavy("scheduled")
                edit()
                complete, lanes, _ = self.verdict("schedule")
                self.assertTrue(complete, lanes)
                self.assertEqual((lanes["asan"]["complete"], lanes["asan"]["advisory"]), (False, True))
                self.assertIn(reason, lanes["asan"]["reason"])
                out, err = io.StringIO(), io.StringIO()
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                    code = verify.main(["aggregate", "--lanes", str(self.lanes), "--event", "schedule", *IDENTITY])
                self.assertEqual((code, json.loads(out.getvalue())["refusals"]), (verify.ADMITTED, []))
                self.assertIn("- asan: advisory, incomplete, ", err.getvalue())
        self.assertEqual(verify.ADVISORY_JOBS, ("asan",))
        self.assertTrue(set(verify.ADVISORY_JOBS) <= set(verify.HEAVY_JOBS))

    def test_the_guest_receipt_follows_the_qemu_jobs_state(self):
        """Pending, a guest receipt lies outside every event's selection; heavy, the schedule selects the guest
        domain's exact ID and credits it from one receipt."""
        self.fast()
        self.heavy("scheduled")
        self.assertIn("qemu", (*verify.PENDING_JOBS, *verify.HEAVY_JOBS))
        if "qemu" in verify.PENDING_JOBS:
            self.lane("evidence-qemu-7-1", "qemu", executed=self.INVENTORY["qemu"]["tests"])
            complete, lanes, _ = self.verdict("schedule")
            self.assertFalse(complete)
            self.assertIn("which the schedule event does not select", lanes["qemu"]["reason"])
            self.assertNotIn("qemu", verify.selected_jobs("schedule"))
            return
        complete, lanes, _ = self.verdict("schedule")
        self.assertTrue(complete, lanes)
        self.assertEqual((lanes["qemu"]["executed"], lanes["qemu"]["executions"]), (len(self.INVENTORY["qemu"]["tests"]), 1))
        self.assertIn("qemu", verify.selected_jobs("schedule"))
        self.assertNotIn("qemu", verify.selected_jobs("pull_request"))

    def test_the_architecture_lanes_are_heavy_and_need_exactly_their_rows_on_heavy_events(self):
        """The architecture qualification lanes run on schedule and manual events and are skipped on pull-request
        and push events; a scheduled or manual aggregate needs each lane's receipt of exactly its rows."""
        self.activate(("isa-aarch64",), "heavy")
        for lane in ("isa-x86-64", "isa-aarch64"):
            self.assertIn(lane, verify.HEAVY_JOBS)
            for event, selected in verify.EVENT_HEAVY.items():
                with self.subTest(lane=lane, event=event):
                    self.assertEqual(lane in verify.selected_jobs(event), selected)
                    self.assertEqual(any(job == lane for job, _ in verify.lane_domains(event, self.INVENTORY)), selected)
        rows = select.selection_of(self.INVENTORY["qualified"]["isa-x86-64"])
        for event, profile in (("schedule", "scheduled"), ("workflow_dispatch", "pr")):
            with self.subTest(event=event):
                shutil.rmtree(self.lanes)
                self.lanes.mkdir()
                self.fast()
                self.heavy(profile)
                shutil.rmtree(self.lanes / "evidence-isa-aarch64-7-1")
                shutil.rmtree(self.lanes / "evidence-isa-x86-64-7-1")
                self.lane("evidence-isa-x86-64-7-1", "isa-x86-64", executed=rows[1:])
                complete, lanes, _ = self.verdict(event)
                self.assertFalse(complete)
                self.assertIn("no receipt: the lane did not run", lanes["isa-aarch64"]["reason"])
                self.assertIn("'selection-refused'", lanes["isa-x86-64"]["reason"])

    def test_a_pending_lane_receipt_lies_outside_every_events_selection(self):
        """A disabled lane is visible but never credited; even a passing receipt is outside the selected domain."""
        self.assertEqual(set(verify.PENDING_JOBS), {"barriers", "isa-aarch64", *verify.TAG_COMPARE})
        for event in verify.EVENT_HEAVY:
            with self.subTest(event=event):
                self.assertTrue(set(verify.PENDING_JOBS).isdisjoint(verify.selected_jobs(event)))
                self.assertTrue(set(verify.PENDING_JOBS).isdisjoint(job for job, _ in verify.lane_domains(event, self.INVENTORY)))
        self.fast()
        self.heavy("scheduled")
        complete, lanes, _ = self.verdict("schedule")
        self.assertTrue(complete, lanes)
        for lane in verify.PENDING_JOBS:
            self.lane(f"evidence-{lane}-7-1", lane, executed=["unexpected"])
        complete, lanes, _ = self.verdict("schedule")
        self.assertFalse(complete)
        for lane in verify.PENDING_JOBS:
            self.assertIn("which the schedule event does not select", lanes[lane]["reason"])

    def test_a_pending_barrier_scan_report_is_unselected_evidence(self):
        """The barrier lane uploads a scan report in place of a receipt; while the lane is pending, that report is refused as unselected evidence."""
        self.fast()
        self.heavy("scheduled")
        complete, lanes, _ = self.verdict("schedule")
        self.assertTrue(complete, lanes)
        self.barriers()
        complete, lanes, _ = self.verdict("schedule")
        self.assertFalse(complete)
        self.assertIn("which the schedule event does not select", lanes["barriers"]["reason"])

    def test_pending_coverage_is_named_without_receipt_or_credit_on_every_event(self):
        for event in verify.EVENT_HEAVY:
            with self.subTest(event=event):
                shutil.rmtree(self.lanes)
                self.lanes.mkdir()
                self.fast()
                if verify.EVENT_HEAVY[event]:
                    self.heavy("scheduled" if event == "schedule" else "pr")
                out, err = io.StringIO(), io.StringIO()
                with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                    code = verify.main(["aggregate", "--lanes", str(self.lanes), "--event", event, *IDENTITY])
                report = json.loads(out.getvalue())
                self.assertEqual((code, report["refusals"]), (verify.ADMITTED, []))
                pending = {entry["lane"]: entry for entry in report["lanes"] if entry.get("pending")}
                self.assertEqual(set(pending), set(verify.PENDING_JOBS))
                for job, reason in verify.PENDING_JOBS.items():
                    self.assertEqual(pending[job], {"lane": job, "complete": False, "pending": True, "reason": reason})
                    self.assertIn(f"- {job}: pending, no coverage credit, {reason}", err.getvalue())

    def test_an_activated_tag_comparison_lane_joins_the_heavy_aggregate_with_its_declared_sites(self):
        """Activation moves the tag comparison jobs to `HEAVY_JOBS`; the heavy events then select both lanes and
        the aggregate requires each to credit exactly the declaration's sites."""
        heavy = (*verify.HEAVY_JOBS, *verify.TAG_COMPARE)
        pending = {job: reason for job, reason in verify.PENDING_JOBS.items() if job not in verify.TAG_COMPARE}
        with mock.patch.object(verify, "HEAVY_JOBS", heavy), mock.patch.object(verify, "PENDING_JOBS", pending):
            self.assertTrue(set(verify.TAG_COMPARE).isdisjoint(job for job, _ in verify.lane_domains("pull_request", self.INVENTORY)))
            domains = verify.lane_domains("schedule", self.INVENTORY)
            for job in verify.TAG_COMPARE:
                self.assertEqual(domains[(job, None)], (set(read_json(verify.CHECKER_JOBS[job])["tests"]), None))
            self.fast()
            self.heavy("scheduled")
            self.lane("evidence-tag-compare-x86-64-7-1", "tag-compare-x86-64", executed=["tag-decision"])
            complete, lanes, _ = self.verdict("schedule")
            self.assertIsNone(lanes["tag-compare-x86-64"]["reason"])
            for name in ("receipt.json", "judged.json"):
                receipt = self.lanes / "evidence-tag-compare-x86-64-7-1" / name
                data = json.loads(receipt.read_text())
                data["executed"].remove("early-return-control")
                receipt.write_text(json.dumps(data))
            complete, lanes, _ = self.verdict("schedule")
            self.assertFalse(complete)
            self.assertIn("'missing-result'", lanes["tag-compare-x86-64"]["reason"])
            self.assertIn("no receipt", lanes["tag-compare-aarch64"]["reason"])

    def test_the_verifiers_domain_tables_match_the_harness_and_the_envelope_producer(self):
        guest = load("guest_binder", ROOT / "scripts/guest-binder.py")
        producer = load("qualified_envelope", ROOT / "scripts/qualified-envelope.py")
        self.assertEqual(verify.GUEST_REPORTS, guest.REPORTS)
        self.assertEqual(verify.GUEST_PASS, guest.OUTCOMES[guest.PASSED])
        self.assertEqual(verify.ENVELOPED["qemu"]["artifact"], producer.ARTIFACT_FIELDS)
        self.assertEqual(set(verify.ENVELOPED), set(producer.DEADLINES))

    def test_an_advisory_receipt_on_a_pull_request_is_incomplete(self):
        self.fast()
        self.lane("evidence-asan-7-1", "asan", executed=["x"])
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("which the pull_request event does not select", lanes["asan"]["reason"])

    def test_a_lane_artifact_with_a_link_a_special_file_or_an_oversized_file_is_left_unread(self):
        """Aggregation reads lane evidence under `scripts/acceptance.py`'s guards: an artifact that holds a symbolic link,
        a special file or a file past the byte bound is not read, and its lane is incomplete with the reason."""
        rc11 = self.lanes / "evidence-rc11-7-1"
        cases = (
            ("a symbolic link", lambda: (rc11 / "linked.txt").symlink_to("/etc/hostname"), "a symbolic link or special file"),
            ("a special file", lambda: os.mkfifo(rc11 / "fifo"), "a symbolic link or special file"),
            ("an oversized file", lambda: (rc11 / "big.txt").write_bytes(b"x" * (self.largest() + 1)), "which exceeds"),
        )
        for name, damage, reason in cases:
            with self.subTest(name):
                shutil.rmtree(self.lanes)
                self.lanes.mkdir()
                self.fast()
                damage()
                limit = self.largest() if "oversized" in name else verify.lane_guards().READ_LIMIT
                with mock.patch.object(verify.lane_guards(), "READ_LIMIT", limit):
                    complete, lanes, _ = self.verdict()
                self.assertFalse(complete)
                self.assertIn("evidence-rc11-7-1 is left unread", lanes["rc11"]["reason"])
                self.assertIn(reason, lanes["rc11"]["reason"])
                self.assertIsNone(lanes["workspace"]["reason"])

    def largest(self):
        """The size of the largest regular file under the lanes other than `big.txt`."""
        return max(path.stat().st_size for path in self.lanes.rglob("*")
                   if path.is_file() and not path.is_symlink() and path.name != "big.txt")

    WRONG_SHAPES = ([], {}, "x", 7, 1.5, None, True, [1])

    def test_a_wrong_shape_receipt_is_only_its_lanes_incomplete_entry(self):
        """Every top-level field of a lane's saved receipt, and the receipt itself, set to each of `WRONG_SHAPES` escapes
        nothing: aggregation raises no exception and judges every other lane, and an imported receipt of that shape
        is refused with a JSON report, never a crash."""
        self.fast()
        saved = read_json(self.lanes / "evidence-workspace-7-1" / "receipt.json")
        escapes = []
        admitted = mock.patch.multiple(verify, admit=mock.DEFAULT, census_judgment=mock.DEFAULT)
        for field in [None, *sorted(saved)]:
            for value in self.WRONG_SHAPES:
                receipt = value if field is None else {**saved, field: value}
                (self.lanes / "evidence-workspace-7-1" / "receipt.json").write_text(json.dumps(receipt))
                try:
                    _, lanes, _ = self.verdict()
                except Exception as error:  # the probe counts every escape, whatever its class
                    escapes.append(("aggregate", field, value, repr(error)))
                else:
                    if lanes["rc11"]["reason"] is not None or lanes["campaigns"]["reason"] is not None:
                        escapes.append(("aggregate-other-lane", field, value, lanes["rc11"]["reason"]))
                with admitted as stubs, contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()):
                    stubs["admit"].return_value, stubs["census_judgment"].return_value = [], ([], [])
                    try:
                        code = verify.main(["credit", "--job", "workspace", "--evidence", str(self.lanes / "evidence-workspace-7-1"),
                                            "--revision", REVISION, "--receipt", str(self.lanes / "evidence-workspace-7-1" / "receipt.json"),
                                            "--read-only"])
                    except Exception as error:  # the probe counts every escape, whatever its class
                        code, out = verify.CRASHED, io.StringIO(json.dumps({"crash": repr(error)}))
                if code == verify.CRASHED or "crash" in json.loads(out.getvalue().splitlines()[0]):
                    escapes.append(("import", field, value, out.getvalue()[:200]))
        self.assertEqual(escapes, [], f"{len(escapes)} escapes")

    def test_a_lane_whose_judgment_raises_runs_long_or_grows_past_its_bound_is_only_its_own_entry(self):
        """Each lane's re-judgment runs under `contained`: an exception of any class, a judgment past
        REJUDGE_SECONDS and one that allocates past REJUDGE_BYTES each leave that lane `unbound-input`, and every
        other lane is judged."""
        self.fast()
        real, planted = verify.recredit, []

        def faulty(select, catalog, inventory, receipt, evidence, expected):
            if receipt.get("job") == "rc11":
                planted[0]()
            return real(select, catalog, inventory, receipt, evidence, expected)

        def attribute():
            raise AttributeError("planted")

        def recursion():
            return recursion()
        behaviors = {"an AttributeError": attribute, "a RecursionError": recursion,
                     "an OverflowError": lambda: int(float("inf")), "a long judgment": lambda: time.sleep(30),
                     "an allocation": lambda: bytearray(1 << 30)}
        for name, behave in behaviors.items():
            planted[:] = [behave]
            with self.subTest(name), mock.patch.object(verify, "recredit", faulty), \
                    mock.patch.object(verify, "REJUDGE_SECONDS", 3), mock.patch.object(verify, "REJUDGE_BYTES", 256 << 20):
                _, lanes, _ = self.verdict()
                self.assertIn("unbound-input", lanes["rc11"]["reason"])
                self.assertIsNone(lanes["workspace"]["reason"])
                self.assertIsNone(lanes["campaigns"]["reason"])

    def test_the_aggregate_keeps_to_its_total_deadline_and_still_reports(self):
        """Reading and judging share AGGREGATE_SECONDS: a judgment that runs long is cut at the time left, every lane
        reached after the time ran out is its own refusal, and the report is still written well inside the job."""
        self.fast()
        real = verify.recredit

        def slow(select, catalog, inventory, receipt, evidence, expected):
            if receipt.get("job") == "rc11":
                time.sleep(30)
            return real(select, catalog, inventory, receipt, evidence, expected)

        started = time.monotonic()
        with mock.patch.object(verify, "recredit", slow), mock.patch.object(verify, "AGGREGATE_SECONDS", 4):
            complete, lanes, _ = self.verdict()
        self.assertLess(time.monotonic() - started, 20)
        self.assertFalse(complete)
        self.assertIn("unbound-input", lanes["rc11"]["reason"])
        with mock.patch.object(verify, "AGGREGATE_SECONDS", 0):
            complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("ran out before the artifact was read", lanes["workspace"]["reason"])

    def test_a_reshaped_quint_upload_step_or_a_linked_collection_is_refused(self):
        """The quint upload rule is read from the committed upload step, as true where the step's path list holds
        the join's `shards` directory and as false where it leaves the directory out, and fails closed when that step
        has another shape; a lane collection that is itself a link is refused before any artifact is listed."""
        workflow = Path(self.tmp.name) / "agent-checks.yml"
        self.addCleanup(verify.quint_shards_uploaded.cache_clear)
        last, shards = (f"            ${{{{ steps.prepare.outputs.path }}}}/{name}\n" for name in ("quint-shards.json", "shards"))
        without = verify.WORKFLOW.read_text().replace(shards, "")
        self.assertEqual(without.count(last), 1)
        for text, uploaded in (("jobs: {}\n", None), (without, False), (without.replace(last, last + shards), True)):
            workflow.write_text(text)
            verify.quint_shards_uploaded.cache_clear()
            with self.subTest(uploaded=uploaded), mock.patch.object(verify, "WORKFLOW", workflow):
                if uploaded is None:
                    with self.assertRaises(verify.Crash):
                        verify.quint_shards_uploaded()
                else:
                    self.assertIs(verify.quint_shards_uploaded(), uploaded)
        verify.quint_shards_uploaded.cache_clear()
        self.assertIn(verify.quint_shards_uploaded(), (False, True))
        linked = Path(self.tmp.name).parent / f"{Path(self.tmp.name).name}-linked"
        self.addCleanup(linked.unlink)
        linked.symlink_to(self.lanes)
        with self.assertRaisesRegex(verify.Crash, "is a symbolic link"):
            verify.aggregate(linked, "pull_request", expected(), self.INVENTORY)

    def test_a_child_result_past_its_byte_bound_is_refused_unread(self):
        """The parent reads at most RESULT_BYTES of a child's result: past it the child is killed and the call is a
        `Crash`, which leaves that lane alone refused; a result inside the bound is returned."""
        with mock.patch.object(verify, "RESULT_BYTES", 1 << 16):
            self.assertEqual(verify.contained(lambda: "x" * 1000, "a small judgment"), "x" * 1000)
            with self.assertRaisesRegex(verify.Crash, "returned more than 65536 bytes"):
                verify.contained(lambda: "x" * (1 << 20), "a large judgment")

    def test_a_receipt_of_another_run_than_its_artifact_is_refused(self):
        """The artifact's name, which the workflow sets from its run and attempt, binds the run identity the receipt
        records: a receipt whose run differs from its artifact's is refused even when it names the expected run."""
        self.fast()
        os.rename(self.lanes / "evidence-workspace-7-1", self.lanes / "evidence-workspace-8-1")
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("credit refused: ['identity']", lanes["workspace"]["reason"])
        os.rename(self.lanes / "evidence-workspace-8-1", self.lanes / "evidence-workspace-7-2")
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("credit refused: ['identity']", lanes["workspace"]["reason"])

    def test_an_artifact_that_is_itself_a_link_is_left_unread(self):
        self.fast()
        holder = tempfile.TemporaryDirectory(prefix="kestrike-linked-")
        self.addCleanup(holder.cleanup)
        real = Path(holder.name) / "real-rc11"
        shutil.move(self.lanes / "evidence-rc11-7-1", real)
        (self.lanes / "evidence-rc11-7-1").symlink_to(real)
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("is a symbolic link or no directory", lanes["rc11"]["reason"])
        self.assertIsNone(lanes["workspace"]["reason"])

    def test_a_repeated_receipt_is_incomplete(self):
        self.fast()
        self.lane("evidence-workspace-copy", "workspace", executed=["a"], executions=1)
        complete, lanes, _ = self.verdict()
        self.assertFalse(complete)
        self.assertIn("2 receipts", lanes["workspace"]["reason"])



class Intake(unittest.TestCase):
    """The intake register's checks inside `admit`, each fed a scratch register of fixed rows the test writes."""

    ORIGINAL_ESCAPES = (
        "dsw-109 dsw-1094 dsw-1114 dsw-1162 dsw-122 dsw-18 dsw-190 dsw-195 dsw-21 dsw-23 dsw-239 dsw-25 dsw-28 dsw-32 "
        "dsw-4 dsw-5 dsw-52 dsw-548 dsw-55 dsw-7 ivk-1034 ivk-1489 ivk-1649 ivk-1768 ivk-1795 ivk-1801 ivk-1806 "
        "ivk-1865 ivk-1900 ivk-1920 ivk-1921 ivk-1974 ivk-2021 ivk-2124 ivk-2170 ivk-2229 ivk-2261 ivk-2310 ivk-2314 "
        "ivk-2317 ivk-2330 ivk-2350 ivk-2352 ivk-2354 ivk-2368 ivk-2371 ivk-2376").split()
    ORIGINAL_PAIRS = {"dsw-4": "ivk-1034", "dsw-18": "ivk-1649", "dsw-52": "ivk-1865", "dsw-1162": "ivk-1974"}
    RECORD = "warm-activation-commits-allocation-before-fills"
    RULE = "a retained entry outside every damage set was lost on host loss"
    REGRESSION = {"path": "crates/kestrike/src/bind/identity_tests.rs",
                  "tests": ["bind::identity_tests::an_entry_behind_a_link_that_a_mount_shows_is_refused_as_unreadable"]}
    BUILD = "a62ea077e0a0c6a03d49146209193c5549d82119c3ac47e00afe49197dadf2f8"
    SWEEP = f"one sweep of upload on the unfixed build, archive build {BUILD}, runs 0..499"
    CATCH = {"history": "ss1-get-beside-an-open-share", "rule": "an eligible peer's GET starved behind a saturated share",
             "tally": {"build": BUILD, "runs": 500, "ended": {"violation": 500, "pass": 0}, "missed": 0,
                       "controls": [{"name": "a control", "runs": 500, "missed": 0}]}}
    CAUSES = {"workload": ("steps", "sweep"), "environment": ("gap", "standing_check"),
              "ordering": ("constraint", "sweep"), "property": ("unjudged", "sweep")}
    CATCH_FIELDS = ("history", "rule", "tally")
    ROWS = {
        "open": {"id": "open", "kind": "escape", "class": "correctness bug",
                 "site": {"path": "crates/kestrike/src/bind/identity.rs", "function": "Host::shown"},
                 "property": {"text": "the record's invariant", "place": "obligation", "pointer": RECORD},
                 "fix": {"state": "not-delivered"}},
        "ruled": {"id": "ruled", "kind": "escape", "class": "safety bug",
                  "site": {"path": "crates/kestrike/src/storage/publication.rs", "function": "the fill's commit"},
                  "property": {"text": RULE, "place": "rule", "pointer": "array ORACLE of narrate/rules.rs"},
                  "fix": {"state": "not-delivered"}},
        "excluded": {"id": "excluded", "kind": "escape", "class": "correctness bug",
                     "site": {"path": "crates/kestrike/src/bind/identity.rs", "function": "Host::covered"},
                     "property": {"text": "a cover is refused", "place": "documentation", "pointer": "bind/mod.rs"},
                     "fix": {"state": "merged", "pull_request": 1752, "regression": REGRESSION},
                     "cause": "environment", "evidence": {"gap": "no host procfs", "standing_check": "none"},
                     "exclusion": "gap"},
        "change": {"id": "change", "kind": "contract-change", "pull_request": 1894,
                   "property_action": {"action": "added", "place": "obligation", "reference": RECORD}},
        "dispute": {"id": "dispute", "kind": "disagreement", "sources": ["source one", "source two"]},
    }
    EXCLUSION = {"id": "gap", "reason": "the environment lacks the host", "covers": ["excluded"]}

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="kestrike-intake-")
        self.addCleanup(temp.cleanup)
        self.register = Path(temp.name) / "intake"
        (self.register / "exclusions").mkdir(parents=True)
        self.reset()

    def reset(self):
        """Writes the fixture rows and the exclusion file afresh."""
        for name, row in self.ROWS.items():
            self.put(name, row)
        self.put("gap", self.EXCLUSION, "exclusions")

    def put(self, name, value, under=""):
        (self.register / under / f"{name}.json").write_text(value if isinstance(value, str) else json.dumps(value))

    def edited(self, name, edit, under=""):
        """Writes the fixture row `name` with `edit` applied into a fresh copy of the fixtures and judges them."""
        self.reset()
        row = copy.deepcopy(self.EXCLUSION if under else self.ROWS[name])
        edit(row)
        self.put(name, row, under)
        return self.judge()

    def judge(self):
        return verify.intake_judgment(CATALOG, self.register)

    def admit_report(self, register):
        """Runs `admit` against the register `register`, with catalog admission, the census and the control ratchet
        stubbed, and returns its exit code and its JSON report."""
        out = io.StringIO()
        with contextlib.ExitStack() as stack:
            for patch in (mock.patch.object(verify, "INTAKE", register), mock.patch.object(verify, "admit", return_value=[]),
                          mock.patch.object(verify, "census_judgment", return_value=([], [])),
                          mock.patch.object(verify, "ratchet_judgment", return_value=([], 0)),
                          contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO())):
                stack.enter_context(patch)
            code = verify.main(["admit"])
        return code, json.loads(out.getvalue())

    def scratch(self, files):
        """Writes `files`, relative paths to texts or bytes, under a fresh directory beside the register and returns it."""
        root = Path(tempfile.mkdtemp(dir=self.register.parent))
        for name, text in files.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_bytes(text if isinstance(text, bytes) else text.encode())
        return root

    def cleared(self, *indexes):
        """Clears the cached `indexes` now and when the test ends."""
        for index in indexes:
            index.cache_clear()
            self.addCleanup(index.cache_clear)

    def caught(self, **changes):
        """Return an edit that gives a row cause `workload`, its evidence, and the fixed catch with `changes`."""
        return lambda row: row.update(cause="workload", evidence={"steps": "s", "sweep": self.SWEEP},
                                      catch={**copy.deepcopy(self.CATCH), **changes})

    def paired(self, control):
        """Return the tally of a catch that names `control`: the fixed catch's history and `control`, each counted."""
        counted = {"runs": 500, "missed": 0}
        return {"build": self.BUILD, "history": {"name": self.CATCH["history"], **counted},
                "controls": [{"name": control, **counted}]}

    def assertRefused(self, judgment, record, fragment):
        refusals, _ = judgment
        self.assertTrue(refusals, f"admitted where {record} should be refused for {fragment!r}")
        self.assertEqual({r["code"] for r in refusals}, {"intake"}, refusals)
        self.assertTrue(any(r["record"] == record and fragment in r["reason"] for r in refusals), refusals)

    def assertAdmitted(self, judgment):
        self.assertEqual(judgment[0], [])
        return judgment[1]

    def test_the_committed_register_is_admitted_and_prints_its_open_rows(self):
        opened = self.assertAdmitted(verify.intake_judgment(CATALOG, verify.INTAKE))
        rows = {path.stem: json.loads(path.read_text()) for path in sorted(verify.INTAKE.glob("*.json"))}
        exclusions = [json.loads(path.read_text()) for path in sorted((verify.INTAKE / "exclusions").glob("*.json"))]
        kinds = {kind: sum(row["kind"] == kind for row in rows.values()) for kind in verify.INTAKE_KINDS}
        self.assertEqual(opened["intake"], {**kinds, "exclusion": len(exclusions)})
        self.assertEqual([row["id"] for row in opened["open_escapes"]],
                         [name for name, row in rows.items() if row["kind"] == "escape" and not {"catch", "exclusion"} & set(row)])
        self.assertEqual(opened["open_disagreements"], [{"id": name, "sources": row["sources"]} for name, row in rows.items()
                                                        if row["kind"] == "disagreement" and "holds" not in row])
        self.assertEqual(opened["open_exclusions"], [{"id": e["id"], "covers": len(set(e["covers"]))}
                                                     for e in exclusions if "approval" not in e])
        caused = ["catch or exclusion"]
        self.assertEqual({row["id"]: row["lacks"] for row in opened["open_escapes"]},
                         dict.fromkeys(("dsw-1114", "dsw-122"), caused))
        self.assertEqual({e["id"]: e["covers"] for e in opened["open_exclusions"]},
                         {"bind-and-failover": 34, "panic-during-unwinding": 4, "slot-load-size": 1,
                          "volume-close-after-cancel": 1})
        escapes = {name for name, row in rows.items() if row["kind"] == "escape"}
        self.assertLessEqual(set(self.ORIGINAL_ESCAPES), escapes)
        for name, kind in (("contract-change-1758", "contract-change"), ("contract-change-1894", "contract-change"),
                           ("disagreement-fill-after-close", "disagreement"), ("disagreement-first-pass-fills", "disagreement"),
                           ("disagreement-root-slot-layout", "disagreement"), ("disagreement-waiting-pass-quota", "disagreement")):
            self.assertEqual(rows.get(name, {}).get("kind"), kind, name)
        for name, mate in self.ORIGINAL_PAIRS.items():
            with self.subTest(pair=name):
                self.assertEqual((rows[name].get("pair"), rows[mate].get("pair")), (mate, name))
        for name, row in rows.items():
            if "pair" in row:
                with self.subTest(paired=name):
                    self.assertNotEqual(row["pair"], name)
                    self.assertIn(row["pair"], escapes)
                    self.assertEqual(rows[row["pair"]].get("pair"), name)

    def test_the_fixture_register_is_admitted_with_its_open_rows(self):
        opened = self.assertAdmitted(self.judge())
        self.assertEqual(opened["intake"], {"escape": 3, "incident": 0, "contract-change": 1, "disagreement": 1, "exclusion": 1})
        self.assertEqual(opened["open_escapes"], [{"id": "open", "lacks": ["cause", "evidence", "catch or exclusion"]},
                                                  {"id": "ruled", "lacks": ["cause", "evidence", "catch or exclusion"]}])
        self.assertEqual(opened["open_disagreements"], [{"id": "dispute", "sources": ["source one", "source two"]}])
        self.assertEqual(opened["open_exclusions"], [{"id": "gap", "covers": 1}])
        try:
            descriptors = len(os.listdir("/proc/self/fd"))
            self.judge()
            self.assertEqual(len(os.listdir("/proc/self/fd")), descriptors)
        except OSError as error:
            self.skipTest(f"this host lists no descriptors: {error}")

    def test_a_tlc_configuration_that_is_a_link_out_of_the_models_is_unreadable(self):
        outside = self.scratch({"Lifecycle.cfg": (verify.ROOT / "tla/Lifecycle.cfg").read_text()})
        root = self.scratch({"tla/Lifecycle.tla": (verify.ROOT / "tla/Lifecycle.tla").read_text()})
        bases = {case.base for case in verify.model_runner("tla").cases() if case.target == "Lifecycle.tla"}
        self.assertIn("Lifecycle.cfg", bases)
        for base in bases:
            (root / "tla" / base).symlink_to(outside / "Lifecycle.cfg")
        self.cleared(verify.model_properties, verify.bounded_text)
        with mock.patch.object(verify, "ROOT", root):
            gap = verify.model_gap("tla/Lifecycle.tla", "TypeOK")
        self.assertRegex(gap, r"^model 'tla/Lifecycle.tla' cannot be read: .*\.cfg cannot be read: it resolves outside")

    def test_a_file_that_is_no_object_or_has_another_id_or_kind_is_refused(self):
        deep = json.dumps(self.ROWS["open"])[:-1] + ', "note": ' + "[" * 100_000 + "]" * 100_000 + "}"
        for value, fragment in (("{", "is no JSON object"), ("[]", "is no JSON object"), ("", "is no JSON object"),
                                (" \n", "is no JSON object"), (deep, "is no JSON object")):
            with self.subTest(value=value[:40]):
                self.put("open", value)
                self.assertRefused(self.judge(), "open", fragment)
        (self.register / "open.json").write_bytes(json.dumps(self.ROWS["open"]).encode().replace(b"Host::shown", b"Host::\xff"))
        self.assertRefused(self.judge(), "open", "is no JSON object")
        self.assertRefused(self.edited("open", lambda row: row.update(id="other")), "open", "differs from its file name")
        self.assertEqual(verify.INTAKE_KINDS, ("escape", "incident", "contract-change", "disagreement"))
        for kind in ("outage", "exclusion", "Escape", ["escape"]):
            with self.subTest(kind=kind):
                self.assertRefused(self.edited("open", lambda row, kind=kind: row.update(kind=kind)), "open",
                                   f"kind {kind!r} is none of")
        self.assertRefused(self.edited("open", lambda row: row.pop("kind")), "open", "kind None is none of")
        self.assertRefused(self.edited("dispute", lambda row: row.pop("kind")), "dispute", "kind None is none of")

    def test_a_file_that_repeats_a_member_or_holds_a_non_json_constant_is_refused(self):
        text = json.dumps(self.ROWS["open"])
        for value, fragment in (
            (text[:-1] + ', "id": "open"}', "repeats the member 'id'"),
            (text.replace('"state": "not-delivered"', '"state": "merged", "state": "not-delivered"'), "repeats the member 'state'"),
            (text[:-1] + ', "tally": NaN}', "holds NaN"),
            (text[:-1] + ', "tally": -Infinity}', "holds -Infinity"),
            (text[:-1] + ', "tally": 1e999}', "holds 1e999, which is no finite number"),
            (text[:-1] + ', "tally": -1e999}', "holds -1e999, which is no finite number"),
        ):
            with self.subTest(fragment=fragment):
                self.put("open", value)
                self.assertRefused(self.judge(), "open", fragment)
        self.put("gap", json.dumps(self.EXCLUSION)[:-1] + ', "reason": "r"}', "exclusions")
        self.assertRefused(self.judge(), "exclusions/gap", "repeats the member 'reason'")
        self.put("gap", self.EXCLUSION, "exclusions")
        self.put("open", text.replace('"not-delivered"', '"NaN"'))
        self.assertRefused(self.judge(), "open", "fix needs a state among")

    def test_a_file_outside_the_rows_and_the_exclusions_is_refused(self):
        (self.register / "old").mkdir()
        self.put("open", self.ROWS["open"], "old")
        (self.register / "exclusions" / "deeper").mkdir()
        self.put("stray", self.ROWS["open"], "exclusions/deeper")
        (self.register / "stray.JSON").write_text(json.dumps(self.ROWS["open"]))
        (self.register / "notes.md").write_text("notes\n")
        (self.register / ".json").write_text(json.dumps({**self.ROWS["open"], "id": ""}))
        refusals, opened = self.judge()
        self.assertEqual(sorted(r["record"] for r in refusals if "is no row or exclusion" in r["reason"]),
                         [".json", "exclusions/deeper", "notes.md", "old", "stray.JSON"])
        self.assertEqual(len(refusals), 5, refusals)
        self.assertEqual(opened["open_exclusions"], [{"id": "gap", "covers": 1}])
        self.assertEqual(opened["intake"], {"escape": 3, "incident": 0, "contract-change": 1, "disagreement": 1, "exclusion": 1})

    def test_a_link_or_a_special_file_in_the_register_is_refused(self):
        outside = Path(tempfile.mkdtemp(dir=self.register.parent))
        (outside / "linked.json").write_text(json.dumps({**self.ROWS["open"], "id": "linked"}))
        (self.register / "linked.json").symlink_to(outside / "linked.json")
        refusals, opened = self.judge()
        self.assertIn({"code": "intake", "record": "linked.json", "reason": "is a link; the register holds regular files"}, refusals)
        self.assertNotIn("linked", [row["id"] for row in opened["open_escapes"]])
        (self.register / "linked.json").unlink()
        shutil.move(str(self.register / "exclusions"), str(outside / "exclusions"))
        (self.register / "exclusions").symlink_to(outside / "exclusions", target_is_directory=True)
        self.assertRefused(self.judge(), "exclusions", "is a link")
        (self.register / "exclusions").unlink()
        shutil.move(str(outside / "exclusions"), str(self.register / "exclusions"))
        os.mkfifo(self.register / "pipe.json")
        self.assertRefused(self.judge(), "pipe.json", "is no row or exclusion of the register")

    def test_a_register_that_is_missing_or_cannot_be_listed_is_refused(self):
        self.assertRefused(verify.intake_judgment(CATALOG, self.register.parent / "absent"), ".", "cannot be listed")
        self.assertRefused(verify.intake_judgment(CATALOG, self.register / "open.json"), ".", "cannot be listed")
        shutil.rmtree(self.register / "exclusions")
        self.assertRefused(self.judge(), "excluded", "names no file under verification/intake/exclusions/")
        (self.register / "excluded.json").unlink()
        self.assertEqual(self.assertAdmitted(self.judge())["open_exclusions"], [])
        (self.register / "exclusions").mkdir()
        self.put("excluded", self.ROWS["excluded"])
        listed = os.scandir
        for directory, record in ((self.register / "exclusions", "exclusions"), (self.register, ".")):
            def unlistable(descriptor, inode=directory.stat().st_ino):
                try:
                    named = isinstance(descriptor, int) and os.fstat(descriptor).st_ino == inode
                except OSError:
                    named = False
                if named:
                    raise PermissionError(13, "Permission denied")
                return listed(descriptor)
            with self.subTest(record=record), mock.patch.object(verify.os, "scandir", side_effect=unlistable):
                refusals, opened = self.judge()
                self.assertIn({"code": "intake", "record": record,
                               "reason": "the register directory cannot be listed: [Errno 13] Permission denied"}, refusals)
                self.assertEqual(opened["open_exclusions"], [])
        opening = os.open

        def unopenable(path, *args, **kwargs):
            if path == "exclusions" and kwargs.get("dir_fd") is not None:
                raise PermissionError(13, "Permission denied")
            return opening(path, *args, **kwargs)
        with mock.patch.object(verify.os, "open", side_effect=unopenable):
            refusals, opened = self.judge()
        self.assertEqual([r["record"] for r in refusals], ["exclusions", "excluded"], refusals)
        self.assertIn("the register directory cannot be listed", refusals[0]["reason"])
        self.assertEqual(opened["open_exclusions"], [])
        linked = self.register.parent / "linked-register"
        linked.symlink_to(self.register, target_is_directory=True)
        refusals, opened = verify.intake_judgment(CATALOG, linked)
        self.assertEqual(refusals, [{"code": "intake", "record": ".", "reason": "is a link; the register holds regular files"}])
        self.assertEqual((opened["intake"]["escape"], opened["open_escapes"]), (0, []))

    def test_an_entry_whose_type_cannot_be_read_is_refused_and_the_judgment_goes_on(self):
        self.put("dispute", {**self.ROWS["dispute"], "sources": ["one"]})
        read = os.stat

        def failing(path, *args, **kwargs):
            if path in ("open.json", "gap.json") and kwargs.get("dir_fd") is not None:
                raise PermissionError(13, "Permission denied")
            return read(path, *args, **kwargs)
        with mock.patch.object(verify.os, "stat", side_effect=failing):
            refusals, _ = self.judge()
        self.assertIn({"code": "intake", "record": "open.json", "reason": "cannot be read: [Errno 13] Permission denied"}, refusals)
        self.assertIn({"code": "intake", "record": "exclusions/gap.json", "reason": "cannot be read: [Errno 13] Permission denied"},
                      refusals)
        self.assertIn({"code": "intake", "record": "dispute", "reason": "sources needs two citations"}, refusals)

    def test_a_register_file_over_its_byte_bound_is_refused(self):
        self.assertEqual((verify.REGISTER_BYTES, verify.SOURCE_BYTES), (1 << 20, 8 << 20))
        room = verify.REGISTER_BYTES - len(json.dumps({**self.ROWS["open"], "note": ""}))
        self.put("open", json.dumps({**self.ROWS["open"], "note": "n" * room}))
        self.assertEqual((self.register / "open.json").stat().st_size, verify.REGISTER_BYTES)
        self.assertAdmitted(self.judge())
        self.put("open", json.dumps({**self.ROWS["open"], "note": "n" * (room + 1)}))
        self.assertRefused(self.judge(), "open", f"it holds more than {verify.REGISTER_BYTES} bytes")
        self.put("open", json.dumps({**self.ROWS["open"], "note": "n" * verify.REGISTER_BYTES}))
        self.assertRefused(self.judge(), "open", f"it holds more than {verify.REGISTER_BYTES} bytes")
        scratch = self.scratch({"narrate/rules.rs": self.RULES + "//" + "x" * verify.SOURCE_BYTES + "\n"})
        self.cleared(verify.rule_texts)
        with mock.patch.object(verify, "WORLD_TESTS", scratch), \
                self.assertRaisesRegex(verify.Crash, f"it holds more than {verify.SOURCE_BYTES} bytes"):
            verify.rule_texts()

    def test_an_escape_without_a_required_field_or_its_agreed_property_is_refused(self):
        for field in ("class", "property", "site", "fix"):
            with self.subTest(field=field):
                self.assertRefused(self.edited("open", lambda row: row.pop(field)), "open", f"lacks {field}")
        for name, edit, fragment in (
            ("open", lambda row: row.update({"class": "minor bug"}), "class 'minor bug' is none of"),
            ("open", lambda row: row["property"].pop("place"), "property needs its text, a pointer and a place"),
            ("open", lambda row: row["property"].update(place="hearsay"), "property needs its text, a pointer and a place"),
            ("open", lambda row: row["property"].update(pointer=" "), "property needs its text, a pointer and a place"),
            ("excluded", lambda row: row["property"].pop("text"), "property needs its text, a pointer and a place"),
            ("excluded", lambda row: row["property"].update(text=" "), "property needs its text, a pointer and a place"),
            ("open", lambda row: row["site"].pop("function"), "site needs a path and a function"),
            ("open", lambda row: row["site"].update(function=" "), "site needs a path and a function"),
            ("excluded", lambda row: row["site"].update(function=""), "site needs a path and a function"),
            ("open", lambda row: row["site"].pop("path"), "site needs a path and a function"),
            ("open", lambda row: row.update(site="crates/kestrike/src/bind/identity.rs"), "site needs a path and a function"),
            ("open", lambda row: row["site"].update(path="crates/kestrike/src/bind/gone.rs"),
             "site.path 'crates/kestrike/src/bind/gone.rs' is no file of the repository"),
            ("open", lambda row: row["site"].update(path="crates/kestrike/src/bind"),
             "site.path 'crates/kestrike/src/bind' is no file of the repository"),
        ):
            with self.subTest(fragment=fragment, name=name):
                self.assertRefused(self.edited(name, edit), name, fragment)
        self.assertAdmitted(self.edited("excluded", lambda row: row["site"].update(path="crates/kestrike/src/bind/gone.rs")))

    def test_a_property_absent_from_its_place_is_refused(self):
        self.assertRefused(self.edited("open", lambda row: row["property"].update(pointer="no-such-record")),
                           "open", "'no-such-record' is no record id of verification/obligations.json")
        self.assertRefused(self.edited("ruled", lambda row: row["property"].update(text="a fill admitted at last")),
                           "ruled", "'a fill admitted at last' is no rule text")
        model = {"place": "model", "model": "tla/Lifecycle.tla"}
        self.assertRefused(self.edited("open", lambda row: row["property"].update(model, pointer="Next")),
                           "open", "'Next' is no invariant of the model 'tla/Lifecycle.tla'")
        self.assertAdmitted(self.edited("open", lambda row: row["property"].update(model, pointer="TypeOK")))
        quint = {"place": "model", "model": "quint/suffix.qnt"}
        self.assertRefused(self.edited("open", lambda row: row["property"].update(quint, pointer="Retains")),
                           "open", "'Retains' is no invariant of the model 'quint/suffix.qnt'")
        self.assertAdmitted(self.edited("open", lambda row: row["property"].update(quint, pointer="Retained")))

    def test_a_fix_outside_its_states_without_its_pull_request_or_with_an_absent_regression_is_refused(self):
        identity = "crates/kestrike/src/bind/identity_tests.rs"
        for edit, fragment in (
            (lambda row: row["fix"].update(state="probably merged"), "fix needs a state among merged, not-delivered"),
            (lambda row: row["fix"].pop("pull_request"), "a merged fix names its pull request by number"),
            (lambda row: row["fix"].update(pull_request="blotter pull request 1752"), "a merged fix names its pull request by number"),
            (lambda row: row["fix"].update(pull_request=0), "a merged fix names its pull request by number"),
            (lambda row: row["fix"].update(pull_request=-1752), "a merged fix names its pull request by number"),
            (lambda row: row["fix"].update(pull_request=True), "a merged fix names its pull request by number"),
            (lambda row: row["fix"].update(pull_request=1752.0), "a merged fix names its pull request by number"),
            (lambda row: row["fix"]["regression"]["tests"].append("bind::identity_tests::no_such_test"),
             f"fix.regression '{identity}' declares no #[test] fn 'bind::identity_tests::no_such_test'"),
            (lambda row: row["fix"]["regression"].update(tests=[
                "bind::eni_tests::an_entry_behind_a_link_that_a_mount_shows_is_refused_as_unreadable"]), "declares no #[test] fn"),
            (lambda row: row["fix"]["regression"].update(tests=["bind::identity_tests::refuses_open_character_node"]),
             "declares no #[test] fn 'bind::identity_tests::refuses_open_character_node'"),
            (lambda row: row["fix"]["regression"].update(path="crates/kestrike/src/bind/eni_tests.rs"), "declares no #[test] fn"),
            (lambda row: row["fix"]["regression"].update(path="crates/kestrike/src/bind/gone_tests.rs"), "is no Rust source of a crate"),
            (lambda row: row["fix"]["regression"].update(path="verification/obligations.json"), "is no Rust source of a crate"),
            (lambda row: row["fix"]["regression"].update(tests=[]), "fix.regression needs a path and its tests"),
            (lambda row: row["fix"]["regression"].update(tests=["bind identity tests"]), "is no test ID"),
            (lambda row: row["fix"]["regression"].update(tests=["bind::" + "a" * 300]), "is no test ID"),
            (lambda row: row["fix"]["regression"].update(tests=[["bind::identity_tests::x"]]), "is no test ID"),
        ):
            with self.subTest(fragment=fragment):
                self.assertRefused(self.edited("excluded", edit), "excluded", fragment)

    def test_a_regression_outside_the_repository_is_refused(self):
        inside = "crates/kestrike/src/bind/identity_tests.rs"
        for path in ("a" * 300, "/usr/bin/ls", f"../{verify.ROOT.name}/{inside}", str(verify.ROOT / inside)):
            with self.subTest(path=path):
                self.assertRefused(self.edited("excluded", lambda row: row["fix"]["regression"].update(path=path)),
                                   "excluded", "is no Rust source of a crate")
        root = Path(tempfile.mkdtemp(dir=self.register.parent))
        (root / "crates/kestrike/src/bind").mkdir(parents=True)
        (root / "crates/kestrike/Cargo.toml").write_text('[package]\nname = "kestrike"\n')
        (root / "crates/kestrike/src/bind/linked_tests.rs").symlink_to(verify.ROOT / inside)
        with mock.patch.object(verify, "ROOT", root):
            self.assertIsNone(verify.regression_target("crates/kestrike/src/bind/linked_tests.rs"))

    def test_a_regression_under_a_directory_that_is_no_workspace_package_is_refused(self):
        workspace = (verify.ROOT / "Cargo.toml").read_text().split("\n[", 2)[0]
        self.assertIn('members = ["crates/*"]', workspace)
        self.assertNotIn("exclude", workspace)
        paths = ("crates/loose/src/lib.rs", "crates/loose/tests/flat.rs")
        root = self.scratch(dict.fromkeys(paths, "#[test]\nfn planted() {}\n"))
        manifest = root / "crates/loose/Cargo.toml"
        with mock.patch.object(verify, "ROOT", root):
            for make in (lambda: None, manifest.mkdir):
                make()
                for path in paths:
                    with self.subTest(path=path, manifest=manifest.exists()):
                        self.assertIsNone(verify.regression_target(path))
                        self.assertEqual(
                            verify.fix_gaps({"state": "not-delivered", "regression": {"path": path, "tests": ["planted"]}}),
                            [f"fix.regression {path!r} is no Rust source of a crate's src or tests"])
            manifest.rmdir()
            manifest.write_text('[package]\nname = "loose"\n')
            for path in paths:
                with self.subTest(path=path, manifest="file"):
                    self.assertIsNone(verify.regression_gap(verify.regression_target(path), "planted"))
        verify.crate_source.cache_clear()
        verify.bounded_text.cache_clear()

    def test_a_cause_outside_the_four_words_or_without_an_evidence_key_is_refused(self):
        self.assertEqual(verify.CAUSE_EVIDENCE, self.CAUSES)
        self.assertRefused(self.edited("excluded", lambda row: row.update(cause="chance")), "excluded", "cause 'chance' is none of")
        self.assertRefused(self.edited("excluded", lambda row: row.pop("evidence")), "excluded", "cause environment lacks evidence key gap")
        self.assertRefused(self.edited("excluded", lambda row: row.update(evidence="no host procfs; no standing check")),
                           "excluded", "cause environment lacks evidence key gap")
        for word in ("Workload", " workload", "WORKLOAD", "workload "):
            with self.subTest(word=word):
                self.assertRefused(self.edited("open", lambda row, word=word: row.update(
                    cause=word, evidence={"steps": "s", "sweep": "w"})), "open", f"cause {word!r} is none of")
        refusals, opened = self.edited("open", lambda row: row.update(cause="workload", evidence={"steps": "s"}))
        self.assertIn({"code": "intake", "record": "open", "reason": "cause workload lacks evidence key sweep"}, refusals)
        self.assertIn({"id": "open", "lacks": ["evidence", "catch or exclusion"]}, opened["open_escapes"])
        for cause, keys in self.CAUSES.items():
            evidence = dict.fromkeys(keys, self.SWEEP)
            with self.subTest(cause=cause):
                opened = self.assertAdmitted(self.edited("open", lambda row: row.update(cause=cause, evidence=evidence)))
                self.assertIn({"id": "open", "lacks": ["catch or exclusion"]}, opened["open_escapes"])
            for key in keys:
                with self.subTest(cause=cause, key=key):
                    for kept in ({k: v for k, v in evidence.items() if k != key}, {**evidence, key: " "},
                                 {**evidence, key: [self.SWEEP]}, {**evidence, key: {"run": self.SWEEP}}):
                        self.assertRefused(self.edited("open", lambda row: row.update(cause=cause, evidence=kept)),
                                           "open", f"cause {cause} lacks evidence key {key}")
            for other, theirs in self.CAUSES.items():
                for key in set(keys) - set(theirs):
                    with self.subTest(cause=cause, keys_of=other):
                        borrowed = dict.fromkeys(theirs, self.SWEEP)
                        self.assertRefused(self.edited("open", lambda row, cause=cause, borrowed=borrowed: row.update(
                            cause=cause, evidence=borrowed)), "open", f"cause {cause} lacks evidence key {key}")

    def test_a_sweep_without_its_archive_digest_is_refused(self):
        for cause, keys in self.CAUSES.items():
            evidence = dict.fromkeys(keys, "a run a reviewer can read")
            if "sweep" not in keys:
                with self.subTest(cause=cause):
                    self.assertAdmitted(self.edited("open", lambda row: row.update(cause=cause, evidence=evidence)))
                continue
            for sweep in ("one sweep of upload on the unfixed build", self.SWEEP.replace(self.BUILD, self.BUILD[:-1]),
                          self.SWEEP.replace(self.BUILD, self.BUILD + "0"), self.SWEEP.replace(self.BUILD, self.BUILD.upper()),
                          self.SWEEP.replace(self.BUILD, "g" + self.BUILD[1:])):
                with self.subTest(cause=cause, sweep=sweep):
                    refusals, opened = self.edited("open", lambda row: row.update(cause=cause, evidence={**evidence, "sweep": sweep}))
                    self.assertEqual([r["reason"] for r in refusals],
                                     ["evidence.sweep names no archive digest of 64 hexadecimal characters"])
                    self.assertIn({"id": "open", "lacks": ["evidence", "catch or exclusion"]}, opened["open_escapes"])
            with self.subTest(cause=cause, sweep="digest"):
                self.assertAdmitted(self.edited("open", lambda row: row.update(
                    cause=cause, evidence={**evidence, "sweep": f"archive of head 424e30371 (build {self.BUILD}, dirty false)"})))

    def test_a_tally_without_its_build_digest_or_with_a_missed_run_is_refused(self):
        tally = self.CATCH["tally"]
        for build in ("unfixed", self.BUILD[:-1], self.BUILD + "0", self.BUILD.upper(), f" {self.BUILD}", 5, None, [self.BUILD]):
            with self.subTest(build=build):
                refusals, _ = self.edited("open", self.caught(tally={**tally, "build": build}))
                self.assertEqual([r["reason"] for r in refusals],
                                 ["catch.tally lacks its build digest: build holds 64 hexadecimal characters"])
        self.assertRefused(self.edited("open", self.caught(tally={k: v for k, v in tally.items() if k != "build"})), "open",
                           "catch.tally lacks its build digest")
        self.assertRefused(self.edited("open", self.caught(tally={"history": {"build": self.BUILD}, "missed": 0, "runs": 5})),
                           "open", "catch.tally lacks its build digest")
        for missed in (1, 500, -1, "0", "1", True, False, 0.0, 1.5, None, [0], {"count": 0}):
            for holder in ({**tally, "missed": missed}, {**tally, "history": {"runs": 500, "missed": missed}},
                           {**tally, "controls": [{"missed": 0}, {"missed": missed}]},
                           {**tally, "controls": [[{"parts": {"missed": missed}}]]}):
                with self.subTest(missed=missed, holder=holder):
                    refusals, _ = self.edited("open", self.caught(tally=holder))
                    self.assertEqual([r["reason"] for r in refusals],
                                     [f"catch.tally holds missed {missed!r}: each missed count of a catch is 0"])
        refusals, _ = self.edited("open", self.caught(tally={**tally, "missed": 2, "history": {"missed": 3}}))
        self.assertEqual(sorted(r["reason"] for r in refusals),
                         ["catch.tally holds missed 2: each missed count of a catch is 0",
                          "catch.tally holds missed 3: each missed count of a catch is 0"])
        for admitted in ({"build": self.BUILD, "runs": 1, "missed": 0}, {**tally, "runs": "0..57367"}, {**tally, "runs": "7..7"},
                         {"build": self.BUILD, "history": {"runs": 128962, "missed": 0}, "controls": [{"runs": 129280, "missed": 0}]},
                         {**tally, "history": {"missed": 0}, "controls": [{"missed": 0}, {"missed": 0}]},
                         {**tally, "missed_by": "none", "notes": ["missed", "runs"]}):
            with self.subTest(admitted=admitted):
                self.assertAdmitted(self.edited("open", self.caught(tally=admitted)))
        unmissed, unrun = "catch.tally holds no missed count", "catch.tally records no run: each runs is a positive integer or first..last"
        for refused, reasons in (
            ({"build": self.BUILD}, [unmissed, unrun]),
            ({"build": self.BUILD, "runs": 500, "missed_by": "none"}, [unmissed]),
            ({"build": self.BUILD, "missed": 0, "ran": 500}, [unrun]),
            ({"build": self.BUILD, "histories": {"ran": 0, "runs": 0, "caught": 0, "missed": 0}}, [unrun]),
            ({**tally, "controls": [{"runs": 0, "missed": 0}]}, [unrun]),
            *(({**tally, "runs": runs}, [unrun]) for runs in (
                0, -1, True, 500.0, None, "", "500", "5..4", "0..", "..5", "0...5", "0..5 ", "a..b", "\u0660..\u0669",
                "0.." + "9" * 19, [500], {"first": 0, "last": 5})),
        ):
            with self.subTest(refused=refused):
                refusals, _ = self.edited("open", self.caught(tally=refused))
                self.assertEqual([r["reason"] for r in refusals], reasons)
        deep = tally
        for _ in range(400):
            deep = {"inner": [deep]}
        self.assertRefused(self.edited("open", self.caught(tally={**tally, "nested": deep, "deepest": {"missed": 7}})), "open",
                           "catch.tally holds missed 7")

    def test_evidence_a_catch_or_an_exclusion_without_a_cause_is_refused(self):
        refusals, opened = self.edited("open", lambda row: row.update(evidence=None))
        self.assertIn({"code": "intake", "record": "open", "reason": "holds evidence and no cause"}, refusals)
        self.assertIn({"id": "open", "lacks": ["cause", "evidence", "catch or exclusion"]}, opened["open_escapes"])
        self.assertRefused(self.edited("open", lambda row: row.update(catch=self.CATCH)), "open", "holds catch and no cause")
        self.assertRefused(self.edited("excluded", lambda row: [row.pop("cause"), row.pop("evidence")]), "excluded",
                           "holds exclusion and no cause")

    def test_a_catch_is_admitted_with_its_three_fields_and_a_quoted_history_and_rule(self):
        self.assertEqual(verify.CATCH_FIELDS, self.CATCH_FIELDS)
        opened = self.assertAdmitted(self.edited("open", self.caught()))
        self.assertNotIn("open", [row["id"] for row in opened["open_escapes"]])
        for field in self.CATCH_FIELDS:
            with self.subTest(field=field):
                self.assertRefused(self.edited("open", lambda row: [self.caught()(row), row["catch"].pop(field)]),
                                   "open", f"catch lacks {field}")
        self.assertRefused(self.edited("open", self.caught(history="ss1-no-such-history")), "open",
                           "catch.history 'ss1-no-such-history' is no quoted history name in the history sources")
        for part in (self.CATCH["history"][:-1], self.CATCH["history"][1:], self.CATCH["history"] + " "):
            with self.subTest(part=part):
                self.assertRefused(self.edited("open", self.caught(history=part)), "open",
                                   f"catch.history {part!r} is no quoted history name in the history sources")
        self.assertRefused(self.edited("open", self.caught(rule="a GET starved")), "open", "catch.rule 'a GET starved' is no rule text")
        control, other = "ss1-open-share-peer-late", "ss2-three-commands-peer-read-altered"
        paired = self.paired(control)
        bound = lambda **parts: self.edited("open", self.caught(control=control, tally={**paired, **parts}))
        self.assertNotIn("open", [row["id"] for row in self.assertAdmitted(bound())["open_escapes"]])
        for field in ("history", "control"):
            with self.subTest(unnamed=field):
                self.assertRefused(self.edited("open", self.caught(control=control)), "open",
                                   f"catch.tally holds no entry named for catch.{field}")
        counted = {"runs": 500, "missed": 0}
        for part in ({"name": other, **counted}, {"name": self.CATCH["history"], "runs": 500},
                     {"name": self.CATCH["history"], "missed": 0}, self.CATCH["history"], None):
            with self.subTest(history=part):
                self.assertRefused(bound(history=part), "open", "catch.tally holds no entry named for catch.history")
        for part in ([{"name": other, **counted}], [{"name": control, "runs": 500}, {"name": other, **counted}],
                     [{"name": control, "missed": 0}, {"name": other, **counted}], [control], {"name": control, **counted}, None):
            with self.subTest(controls=part):
                self.assertRefused(bound(controls=part), "open", "catch.tally holds no entry named for catch.control")
        self.assertAdmitted(bound(controls=[{"name": other, **counted}, *paired["controls"]]))
        self.assertRefused(self.edited("open", self.caught(control=self.CATCH["history"])), "open",
                           f"catch.control {self.CATCH['history']!r} repeats catch.history")
        for control in ("ss1-no-such-control", "", ["x"]):
            with self.subTest(control=control):
                self.assertRefused(self.edited("open", self.caught(control=control)), "open",
                                   f"catch.control {control!r} is no quoted history name in the history sources")
        misread = self.caught(history="ss2-three-commands-peer-read-altered", rule="a complete read returned bytes other than the label's content")
        self.assertNotIn("open", [row["id"] for row in self.assertAdmitted(self.edited("open", misread))["open_escapes"]])
        self.assertRefused(self.edited("open", self.caught(tally={})), "open", "catch.tally is empty")
        self.assertRefused(self.edited("open", lambda row: [self.caught()(row), row.update(catch="history")]), "open", "catch lacks history")

    def test_a_catch_s_further_histories_are_judged_as_its_first(self):
        other = "ss2-three-commands-peer-read-altered"
        entry = {"history": other, "site": "Host::other", "tally": copy.deepcopy(self.CATCH["tally"])}
        also = lambda *entries, **changes: self.edited("open", self.caught(also=list(entries), **changes))
        shown = {"site": "Host::shown"}
        opened = self.assertAdmitted(also(entry, **shown))
        self.assertNotIn("open", [row["id"] for row in opened["open_escapes"]])
        self.assertRefused(also(entry), "open", "catch lacks site: a catch with further histories names its own site")
        for value in ([], {}, "history", None):
            with self.subTest(also=value):
                self.assertRefused(self.edited("open", self.caught(also=value, **shown)), "open", "catch.also is no nonempty list")
        also = lambda *entries, **changes: self.edited("open", self.caught(also=list(entries), **{**shown, **changes}))
        self.assertRefused(also(entry, other), "open", "catch.also[1] is no object")
        for field in ("history", "site", "tally"):
            with self.subTest(lacks=field):
                self.assertRefused(also({name: value for name, value in entry.items() if name != field}), "open",
                                   f"catch.also[0] lacks {field}")
        for history in ("ss1-no-such-history", "", ["x"], None):
            with self.subTest(history=history):
                self.assertRefused(also({**entry, "history": history}), "open",
                                   f"catch.also[0].history {history!r} is no quoted history name in the history sources")
        self.assertRefused(also({**entry, "history": self.CATCH["history"]}), "open",
                           f"catch.also[0].history {self.CATCH['history']!r} repeats a history of the catch")
        self.assertRefused(also(entry, entry), "open", f"catch.also[1].history {other!r} repeats a history of the catch")
        control = "ss1-open-share-peer-late"
        self.assertAdmitted(also(entry, control=control, tally=self.paired(control)))
        self.assertRefused(also({**entry, "history": control}, control=control, tally=self.paired(control)), "open",
                           f"catch.also[0].history {control!r} repeats a history of the catch")
        for site in ("", " ", None, ["Host::other"]):
            with self.subTest(site=site):
                self.assertRefused(also({**entry, "site": site}), "open", "catch.also[0].site is no nonblank text")
                self.assertRefused(also(entry, site=site), "open", "catch.site is no nonblank text")
        self.assertRefused(also({**entry, "tally": None}), "open", "catch.also[0].tally is no object")
        self.assertRefused(also({**entry, "tally": {}}), "open", "catch.also[0].tally is empty")
        self.assertRefused(also(entry, {**entry, "history": "ss1-get-beside-a-drained-share", "tally": {"build": self.BUILD, "runs": 500}}),
                           "open", "catch.also[1].tally holds no missed count")
        self.assertRefused(also({**entry, "tally": {**entry["tally"], "missed": 1}}), "open",
                           "catch.also[0].tally holds missed 1: each missed count of a catch is 0")
        self.assertRefused(also({**entry, "tally": {**entry["tally"], "build": "unfixed"}}), "open",
                           "catch.also[0].tally lacks its build digest")
        self.assertRefused(also({**entry, "tally": {"build": self.BUILD, "missed": 0}}), "open", "catch.also[0].tally records no run")

    def test_an_exclusion_naming_no_file_or_not_covering_its_row_is_refused(self):
        self.assertRefused(self.edited("excluded", lambda row: row.update(exclusion="no-such-exclusion")), "excluded",
                           "exclusion 'no-such-exclusion' names no file under verification/intake/exclusions/")
        self.assertRefused(self.edited("gap", lambda e: e["covers"].remove("excluded"), "exclusions"),
                           "excluded", "exclusion gap does not cover excluded")
        for edit, fragment in (
            (lambda e: e["covers"].append("open"), "covers 'open', which is no escape row naming gap"),
            (lambda e: e["covers"].append("dispute"), "covers 'dispute', which is no escape row naming gap"),
            (lambda e: e["covers"].append("excluded"), "covers 'excluded' more than once"),
            (lambda e: e["covers"].append({"id": "excluded"}), "which is no escape row naming gap"),
            (lambda e: e.pop("reason"), "lacks reason"),
            (lambda e: e.update(covers=[]), "covers needs the escape ids it excludes"),
            (lambda e: e.update(covers=5), "covers needs the escape ids it excludes"),
            (lambda e: e.update(id="bind"), "differs from its file name"),
            (lambda e: e.update(approval=""), "approval, when present, cites the owner's approval"),
        ):
            with self.subTest(fragment=fragment):
                self.assertRefused(self.edited("gap", edit, "exclusions"), "exclusions/gap", fragment)
        _, opened = self.edited("gap", lambda e: e["covers"].append("excluded"), "exclusions")
        self.assertEqual(opened["open_exclusions"], [{"id": "gap", "covers": 1}])
        self.reset()
        self.put("dispute", {**self.ROWS["dispute"], "exclusion": "gap"})
        self.put("gap", {**self.EXCLUSION, "covers": ["excluded", "dispute"]}, "exclusions")
        self.assertRefused(self.judge(), "exclusions/gap", "covers 'dispute', which is no escape row naming gap")
        self.reset()
        self.put("gap", "[]", "exclusions")
        self.assertRefused(self.judge(), "exclusions/gap", "is no JSON object")

    def test_an_approved_exclusion_leaves_the_open_list(self):
        opened = self.assertAdmitted(self.edited("gap", lambda e: e.update(approval="the owner's comment of #317"), "exclusions"))
        self.assertEqual(opened["open_exclusions"], [])
        self.assertEqual(opened["intake"]["exclusion"], 1)

    def test_a_property_action_without_its_form_or_with_an_absent_reference_is_refused(self):
        self.assertRefused(self.edited("change", lambda row: row.pop("property_action")), "change", "lacks property_action")
        for change, fragment in (
            ({"reference": self.RECORD[:-1]}, "is no record id of verification/obligations.json"),
            ({"place": "rule", "reference": "a fill admitted at last"}, "is no rule text of narrate/rules.rs"),
            ({"place": "model", "model": "quint/suffix.qnt", "reference": "Retains"}, "is no invariant of the model 'quint/suffix.qnt'"),
            ({"place": "model", "model": "verification/obligations.json", "reference": "Retained"}, "is no file under tla/ or quint/"),
            ({"place": "model", "model": "quint/../quint/suffix.qnt", "reference": "Retained"}, "is no file under tla/ or quint/"),
            ({"place": "model", "model": "quint/absent.qnt", "reference": "Retained"}, "is no file under tla/ or quint/"),
            ({"place": "model", "reference": "Retained"}, "model None is no file under tla/ or quint/"),
            ({"place": "catalog"}, "property_action is neither none with a reason nor added"),
            ({"place": "spec", "reference": "#297 R20"}, "property_action is neither none with a reason nor added"),
            ({"place": "documentation", "reference": "storage/writable.rs"}, "property_action is neither none with a reason nor added"),
            ({"place": "pull-request", "reference": "blotter pull request 1894"}, "property_action is neither none with a reason nor added"),
            ({"action": "removed"}, "property_action is neither none with a reason nor added"),
            ({"reference": " "}, "property_action is neither none with a reason nor added"),
            ({"action": "none", "reason": ""}, "property_action none needs a reason"),
        ):
            with self.subTest(change=change):
                self.assertRefused(self.edited("change", lambda row: row["property_action"].update(change)), "change", fragment)
        for change in ({"place": "model", "model": "quint/suffix.qnt", "reference": "Retained"},
                       {"place": "model", "model": "quint/suffix.qnt", "reference": "safety"},
                       {"place": "model", "model": "quint/capture.qnt", "reference": "LoadRetains"},
                       {"place": "model", "model": "quint/board.qnt", "reference": "OrphanConservation"},
                       {"place": "model", "model": "quint/grace.qnt", "reference": "Protected"},
                       {"place": "model", "model": "tla/Lifecycle.tla", "reference": "TypeOK"},
                       {"place": "model", "model": "tla/Identity.tla", "reference": "PutCaps"},
                       {"place": "model", "model": "tla/Identity.tla", "reference": "Headroom"},
                       {"place": "model", "model": "tla/Lifecycle.tla", "reference": "Publishes"},
                       {"place": "model", "model": "tla/IdentityMC.tla", "reference": "IdNoSharedPressure"},
                       {"place": "model", "model": "quint/loss.qnt", "reference": "safety"},
                       {"place": "model", "model": "quint/loss.qnt", "reference": "HostLossCreatesNothing"},
                       {"place": "model", "model": "quint/joins.qnt", "reference": "AcksAgree"},
                       {"place": "model", "model": "quint/joins.qnt", "reference": "ReachableHistoryIntact"},
                       {"place": "model", "model": "quint/session.qnt", "reference": "safety"},
                       {"place": "rule", "reference": "a fill admitted after the cache closed"},
                       {"action": "none", "reason": "the invariant already stated the clause"}):
            with self.subTest(change=change):
                self.assertAdmitted(self.edited("change", lambda row: row["property_action"].update(change)))

    def test_a_model_reference_is_a_property_a_passing_case_checks_for_that_model(self):
        for model, reference in (("tla/Lifecycle.tla", "Next"), ("tla/Identity.tla", "IdNoCappedPut"),
                                 ("quint/suffix.qnt", "init"), ("quint/suffix.qnt", "fits"), ("quint/suffix.qnt", "prior"),
                                 ("quint/suffix.qnt", "KEYS"), ("quint/suffix.qnt", "owned"),
                                 ("quint/suffix.qnt", "witnessRecovered"), ("tla/Identity.tla", "IdNoSharedPressure"),
                                 ("quint/loss.qnt", "runSafety"), ("quint/loss.qnt", "rootSafety"),
                                 ("quint/joins.qnt", "LiveAgrees"), ("quint/joins.qnt", "CutIsCapture"),
                                 ("quint/session.qnt", "unreached")):
            with self.subTest(model=model, reference=reference):
                self.assertRefused(self.edited("change", lambda row: row["property_action"].update(
                    place="model", model=model, reference=reference)), "change", f"{reference!r} is no invariant of the model")

    def judged_model(self, model, reference):
        """Judges the contract change with `reference` added in the model file `model`."""
        return self.edited("change", lambda row: row["property_action"].update(place="model", model=model, reference=reference))

    def stubbed_runner(self, root, edit):
        """Returns a patch of the `root` runner whose cases are the real ones passed through `edit`, with the
        property index cleared."""
        runner = verify.model_runner(root)
        stub = types.SimpleNamespace(**{name: getattr(runner, name) for name in dir(runner) if not name.startswith("__")})
        stub.cases = lambda: [changed for case in runner.cases() if (changed := edit(case)) is not None]
        self.cleared(verify.model_properties)
        return mock.patch.object(verify, "model_runner", lambda name: stub if name == root else runner)

    def test_each_filter_of_the_model_lookup_refuses_alone(self):
        self.cleared(verify.model_properties)
        quint, tla = ("quint/suffix.qnt", "Retained"), ("tla/Lifecycle.tla", "TypeOK")
        self.assertAdmitted(self.judged_model(*quint))
        self.assertAdmitted(self.judged_model(*tla))
        violated = lambda case: dataclasses.replace(case, expected="violation", depth=None) if case.family == "suffix" else case
        for root, model, edit in (
            ("quint", quint, violated),
            ("quint", quint, lambda case: dataclasses.replace(case, family="other") if case.family == "suffix" else case),
            ("quint", quint, lambda case: dataclasses.replace(case, mutations=[("x", "y")]) if case.family == "suffix" else case),
            ("tla", tla, lambda case: dataclasses.replace(case, expected="Error: Invariant TypeOK is violated.")),
            ("tla", tla, lambda case: dataclasses.replace(case, target="Other.tla", module="Other")),
            ("tla", tla, lambda case: dataclasses.replace(case, mutation=("TypeOK", "TypeOK"))),
            ("tla", tla, lambda case: dataclasses.replace(case, extra=case.extra + "CONSTANT TypeOK <- Other\n")),
            ("tla", tla, lambda case: dataclasses.replace(case, extra=case.extra + "CONSTANTS TypeOK <- Other\n")),
            ("tla", ("tla/Identity.tla", "PutCaps"),
             lambda case: dataclasses.replace(case, extra=case.extra + "CONSTANT PutCaps <- Other\n")),
        ):
            with self.subTest(root=root, edit=edit), self.stubbed_runner(root, edit):
                self.assertRefused(self.judged_model(*model), "change", f"{model[1]!r} is no invariant of the model")
        self.cleared(verify.model_properties)
        self.assertAdmitted(self.judged_model("tla/Identity.tla", "PutCaps"))
        def simulated(case):
            return case if case.family != "session" or case.command == "simulate" else None
        with self.stubbed_runner("quint", simulated):
            self.assertEqual([case.command for case in verify.model_runner("quint").cases() if case.family == "session"], ["simulate"])
            self.assertAdmitted(self.judged_model("quint/session.qnt", "safety"))
        with self.stubbed_runner("tla", lambda case: case):
            runner = verify.model_runner("tla")
            checked = runner.checked
            runner.checked = lambda config: {kind: [name for name in names if name != "Safety"]
                                             for kind, names in checked(config).items()}
            self.assertRefused(self.judged_model("tla/Identity.tla", "PutCaps"), "change", "'PutCaps' is no invariant of the model")

    def test_a_runner_that_cannot_load_or_list_its_cases_is_a_crash(self):
        def failing():
            raise ValueError("no cases")
        with self.stubbed_runner("quint", lambda case: case):
            verify.model_runner("quint").cases = failing
            with self.assertRaisesRegex(verify.Crash, "quint/check.py cannot list the properties of suffix.qnt: no cases"):
                self.judged_model("quint/suffix.qnt", "Retained")
        self.cleared(verify.model_runner, verify.model_properties)
        with mock.patch.object(verify, "load_script", side_effect=SyntaxError("broken")):
            with self.assertRaisesRegex(verify.Crash, "tla/check.py cannot be loaded: broken"):
                self.judged_model("tla/Lifecycle.tla", "TypeOK")

    def test_a_model_that_is_nested_or_no_utf8_text_is_refused(self):
        root = self.scratch({"quint/bad.qnt": b"\xff\xfe", "quint/nested/suffix.qnt": (verify.ROOT / "quint/suffix.qnt").read_text(),
                             "quint/suffix.qnt": b"", "tla/Lifecycle.tla": b""})
        (root / "quint/linked.qnt").symlink_to(root / "quint/nested/suffix.qnt")
        self.cleared(verify.model_properties, verify.bounded_text)
        with mock.patch.object(verify, "ROOT", root):
            self.assertIn("cannot be read", verify.model_gap("quint/bad.qnt", "safety"))
            for model in ("quint/nested/suffix.qnt", "quint/linked.qnt", "quint/bad.tla", "tla/Lifecycle.qnt"):
                with self.subTest(model=model):
                    self.assertIn("is no file under tla/ or quint/ that its runner reads", verify.model_gap(model, "Retained"))

    def test_a_quint_definition_counts_only_in_code_and_a_block_conjunction_is_followed(self):
        source = ("module m {\n  val safety = and {\n    first,\n    second,\n  }\n  /*\n  val safety = hidden\n  */\n"
                  "  // val first = commented\n  val first = third and (x or y) and Q::r\n  val second = a or b\n"
                  "  val third = \"// not a comment\" == s\n}\n")
        code = verify.quint_code(source)
        self.assertNotIn("hidden", code)
        self.assertIn('"// not a comment"', code)
        self.assertEqual(verify.quint_reached(code, "", "safety"), {"safety", "first", "second", "third"})
        self.assertEqual(verify.quint_reached(code, "  val wrap = safety and extraOnly\n", "wrap"),
                         {"wrap", "safety", "first", "second", "third", "extraOnly"})
        self.assertEqual(verify.quint_conjuncts("a and b or c"), [])
        self.assertEqual(verify.quint_conjuncts("if (c) a else b and d"), [])
        for body in ("a and f(x and y and z) and b", "a and (x) and b", "a and xs[i and j and k] and b",
                     "a and r{p and q and s} and b", "(x) and a and b", "and { a, f(x, y, z), b }", "and { a, xs[y, z], {y, z}, b }"):
            with self.subTest(body=body):
                self.assertEqual(verify.quint_conjuncts(body), ["a", "b"])
        for body in ("a and (b) or c", "a and xs[0] or c", "a and r{p} or c", "a and f(x) implies c"):
            with self.subTest(body=body):
                self.assertEqual(verify.quint_conjuncts(body), [])

    def test_a_quint_definition_inside_a_comment_of_the_model_is_no_property(self):
        model = (verify.ROOT / "quint/suffix.qnt").read_text()
        body, closed = model.rstrip().rsplit("\n", 1)
        self.assertEqual(closed, "}")
        root = self.scratch({"quint/suffix.qnt": f"{body}\n  /*\n  val safety = Hidden\n  val Hidden = true\n  */\n}}\n"})
        self.cleared(verify.model_properties, verify.bounded_text)
        with mock.patch.object(verify, "ROOT", root):
            self.assertIsNone(verify.model_gap("quint/suffix.qnt", "safety"))
            self.assertIsNone(verify.model_gap("quint/suffix.qnt", "Retained"))
            self.assertEqual(verify.model_gap("quint/suffix.qnt", "Hidden"),
                             "'Hidden' is no invariant of the model 'quint/suffix.qnt'")

    def test_an_incident_is_admitted_only_with_its_property_action(self):
        incident = {"id": "incident-1", "kind": "incident", "issue": 1}
        self.put("incident-1", incident)
        self.assertRefused(self.judge(), "incident-1", "lacks property_action")
        self.put("incident-1", {**incident, "property_action": {"action": "none", "reason": "the issue names no property"}})
        self.assertEqual(self.assertAdmitted(self.judge())["intake"]["incident"], 1)

    def test_a_disagreement_with_holds_and_no_corrected_or_without_both_sources_is_refused(self):
        for edit, fragment in (
            (lambda row: row.update(holds="source one"), "holds and no corrected pull request by number"),
            (lambda row: row.update(holds="source one", corrected=0), "holds and no corrected pull request by number"),
            (lambda row: row.update(holds="source one", corrected=-2200), "holds and no corrected pull request by number"),
            (lambda row: row.update(holds="source one", corrected=True), "holds and no corrected pull request by number"),
            (lambda row: row.update(holds="source one", corrected="blotter pull request 2200"), "holds and no corrected pull request by number"),
            (lambda row: row["sources"].pop(), "sources needs two citations"),
            (lambda row: row.pop("sources"), "sources needs two citations"),
            (lambda row: row["sources"].__setitem__(1, " "), "sources needs two citations"),
            (lambda row: row["sources"].append("source three"), "sources needs two citations"),
            (lambda row: row["sources"].__setitem__(1, " source one "), "sources needs two citations"),
            (lambda row: row.update(corrected=2200), "holds corrected and no holds"),
        ):
            with self.subTest(fragment=fragment):
                self.assertRefused(self.edited("dispute", edit), "dispute", fragment)
        opened = self.assertAdmitted(self.edited("dispute", lambda row: row.update(holds="source one", corrected=2200)))
        self.assertEqual(opened["open_disagreements"], [])

    def test_a_refused_disagreement_lists_as_open_without_its_sources(self):
        refusals, opened = self.edited("dispute", lambda row: row.update(sources=[[["deep"]], {"a": 1}]))
        self.assertIn({"code": "intake", "record": "dispute", "reason": "sources needs two citations"}, refusals)
        self.assertEqual(opened["open_disagreements"], [{"id": "dispute", "sources": []}])

    def test_a_field_of_the_wrong_type_is_refused_and_not_a_crash(self):
        self.assertRefused(self.edited("open", lambda row: row.update(cause=["workload"])), "open", "cause ['workload'] is none of")
        self.assertRefused(self.edited("open", self.caught(history=["x"])), "open", "catch.history ['x'] is no quoted history name")
        self.assertRefused(self.edited("open", self.caught(history="")), "open", "catch.history '' is no quoted history name")
        self.assertRefused(self.edited("open", self.caught(rule={})), "open", "catch.rule {} is no rule text")
        self.assertRefused(self.edited("open", self.caught(tally=None)), "open", "catch.tally is no object")
        self.assertRefused(self.edited("open", lambda row: row["property"].update(place="model", model=["tla"], pointer="TypeOK")),
                           "open", "is no file under tla/ or quint/")
        self.assertRefused(self.edited("excluded", lambda row: row["fix"]["regression"].update(path={"p": 1})),
                           "excluded", "is no Rust source of a crate")
        self.assertRefused(self.edited("gap", lambda e: e.update(covers=5), "exclusions"),
                           "excluded", "exclusion gap does not cover excluded")
        for edit, fragment in ((lambda row: row.update(holds=None, corrected=None), "holds, when present, states the owner's answer"),
                               (lambda row: row.update(holds=None, corrected=None), "holds and no corrected pull request by number")):
            self.assertRefused(self.edited("dispute", edit), "dispute", fragment)

    def test_a_guarded_field_of_the_wrong_type_is_refused_and_every_agreed_place_admits_an_open_row(self):
        for name, edit, fragment in (
            ("open", lambda row: row.update(property="the record's invariant"), "property needs its text, a pointer and a place"),
            ("open", lambda row: row.update(fix="not-delivered"), "fix needs a state among"),
            ("excluded", lambda row: row["fix"].update(regression="identity_tests"), "fix.regression needs a path and its tests"),
            ("excluded", lambda row: row.update(exclusion=["gap"]), "exclusion ['gap'] names no file"),
            ("open", lambda row: [row.update(fix="merged"), row["site"].pop("path")], "site needs a path and a function"),
        ):
            with self.subTest(fragment=fragment):
                self.assertRefused(self.edited(name, edit), name, fragment)
        self.assertEqual(verify.AGREED_PLACES, ("obligation", "rule", "spec", "documentation", "model", "pull-request"))
        for place in ("spec", "pull-request"):
            with self.subTest(place=place):
                self.assertAdmitted(self.edited("open", lambda row: row["property"].update(place=place, pointer="#297 R3")))

    def test_a_shape_invalid_catalog_record_resolves_no_reference(self):
        catalog = copy.deepcopy(CATALOG)
        record = next(r for r in catalog["records"] if r["id"] == self.RECORD)
        del record["reference"]
        refusals, _ = verify.intake_judgment(catalog, self.register)
        fragment = f"{self.RECORD!r} is no record id of verification/obligations.json"
        self.assertIn({"code": "intake", "record": "open", "reason": f"property {fragment}"}, refusals)
        self.assertIn({"code": "intake", "record": "change", "reason": f"property_action added {fragment}"}, refusals)

    def test_the_catalog_is_read_strictly(self):
        scratch = self.scratch({"repeated.json": '{"baseline": "a", "baseline": "b", "records": []}',
                                "nan.json": '{"baseline": NaN, "records": []}'})
        for name, fragment in (("repeated.json", "repeats the member 'baseline'"), ("nan.json", "holds NaN")):
            with self.subTest(name=name), mock.patch.object(verify, "CATALOG", scratch / name):
                with self.assertRaisesRegex(verify.Crash, fragment):
                    verify.read_catalog()

    def test_a_history_resolves_in_either_source_and_only_by_a_history_name(self):
        sources = [verify.WORLD_TESTS / "histories.rs", *(verify.WORLD_TESTS / "histories").rglob("*.rs")]
        declared = sum(int(n) for path in sources for n in re.findall(r"\[History; (\d+)\]", path.read_text()))
        self.assertEqual(len(verify.history_names()), declared)
        for history in ("h1-get-stale", "cr1-get-cancelled-on-a-held-read", "de1-publish-at-deadline"):
            with self.subTest(history=history):
                self.assertAdmitted(self.edited("open", self.caught(history=history)))
        for history in (self.CATCH["rule"], "A holds no GET", "a-get"):
            with self.subTest(history=history):
                self.assertRefused(self.edited("open", self.caught(history=history)), "open",
                                   "is no quoted history name in the history sources")

    RULES = (
        'const ORACLE: &[&str] = &[\n    "a rule // with a slash",\n    // "a commented rule",\n'
        '    /* "a blocked rule", /* nested */ "a nested rule", */\n    r"a raw rule",\n    "a last rule",\n];\n'
        'const RETIRED: &[&str] = &["a retired rule"];\nconst P: &str = r"\\";\n// "a rule after a raw string"\n'
        'const INLINE: &[&str] = &["an inline rule"];\n'
        'pub(crate) fn scoped() -> impl Iterator<Item = (&\'static str, &\'static str)> {\n'
        '    scope("oracle", ORACLE).chain(scope("inline", INLINE))\n}\n')
    HISTORIES = (
        'mod family;\nfn history(name: &\'static str) -> History { todo!() }\n'
        'const H: [History; 2] = [history("h-live"), /* history("h-blocked") /* x */ history("h-nested") */\n'
        '    history("h-after-char-\'"),\n];\nconst Q: char = \'"\';\n'
        'const UNCHAINED: [History; 1] = [history("h-unchained")];\n// history("h-commented")\n'
        'pub(crate) fn every() -> impl Iterator<Item = &\'static History> {\n    H\n        .iter()\n        .chain(scenarios())\n}\n'
        'fn scenarios() -> impl Iterator<Item = &\'static History> {\n    family::FAMILY.iter()\n}\n')

    def test_a_rule_or_history_counts_only_in_code_and_in_the_arrays_the_narrator_and_every_chain(self):
        scratch = self.scratch({"narrate/rules.rs": self.RULES, "histories.rs": self.HISTORIES,
                                "histories/family.rs": 'const FAMILY: [History; 1] = [history("h-family")];\n'})
        self.cleared(verify.rule_texts, verify.history_names)
        with mock.patch.object(verify, "WORLD_TESTS", scratch):
            self.assertEqual(verify.rule_texts(), {"a rule // with a slash", "a raw rule", "a last rule", "an inline rule"})
            self.assertEqual(verify.history_names(), {"h-live", "h-after-char-'", "h-family"})
        for name, text, fragment in (
            ("histories/family.rs", None, "cannot be read"),
            ("histories.rs", self.HISTORIES.replace("mod family;", ""), "whose module it does not declare"),
            ("histories/family.rs", "/* const FAMILY: [History; 1] = [];\n", "opens a block comment that never closes"),
            ("histories/family.rs", "const FAMILY: &[History] = &[];\n", "chains FAMILY, which family.rs declares as no"),
        ):
            with self.subTest(fragment=fragment):
                broken = self.scratch({"narrate/rules.rs": self.RULES, "histories.rs": self.HISTORIES,
                                       "histories/family.rs": 'const FAMILY: [History; 1] = [history("h-family")];\n'})
                if text is None:
                    (broken / name).unlink()
                    os.mkfifo(broken / name)
                else:
                    (broken / name).write_text(text)
                verify.history_names.cache_clear()
                with mock.patch.object(verify, "WORLD_TESTS", broken), self.assertRaisesRegex(verify.Crash, fragment):
                    verify.history_names()

    def test_a_history_constructor_is_read_to_the_parenthesis_that_closes_its_parameter_list(self):
        scratch = self.scratch({"histories.rs": (
            "fn paired(\n    name: &'static str,\n"
            "    (witnesses, premise): (&'static [&'static str], &'static [&'static str]),\n) -> History {\n    todo!()\n}\n"
            "fn called(name: &'static str, step: fn(u8) -> u8) -> History { todo!() }\n"
            "fn plain(name: &'static str) -> History { todo!() }\n"
            "fn stepped(name: &'static str, make: fn(u8) -> History) -> Vec<History> { todo!() }\n"
            "const WORDS: &str = \"fn quoted(name: &'static str\";\n"
            "fn quoted(label: &str) -> History { todo!() }\n"
            "fn r#type(name: &'static str) -> History { todo!() }\n"
            "fn r#worded(name: &'static str) -> History { todo!() }\n"
            "fn r#loop(name: &'static str) -> Vec<History> { todo!() }\n"
            'const H: [History; 9] = [\n    paired("h-paired", (&[], &[])),\n    called("h-called", bump),\n'
            '    plain("h-plain"),\n    stepped("h-stepped", make),\n    quoted("h-quoted"),\n'
            '    r#type("h-raw"),\n    worded("h-worded"),\n    r#plain("h-marked"),\n    r#loop("h-looped"),\n];\n'
            "pub(crate) fn every() -> impl Iterator<Item = &'static History> {\n    H.iter()\n}\n")})
        self.cleared(verify.history_names, verify.crate_source, verify.bounded_text)
        # A parameter list holds parentheses of its own: a tuple parameter with its type, and the type of a fn
        # pointer. The list ends at the parenthesis that closes it, and the fn is a constructor where `History`
        # is what it returns behind that one: a `-> History` inside the list, behind the parenthesis of a fn
        # pointer's own list, makes none of a fn that returns another type. The header is one of code: its words
        # in a literal make none of the fn of that name behind the literal, whose first parameter is no name. A
        # name is read with its `r#`, and rustc takes a name with and without it for one, in the header and in
        # the call; a fn with such a name that returns another type is still none.
        with mock.patch.object(verify, "WORLD_TESTS", scratch):
            self.assertEqual(verify.history_names(),
                             {"h-paired", "h-called", "h-plain", "h-raw", "h-worded", "h-marked"})

    def test_an_indexed_source_that_leaves_its_directory_or_is_no_regular_file_is_a_crash(self):
        outside = self.scratch({"rules.rs": self.RULES})
        for make in (lambda path: path.symlink_to(outside / "rules.rs"), os.mkfifo):
            scratch = self.scratch({})
            (scratch / "narrate").mkdir()
            make(scratch / "narrate/rules.rs")
            self.cleared(verify.rule_texts)
            with self.subTest(make=make), mock.patch.object(verify, "WORLD_TESTS", scratch):
                with self.assertRaisesRegex(verify.Crash, "narrate/rules.rs cannot be read"):
                    verify.rule_texts()

    def test_a_regression_resolves_through_the_module_declarations_of_its_target(self):
        for path, test in (
            ("crates/kestrike/src/failover/zone_loop_tests/config.rs",
             "failover::zone_loop::tests::config::the_default_configuration_validates"),
            ("crates/campaign-monitor/src/signals_tests.rs",
             "signals::tests::an_unresolved_failure_group_is_new_when_the_newest_earlier_sample_lacks_its_identity"),
            ("crates/kestrike/tests/inspect_cli.rs", "a_non_utf8_image_path_is_read_unchanged_and_verifies"),
        ):
            with self.subTest(test=test):
                self.assertAdmitted(self.edited("excluded", lambda row: row["fix"].update(
                    regression={"path": path, "tests": [test]})))
        for path, test in (
            ("crates/kestrike/src/failover/zone_loop_tests/config.rs",
             "failover::zone_loop_tests::config::the_default_configuration_validates"),
            ("crates/campaign-monitor/src/signals_tests.rs",
             "signals_tests::an_unresolved_failure_group_is_new_when_the_newest_earlier_sample_lacks_its_identity"),
            ("crates/kestrike/tests/inspect_cli.rs", "inspect_cli::a_non_utf8_image_path_is_read_unchanged_and_verifies"),
            (self.REGRESSION["path"], "tree::" + self.REGRESSION["tests"][0]),
        ):
            with self.subTest(alias=test):
                self.assertRefused(self.edited("excluded", lambda row: row["fix"].update(
                    regression={"path": path, "tests": [test]})), "excluded", f"declares no #[test] fn {test!r}")

    def test_a_regression_counts_only_a_declared_test_fn_in_code(self):
        root = self.scratch({
            "crates/demo/Cargo.toml": '[package]\nname = "demo"\n',
            "crates/demo/src/lib.rs": '#[cfg(test)]\nmod a;\n// mod gone;\nmod b {\n    #[cfg(test)]\n    mod c;\n'
                                      '    const B: (&str, char) = ("}", \'}\');\n    #[test]\n    fn inner() {}\n    include!("inc.rs");\n}\n'
                                      '#[test]\nfn after() {}\nmod cycle;\n#[path = "renamed.rs"]\nmod moved;\n'
                                      '#[cfg(any())]\n#[path = "a.rs"]\nmod off;\n'
                                      '#[cfg(false)]\nmod never {\n    #[test]\n    fn unbuilt() {}\n}\n'
                                      '#[cfg(any())]\n#[test]\nfn disabled() {}\n',
            "crates/demo/src/a.rs": '/* #[test]\nfn blocked() {} */\n#[cfg_attr(\n    miri,\n    ignore\n)]\n#[test]\n'
                                    'fn wrapped() {}\nconst S: &str = "#[test] fn quoted() {}";\nfn plain() {}\n'
                                    '/*\n#[test]\nfn blocked_lines() {}\n*/\nconst T: &str = "\n#[test]\nfn quoted_lines() {}\n";\n'
                                    '#[cfg(test)]\nfn helper() {}\n'
                                    '#[test]\n// a line comment\n\n/// a doc comment\nfn commented() {}\n',
            "crates/demo/src/gone.rs": "#[test]\nfn undeclared() {}\n",
            "crates/demo/src/b/c.rs": "#[test]\nfn nested() {}\n",
            "crates/demo/src/open.rs": "/* never closed\n",
            "crates/demo/src/main.rs": "mod cli;\n",
            "crates/demo/src/cli.rs": "#[test]\nfn parses() {}\n",
            "crates/demo/src/inc.rs": "mod d;\n",
            "crates/demo/src/b/d.rs": "#[test]\nfn included() {}\n",
            "crates/demo/src/d.rs": "#[test]\nfn included() {}\n",
            "crates/demo/src/cycle.rs": 'include!("cycle.rs");\n#[test]\nfn turns() {}\n',
            "crates/demo/src/renamed.rs": "#[test]\nfn relocated() {}\n",
            "crates/demo/tests/flat.rs": '#[path = "flat/part.rs"]\nmod part;\n',
            "crates/demo/tests/flat/part.rs": "#[test]\nfn split() {}\n",
            "crates/demo/tests/deep/main.rs": "mod part;\n",
            "crates/demo/tests/deep/part.rs": "#[test]\nfn held() {}\n",
            "crates/demo/tests/lone/part.rs": "#[test]\nfn rootless() {}\n",
            "crates/demo/benches/bench.rs": "#[test]\nfn measured() {}\n",
            "crates/demo/src/notes.md": "#[test]\nfn noted() {}\n",
            "crates/demo/build.rs": "#[test]\nfn built() {}\n",
            "crates/loose.rs": "#[test]\nfn loose() {}\n",
            "tools/demo/src/lib.rs": "#[test]\nfn tooled() {}\n",
        })
        with mock.patch.object(verify, "ROOT", root):
            def gap(path, test):
                return verify.regression_gap(verify.regression_target(path), test)
            self.assertIsNone(gap("crates/demo/src/a.rs", "a::wrapped"))
            self.assertIsNone(gap("crates/demo/src/a.rs", "a::commented"))
            self.assertIsNone(gap("crates/demo/src/b/c.rs", "b::c::nested"))
            self.assertIsNone(gap("crates/demo/src/lib.rs", "b::inner"))
            self.assertIsNone(gap("crates/demo/src/lib.rs", "after"))
            self.assertIsNone(gap("crates/demo/src/cli.rs", "cli::parses"))
            self.assertIsNone(gap("crates/demo/src/d.rs", "b::d::included"))
            self.assertIsNone(gap("crates/demo/src/cycle.rs", "cycle::turns"))
            self.assertIsNone(gap("crates/demo/src/renamed.rs", "moved::relocated"))
            self.assertIsNone(gap("crates/demo/tests/flat/part.rs", "part::split"))
            self.assertIsNone(gap("crates/demo/tests/deep/part.rs", "part::held"))
            for path in ("crates/demo/benches/bench.rs", "crates/demo/src/notes.md", "crates/demo/build.rs", "crates/loose.rs",
                         "tools/demo/src/lib.rs", "crates/demo/src", "crates/demo/src/absent.rs",
                         "crates/demo/tests/lone/part.rs"):
                with self.subTest(path=path):
                    self.assertIsNone(verify.regression_target(path))
            for path, test in (("crates/demo/src/a.rs", "a::blocked"), ("crates/demo/src/a.rs", "a::quoted"),
                               ("crates/demo/src/a.rs", "a::plain"), ("crates/demo/src/gone.rs", "gone::undeclared"),
                               ("crates/demo/src/b/c.rs", "c::nested"), ("crates/demo/src/a.rs", "a::blocked_lines"),
                               ("crates/demo/src/a.rs", "a::quoted_lines"), ("crates/demo/src/a.rs", "a::helper"),
                               ("crates/demo/src/lib.rs", "inner"), ("crates/demo/src/lib.rs", "b::after"),
                               ("crates/demo/src/d.rs", "d::included"), ("crates/demo/src/b/d.rs", "b::d::included"),
                               ("crates/demo/src/cycle.rs", "cycle::inner::turns"),
                               ("crates/demo/src/renamed.rs", "renamed::relocated"),
                               ("crates/demo/src/a.rs", "off::wrapped"), ("crates/demo/src/lib.rs", "never::unbuilt"),
                               ("crates/demo/src/lib.rs", "disabled"),
                               ("crates/demo/tests/flat/part.rs", "flat::part::split"),
                               ("crates/demo/tests/flat/part.rs", "split")):
                with self.subTest(test=test):
                    self.assertEqual(gap(path, test), f"fix.regression {path!r} declares no #[test] fn {test!r}")
            (root / "crates/demo/src/lib.rs").write_text("mod open;\n")
            verify.crate_source.cache_clear()
            verify.bounded_text.cache_clear()
            self.assertIn("opens a block comment that never closes", gap("crates/demo/src/open.rs", "open::x"))
        verify.crate_source.cache_clear()
        verify.bounded_text.cache_clear()

    def walked(self, files):
        """Return the gap of a regression file and a test ID in a scratch crate `demo` whose `src/` holds `files`,
        the path written from `src/`, and that crate's root file."""
        root = self.scratch({"crates/demo/Cargo.toml": '[package]\nname = "demo"\n',
                             **{f"crates/demo/src/{name}": text for name, text in files.items()}})
        self.cleared(verify.crate_source, verify.bounded_text)
        patched = mock.patch.object(verify, "ROOT", root)
        patched.start()
        self.addCleanup(patched.stop)
        return (lambda path, test: verify.regression_gap(verify.regression_target(f"crates/demo/src/{path}"), test),
                root / "crates/demo/src/lib.rs")

    def test_a_module_path_leads_to_each_file_that_its_items_name_by_a_path_value_of_each_form(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": '#[path = r"raw.rs"]\nmod plain;\n#[path = r#"marked.rs"#]\nmod mark;\n'
                      '#[cfg_attr(loom, path = "sync_loom.rs")]\nmod sync;\n'
                      '#[cfg_attr(unix, path = "unix.rs")]\n#[cfg_attr(windows, path = "windows.rs")]\nmod platform;\n'
                      '#[path = "pool"]\nmod pond {\n    mod fish;\n}\n'
                      '#[cfg_attr(loom, path = "alt")]\nmod shelf {\n    mod item;\n}\n'
                      '#[cfg(kani)]\n#[path = "clock_stub.rs"]\nmod clock;\n#[cfg(not(kani))]\nmod clock;\n'
                      '#[doc = "path = \\"decoy.rs\\""]\nmod noted;\n'
                      '#[r#path = "word.rs"]\nmod spelled;\n#[r#path = "tank"]\nmod bowl {\n    mod fish;\n}\n',
            **{name: test for name in (
                "raw.rs", "plain.rs", "marked.rs", "mark.rs", "sync.rs", "sync_loom.rs", "unix.rs", "pool/fish.rs",
                "pond/fish.rs", "alt/item.rs", "shelf/item.rs", "clock.rs", "clock_stub.rs", "noted.rs", "decoy.rs",
                "word.rs", "spelled.rs", "tank/fish.rs", "bowl/fish.rs")}})
        # A raw string names its file as a string does, and the file at the item's default place is then no
        # module; the raw identifier `r#path` names the attribute as the word does, on an item and on a block,
        # as rustc 1.99.0 reads it. A value inside `cfg_attr` holds in some builds, so its file and the default file are both the
        # module; of two such values each file that exists is. A value on a block names the directory of the
        # block's items, and a block whose value stands inside `cfg_attr` has both directories. Two items of one
        # name under two conditions each name their file. The words of a value inside a string are none.
        for path, name in (("raw.rs", "plain::t"), ("marked.rs", "mark::t"), ("sync.rs", "sync::t"),
                           ("sync_loom.rs", "sync::t"), ("unix.rs", "platform::t"), ("pool/fish.rs", "pond::fish::t"),
                           ("alt/item.rs", "shelf::item::t"), ("shelf/item.rs", "shelf::item::t"),
                           ("clock_stub.rs", "clock::t"), ("clock.rs", "clock::t"), ("noted.rs", "noted::t"),
                           ("word.rs", "spelled::t"), ("tank/fish.rs", "bowl::fish::t")):
            with self.subTest(named=path):
                self.assertIsNone(gap(path, name))
        for path, name in (("plain.rs", "plain::t"), ("mark.rs", "mark::t"), ("pond/fish.rs", "pond::fish::t"),
                           ("decoy.rs", "noted::t"), ("spelled.rs", "spelled::t"), ("bowl/fish.rs", "bowl::fish::t")):
            with self.subTest(unnamed=path):
                self.assertEqual(gap(path, name), f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")
        # `module_walk` returns the first of the walks, the first item's file.
        self.assertEqual([found[0].name for found in verify.module_walks(root, ["clock"], root.parents[1])],
                         ["clock_stub.rs", "clock.rs"])
        self.assertEqual(verify.module_walk(root, ["clock"], root.parents[1])[0].name, "clock_stub.rs")
        # A plain value whose file is absent is a source that cannot be read, as a value is no default place.
        (root.parent / "raw.rs").unlink()
        verify.crate_source.cache_clear()
        verify.bounded_text.cache_clear()
        self.assertIn("cannot be resolved", gap("plain.rs", "plain::t"))

    def test_a_file_that_a_value_inside_cfg_attr_and_the_item_s_name_both_give_is_walked_under_each_ownership(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({"lib.rs": '#[cfg_attr(flat, path = "x.rs")]\nmod x;\n', "x.rs": "mod y;\n",
                                 **{name: test for name in ("y.rs", "x/y.rs")}})
        # `x.rs` is the item's file by the value, where it owns its directory, and by the item's name, where its
        # modules stand under `x/`. rustc 1.99.0 compiles `x::y` from `y.rs` in a build that meets the condition
        # and from `x/y.rs` in one that does not, so each file is the module.
        self.assertIsNone(gap("y.rs", "x::y::t"))
        self.assertIsNone(gap("x/y.rs", "x::y::t"))
        self.assertEqual([found[0] for found in verify.module_walks(root, ["x", "y"], root.parents[1])],
                         [(root.parent / name).resolve() for name in ("y.rs", "x/y.rs")])

    def test_an_attribute_of_an_item_is_read_by_its_tokens_wherever_its_lines_break(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": "# [cfg(any())]\n#[test]\nfn spaced() {}\n#\n[cfg(any())]\n#[test]\nfn broken() {}\n"
                      "#[cfg(any())]\n#[cfg_attr(any(), doc([[[1]]]))]\n#[test]\nfn deep() {}\n"
                      "fn other() {} #[cfg(any())]\n#[test]\nfn shared() {}\n\x0c#[cfg(any())]\n#[test]\nfn fed() {}\n"
                      "#[test]\nfn plain() {}\nfn helper() {} #[test]\nfn tailed() {}\n# [test]\nfn marked() {}\n"
                      "#[test]\x0c\nfn paged() {}\n#[test]\u200e\nfn turned() {}\n"
                      "# [cfg(not(test))]\n#[test]\nfn untested() {}\n"
                      '# [cfg(feature = "a")]\nmod gated;\n# [path = "other.rs"]\nmod named;\n# [cfg(any())]\nmod gone;\n'
                      '# [cfg(any())]\ninclude!("inc.rs");\n#[test]\nfn last() { other(); helper() }\n',
            "gated.rs": '#[cfg(not(feature = "a"))]\n' + test, "inc.rs": "mod m;\n",
            **{name: test for name in ("other.rs", "named.rs", "gone.rs", "m.rs")}})
        absent = "fix.regression 'crates/demo/src/{}' declares no #[test] fn {!r}".format
        unmet = "fix.regression test {!r} stands under conditions that no build meets together: {}".format
        # rustc 1.99.0 lists `plain`, `tailed`, `marked`, `paged`, `turned`, `last` and `named::t` of this crate,
        # the last from `other.rs`, with the feature `a` and without. No build compiles an item under
        # `cfg(any())` wherever the attribute's lines break: with blank or a line's end behind its `#`, above
        # an attribute whose brackets nest four deep, on the line of the item before, and behind a form feed.
        for name in ("spaced", "broken", "deep", "shared", "fed"):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap("lib.rs", name), absent("lib.rs", name))
        # The attribute that makes a fn a test is read the same way: on the line of the item before, with
        # blank behind its `#`, and with a form feed or a mark of direction, which rustc reads as blank,
        # between it and the fn. An attribute behind the item before is none of the next item behind it.
        for name in ("plain", "tailed", "marked", "paged", "turned", "last"):
            with self.subTest(test=name):
                self.assertIsNone(gap("lib.rs", name))
        # Each reader of an item's attributes takes such a line: the conditions of a test and of a `mod` item,
        # the `path` value of a `mod` item, whose default place is then no module, a `mod` item that no build
        # compiles, and an `include!` call that no build reads.
        for reader, path, name, expected in (
                ("a test's conditions", "lib.rs", "untested", unmet("untested", "cfg(not(test))")),
                ("a mod item's conditions", "gated.rs", "gated::t",
                 unmet("gated::t", 'cfg(feature = "a"), cfg(not(feature = "a"))')),
                ("a path value", "other.rs", "named::t", None),
                ("a default place beside a plain value", "named.rs", "named::t", absent("named.rs", "named::t")),
                ("a mod item no build compiles", "gone.rs", "gone::t", absent("gone.rs", "gone::t")),
                ("an include call no build reads", "m.rs", "m::t", absent("m.rs", "m::t"))):
            with self.subTest(reader=reader):
                self.assertEqual(gap(path, name), expected)
        # The lists of `scripts/subject-lists.py` read a scope's `mod` items through the same functions: the
        # item that no build compiles and the item behind the call that no build reads are none, and the
        # item with a plain `path` value has that file for its one place.
        crate = root.parents[1]
        state = verify.file_scope(root, crate, True)
        self.assertEqual(verify.module_names(state, crate), ["gated", "named"])
        self.assertEqual([(kind, [(place[0].name, place[2]) for place in places])
                          for kind, places, _ in verify.module_steps(state, "named", crate)], [("file", [("other.rs", True)])])

    def test_a_mark_of_direction_is_blank_where_an_attribute_or_the_header_of_a_body_is_read(self):
        test, ltr, rtl = "#[test]\nfn t() {}\n", "\u200e", "\u200f"
        gap, _ = self.walked({
            "lib.rs": f"#{ltr}[cfg(any())]\n#[test]\nfn left() {{}}\n#{rtl}[cfg(any())]\n#[test]\nfn right() {{}}\n"
                      f"#[{ltr}cfg{rtl}({ltr}any{rtl}({ltr}){rtl}){ltr}]\n#[test]\nfn inside() {{}}\n"
                      f"#[cfg(any(){ltr},{rtl})]\n#[test]\nfn ended() {{}}\n"
                      f"#[{ltr}cfg_attr{rtl}(test,{ltr}cfg(any()){rtl}){ltr}]\n#[test]\nfn listed() {{}}\n"
                      f"#{ltr}[cfg(not(test))]\n#[test]\nfn untested() {{}}\n"
                      f"fn{ltr}outer() {{\n    #[test]\n    fn in_fn() {{}}\n}}\n"
                      f"const{ltr}HELD{ltr}: () ={rtl}{{\n    #[test]\n    fn in_const() {{}}\n}};\n"
                      f"static{ltr}mut{rtl}COUNT: u8 = {{\n    #[test]\n    fn in_static() {{}}\n    0\n}};\n"
                      "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }\n"
                      f"#{ltr}[cfg(any())]\nwrap! {{\n    #[test]\n    fn in_call() {{}}\n}}\n"
                      f"mod ahead {{\n    {ltr}#![cfg(any())]\n    #[test]\n    fn t() {{}}\n}}\n"
                      f"mod behind {{\n    #{ltr}!{rtl}[cfg(any())]\n    #[test]\n    fn t() {{}}\n}}\n"
                      f'#{ltr}[cfg(any())]\nmod gone;\n#[cfg({ltr}any(),{rtl})]\ninclude!("inc.rs");\n'
                      f'#[{ltr}path{rtl}={ltr}"other.rs"]\nmod named;\nmod top;\nmod bang;\nmod run;\n'
                      f"#{ltr}[test]\nfn marked() {{}}\n#[{ltr}test{rtl}]\nfn beside() {{}}\n#[test]\nfn plain() {{}}\n",
            "top.rs": f"{ltr}#{ltr}![cfg(any())]\n" + test, "bang.rs": f"#!{ltr}[cfg(any())]\n" + test,
            "run.rs": f"#!/usr/bin/env run\n{ltr}#![cfg(any())]\n" + test, "inc.rs": "mod m;\n",
            **{name: test for name in ("gone.rs", "m.rs", "other.rs", "named.rs")}})
        absent = "fix.regression 'crates/demo/src/{}' declares no #[test] fn {!r}".format
        unmet = "fix.regression test {!r} stands under conditions that no build meets together: {}".format
        # rustc 1.99.0 lists `marked`, `beside`, `plain` and `named::t` of this crate, the last from `other.rs`:
        # its lexer reads the marks U+200E and U+200F as blank, so one between two tokens parts them as a space
        # does. No build compiles an item, a `mod` item, an `include!` call or a scope under `cfg(any())` with
        # a mark behind the `#` of the attribute, behind its `!`, ahead of it at the top of a block, of a file
        # and behind a shebang line, or between the tokens inside its bracket, the comma that ends its list
        # among them.
        for path, name in (("lib.rs", "left"), ("lib.rs", "right"), ("lib.rs", "inside"), ("lib.rs", "ended"),
                           ("lib.rs", "ahead::t"), ("lib.rs", "behind::t"), ("gone.rs", "gone::t"), ("m.rs", "m::t"), ("top.rs", "top::t"),
                           ("bang.rs", "bang::t"), ("run.rs", "run::t")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name), absent(path, name))
        # A fn whose header holds a mark behind the word `fn`, and a `const` and a `static` with one behind the
        # word, behind `mut`, ahead of the colon and behind the `=`, hold their items as any other: rustc lists
        # no test there.
        for name in ("in_fn", "in_const", "in_static"):
            with self.subTest(local=name):
                self.assertEqual(gap("lib.rs", name), absent("lib.rs", name))
        # A condition behind such a `#` is weighed: on a test, ahead of the block of a macro call, and the
        # `cfg` that a `cfg_attr` with marks beside its name, in its list and behind it yields.
        for name, conditions in (("untested", "cfg(not(test))"), ("in_call", "cfg(any())"),
                                 ("listed", "cfg(not(all(test, not(any()))))")):
            with self.subTest(unmet=name):
                self.assertEqual(gap("lib.rs", name), unmet(name, conditions))
        # The attribute `test` makes a test with a mark behind its `#` and beside the word, and a `path` value
        # with marks beside its name and its `=` names the module's file, whose default place is then none.
        for path, name in (("lib.rs", "marked"), ("lib.rs", "beside"), ("lib.rs", "plain"), ("other.rs", "named::t")):
            with self.subTest(test=name):
                self.assertIsNone(gap(path, name))
        self.assertEqual(gap("named.rs", "named::t"), absent("named.rs", "named::t"))
        # The attributes above an item are read only in a text that holds the bracket of a `cfg` that no build
        # meets: without one no item of the text stands under such an attribute.
        with mock.patch.object(verify, "attributes_above", wraps=verify.attributes_above) as above:
            self.assertFalse(verify.unbuilt_above("#[cfg(test)]\n#[test]\nfn t() {}\n", 21))
            self.assertEqual(above.call_count, 0)
            self.assertTrue(verify.unbuilt_above(f"#{ltr}[cfg(any())]\n#[test]\nfn t() {{}}\n", 23))
            self.assertFalse(verify.unbuilt_above(f"#{ltr}[cfg(any())]\nfn u() {{}}\n#[test]\nfn t() {{}}\n", 35))
            self.assertEqual(above.call_count, 2)
        # The bracket of an attribute behind such a `#`, on the way from a `cfg` to its group, is no group.
        code, masked, _ = verify.rust_views(f"#[cfg(any())]\n#{ltr}[allow(unused)]\n(a)\n", "lib.rs")
        self.assertEqual([group[:2] for group in verify.gated_groups(code, masked)], [(32, 35)])

    def test_a_test_fn_inside_the_body_of_a_fn_or_the_block_of_a_const_or_a_static_is_local_to_it(self):
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }\n"
                      "macro_rules! set { ($name:ident = { $($t:tt)* }) => { $($t)* }; }\n"
                      "macro_rules! made {\n    () => {\n        #[test]\n        fn from_arm() {}\n    };\n}\nmade!();\n"
                      "fn outer() {\n    #[test]\n    fn in_fn() {}\n}\n"
                      "const _: () = {\n    #[test]\n    fn in_const() {}\n};\n"
                      "static HELD: [u8; 2] = {\n    #[test]\n    fn in_static() {}\n    [0; 2]\n};\n"
                      "pub(crate) const unsafe fn qualified<T: Copy>(_: [T; 2]) -> [u8; 2]\nwhere\n    T: Sized,\n{\n"
                      "    #[test]\n    fn in_qualified() {}\n    [0; 2]\n}\n"
                      "fn holder() {\n    wrap! {\n        #[test]\n        fn in_call_in_fn() {}\n    }\n}\n"
                      "wrap! {\n    fn inner_holder() {\n        #[test]\n        fn in_fn_in_call() {}\n    }\n}\n"
                      "#[test]\nfn a_test() {\n    #[test]\n    fn in_test() {}\n}\n"
                      "trait Shape {\n    fn area(&self) -> u8;\n    fn name(&self) -> u8 {\n        #[test]\n"
                      "        fn in_method() {}\n        0\n    }\n}\n"
                      "wrap! {\n    #[test]\n    fn in_call() {}\n}\n"
                      "set! {\n    held = {\n        #[test]\n        fn in_set_group() {}\n    }\n}\n"
                      "const LIMIT: u8 = 3;\n#[test]\nfn behind_const() {}\n"
                      "fn declared_by<const N: usize>() -> usize {\n    N\n}\n#[test]\nfn behind_fn() {}\n"
                      "fn sized(_: [u8; { 2 }]) {\n    #[test]\n    fn in_sized() {}\n}\n"
                      "const r#type: () = {\n    #[test]\n    fn in_raw() {}\n};\n"
                      "static mut COUNT: u8 = {\n    #[test]\n    fn in_mut() {}\n    0\n};\n"
                      "macro_rules! keep { (const $name:ident: $kind:ty { $($t:tt)* }) => { $($t)* }; }\n"
                      "keep! {\n    const KEPT: u8 {\n        #[test]\n        fn behind_colon() {}\n    }\n}\n"
                      "macro_rules! after { (fn $name:ident(); { $($t:tt)* }) => { $($t)* }; }\n"
                      "after! {\n    fn declared();\n    {\n        #[test]\n        fn behind_declared() {}\n    }\n}\n"
                      "macro_rules! tag { (fn $name:ident) => {}; }\ntag! { fn alpha }\n"
                      "wrap! {\n    #[test]\n    fn behind_tag() {}\n}\n"
                      "macro_rules! group { (($($a:tt)*) [$($b:tt)*] { $($t:tt)* }) => { $($t)* }; }\n"
                      "group! {\n    (fn beta) [fn gamma]\n    {\n        #[test]\n        fn behind_groups() {}\n    }\n}\n"
                      "pub struct Wrap<const N: usize>;\npub trait Kept<const N: usize> {}\n"
                      "pub fn returned() -> Wrap<{ 1 }> {\n    #[test]\n    fn in_returned() {}\n    Wrap\n}\n"
                      "pub fn bounded<T: Kept<{ 2 }>>(_: T) {\n    #[test]\n    fn in_bounded() {}\n}\n"
                      "pub fn clause<T>(_: T)\nwhere\n    T: Kept<{ 2 }>,\n{\n    #[test]\n    fn in_clause() {}\n}\n"
                      "pub fn nested() -> Vec<Wrap<{ 1 >> 1 }>> {\n    #[test]\n    fn in_nested() {}\n    Vec::new()\n}\n"
                      "pub struct Pair<const A: usize, const B: usize>;\n"
                      "pub fn paired() -> Pair<{ 1 }, { 2 }> {\n    #[test]\n    fn in_paired() {}\n    Pair\n}\n"
                      "wrap! {\n    pub fn argued() -> Wrap<{\n        #[test]\n        fn in_argument() {}\n        1\n"
                      "    }> {\n        Wrap\n    }\n}\n"
                      "pub const TYPED: Wrap<{ 1 }> = {\n    #[test]\n    fn in_typed_const() {}\n    Wrap\n};\n"
                      "pub static STOOD: Wrap<{ 1 } > = {\n    #[test]\n    fn in_typed_static() {}\n    Wrap\n};\n"
                      "macro_rules! proved { ($($t:tt)*) => {}; }\n"
                      "proved! {\n    fn lemma(a: u8, b: u8)\n        ensures\n            a < b,\n    {\n"
                      "        #[test]\n        fn in_lemma() {}\n    }\n}\n"
                      "macro_rules! pass { (fn $name:ident { $($t:tt)* }) => { $($t)* }; }\n"
                      "pass! {\n    fn marker {\n        #[test]\n        fn behind_name() {}\n    }\n}\n"
                      "macro_rules! equal { (fn $name:ident() = { $($t:tt)* }) => { $($t)* }; }\n"
                      "equal! {\n    fn chosen() = {\n        #[test]\n        fn behind_equals() {}\n    }\n}\n"
                      "macro_rules! pass_fn { (fn $name:ident() { $($t:tt)* }) => { $($t)* }; }\n"
                      "pass_fn! {\n    fn listed() {\n        #[test]\n        fn in_passed() {}\n    }\n}\n"
                      "mod inline {\n    #[test]\n    fn t() {}\n}\n"})
        # rustc 1.99.0 lists fourteen tests of this crate and none of the twenty that stand inside the body of
        # a fn or the block that a `const` or a `static` item is set to: such an item is local to the block. The
        # body of a fn with qualifiers, generics, a return type and a `where` clause, of a fn inside a macro
        # call, of a test, of a method that a trait provides, and of a fn whose parameter list holds a brace
        # inside a bracket; a macro call's block inside a fn body; and the block of a `const` under a raw
        # identifier and of a `static mut`. A brace between the angle brackets of a header is a const argument
        # and no body: in a return type, with a shift inside it as well and as one of two, in a bound of the
        # generics and of a `where` clause, and in the type of a `const` and of a `static`. A header that a
        # macro reads, with a comparison in a clause behind its parameter list, has its body behind the
        # clause's comma. A const argument is a block of its item as the body is: a test that it declares
        # inside a macro call, where the walk reads no other brace as an item's, is local to it.
        for name in ("in_fn", "in_const", "in_static", "in_qualified", "in_call_in_fn", "in_fn_in_call", "in_test",
                     "in_method", "in_sized", "in_raw", "in_mut", "in_returned", "in_bounded", "in_clause", "in_nested",
                     "in_paired", "in_typed_const", "in_typed_static", "in_lemma", "in_argument"):
            with self.subTest(local=name):
                self.assertEqual(gap("lib.rs", name), f"fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn {name!r}")
        # A test stays one in the block of a macro call, in a `macro_rules!` arm, in a group that a macro call
        # sets a name to, behind a `const` set to no block and behind a fn with a `const` parameter, and in a
        # block of a macro call that stands behind the header of a `const` with no `=`, behind a fn that a `;`
        # ends, behind a fn that the call's closing brace ends, and behind a fn that the closing of a group
        # of parentheses or of square brackets ends. A fn item has a parameter list, so a brace behind
        # the word `fn` and a name with no group of parentheses between is the input of a macro and no body,
        # and so is a brace that an `=` sets a fn to.
        for name in ("a_test", "from_arm", "in_call", "in_set_group", "behind_const", "behind_fn", "behind_colon",
                     "behind_declared", "behind_tag", "behind_groups", "behind_name", "behind_equals", "inline::t"):
            with self.subTest(listed=name):
                self.assertIsNone(gap("lib.rs", name))
        # The walk expands no macro. A macro that takes the tokens of a whole fn item, its parameter list
        # among them, and gives the items of the block is read as that fn item: rustc lists the fourteenth
        # test, `in_passed`, and the walk refuses it.
        self.assertEqual(gap("lib.rs", "in_passed"), "fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn 'in_passed'")
        # The bodies of a file are read only for a fn that stands inside a block of its scope: a test at the
        # top of its scope, a file's or an inline module's, takes no reading of them, and one inside a macro
        # call's block takes one.
        with mock.patch.object(verify, "item_bodies", wraps=verify.item_bodies) as bodies:
            self.assertIsNone(gap("lib.rs", "behind_const"))
            self.assertIsNone(gap("lib.rs", "inline::t"))
            self.assertEqual(bodies.call_count, 0)
            self.assertIsNone(gap("lib.rs", "in_call"))
            self.assertEqual(bodies.call_count, 1)
        # rustc refuses a file for a closing brace that opens nothing. Behind one, as many braces close as
        # open ahead of a fn inside a body, so the walk reads it as one at the top of its scope.
        gap, _ = self.walked({"lib.rs": "}\nfn outer() {\n    #[test]\n    fn inner() {}\n}\n"})
        self.assertIsNone(gap("lib.rs", "inner"))

    def test_a_test_fn_counts_only_where_each_brace_around_it_is_a_module_s_or_stands_in_a_macro_s_input(self):
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }\n"
                      "macro_rules! strip { ({ $($t:tt)* }) => { $($t)* }; }\n"
                      "macro_rules! ty { ($t:ty) => { $t }; }\n"
                      "pub struct Wrap<const N: usize>;\n"
                      "pub fn argued() -> Wrap<{\n#[test]\nfn in_argument() {}\n1\n}> {\n    Wrap\n}\n"
                      "const UNSAFE: () = unsafe {\n    #[test]\n    fn in_unsafe_const() {}\n};\n"
                      "const CALLED: u8 = {\n    wrap! {\n        #[test]\n        fn in_call_in_const() {}\n    }\n    0\n};\n"
                      "static LAZY: std::sync::LazyLock<u8> = std::sync::LazyLock::new(|| {\n    #[test]\n"
                      "    fn in_closure() {}\n    1\n});\n"
                      "pub enum Kind {\n    One = {\n        #[test]\n        fn in_discriminant() {}\n        1\n    },\n}\n"
                      "pub struct Sized {\n    pub held: [u8; {\n        #[test]\n        fn in_length() {}\n        1\n    }],\n}\n"
                      "const ROUND: u8 = ({\n    #[test]\n    fn in_parentheses() {}\n    1\n});\n"
                      "pub fn typed() -> ty! { u8 } {\n    #[test]\n    fn behind_type_macro() {}\n    1\n}\n"
                      "const NEGATED: bool = !{\n    #[test]\n    fn in_negated() {}\n    false\n};\n"
                      "const CHOSEN: u8 = if !{\n    #[test]\n    fn in_condition() {}\n    false\n} {\n    1\n} else {\n    2\n};\n"
                      "mod inline {\n    const HELD: () = unsafe {\n        #[test]\n        fn in_block() {}\n    };\n"
                      "    #[test]\n    fn t() {}\n}\n"
                      "strip!(\n    {\n        #[test]\n        fn in_round_call() {}\n    }\n);\n"
                      "strip![\n    {\n        #[test]\n        fn in_square_call() {}\n    }\n];\n"
                      "wrap ! {\n    #[test]\n    fn in_spaced_call() {}\n}\n"
                      "r#wrap! {\n    #[test]\n    fn in_raw_call() {}\n}\n"
                      "macro_rules! r#made {\n    () => {\n        #[test]\n        fn from_raw_arm() {}\n    };\n}\nr#made!();\n"
                      "mod\u200emarked {\n    #[test]\n    fn in_marked() {}\n}\n"
                      "#[cfg(test)] mod lined {\n    #[test]\n    fn in_lined() {}\n}\n"
                      "macro_rules! block { ($($t:tt)*) => { { $($t)* 1 } }; }\n"
                      "macro_rules! kind { ($($t:tt)*) => { u8 }; }\n"
                      "pub(crate) use {block, wrap};\n"
                      "const ROUND_CALL: u8 = (block! {\n    #[test]\n    fn in_call_in_parentheses() {}\n});\n"
                      "const SET_CALL: u8 = block! {\n    #[test]\n    fn in_call_behind_equals() {}\n};\n"
                      "const SET_ROUND: u8 = block!(\n    #[test]\n    fn in_round_call_behind_equals() {}\n);\n"
                      "const SET_SQUARE: u8 = block![\n    #[test]\n    fn in_square_call_behind_equals() {}\n];\n"
                      "const SUM_CALL: u8 = 1 + block! {\n    #[test]\n    fn in_call_behind_operator() {}\n};\n"
                      "const PATH_CALL: u8 = crate::block! {\n    #[test]\n    fn in_path_call_behind_equals() {}\n};\n"
                      "pub fn sized_by(_: [u8; block! {\n    #[test]\n    fn in_call_in_length() {}\n}]) {}\n"
                      "pub static KIND: kind! {\n    #[test]\n    fn in_type_call() {}\n} = 1;\n"
                      "pub type Alias = kind! {\n    #[test]\n    fn in_alias_call() {}\n};\n"
                      "pub fn kinded() -> kind! {\n    #[test]\n    fn in_returned_call() {}\n} {\n    1\n}\n"
                      "crate::wrap! {\n    #[test]\n    fn in_path_call() {}\n}\n"
                      "#[cfg(test)]\nwrap! {\n    #[test]\n    fn in_attributed_call() {}\n}\n"
                      "mod first {\n    wrap! {\n        #[test]\n        fn in_first_call() {}\n    }\n}\n"
                      "mod r#mod {\n    macro_rules! inner { ($($t:tt)*) => { $($t)* }; }\n    pub(crate) use inner;\n}\n"
                      "r#mod::inner! {\n    #[test]\n    fn in_raw_path_call() {}\n}\n"
                      "wrap! {\n    const NESTED: u8 = block! {\n        #[test]\n        fn in_call_in_input() {}\n    };\n}\n"
                      "macro_rules! r#type { ($($t:tt)*) => { $($t)* }; }\n"
                      "r#type! {\n    #[test]\n    fn in_raw_keyword_call() {}\n}\n"
                      "#[test]\nfn control() {}\n"})
        absent = "fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn {!r}".format
        # rustc 1.99.0 lists fourteen tests of this crate and none of the eleven that stand in a brace group which is
        # no block of a `mod` item and no input of a macro call: a const argument of a header, the block of a
        # `const` behind `unsafe`, a macro call's block inside the block of a `const`, a closure's block in the
        # call that a `static` is set to, the block of a discriminant and of an array length, a block in
        # parentheses, the body of a fn behind a braced type macro in its return type, a block that a `!`
        # negates behind an `=` and behind the keyword `if`, and the block of a `const` inside a module.
        for name in ("in_argument", "in_unsafe_const", "in_call_in_const", "in_closure", "in_discriminant", "in_length",
                     "in_parentheses", "behind_type_macro", "in_negated", "in_condition", "inline::in_block"):
            with self.subTest(local=name):
                self.assertEqual(gap("lib.rs", name), absent(name))
        # It lists none of the ten in the input of a macro call that stands where no item stands, since such a
        # call gives an expression or a type, which holds an item only inside a block: a call inside the
        # parentheses that a `const` is set to, a call in braces, in parentheses and in square brackets behind
        # the `=` of a `const`, behind an operator there and under a path, a call that is the length of an
        # array in a parameter list, and a call that is the type of a `static`, of an alias and of a fn's
        # return.
        for name in ("in_call_in_parentheses", "in_call_behind_equals", "in_round_call_behind_equals",
                     "in_square_call_behind_equals", "in_call_behind_operator", "in_path_call_behind_equals", "in_call_in_length", "in_type_call",
                     "in_alias_call", "in_returned_call"):
            with self.subTest(placed=name):
                self.assertEqual(gap("lib.rs", name), absent(name))
        # It lists a test at the top of the file and of a module, and one in a brace group of the input of a
        # macro call that stands where an item stands: inside the call's parentheses and square brackets,
        # behind blank between the macro's name and its `!`, behind a macro's name as a raw identifier, of a
        # keyword as well, behind a path to the macro, with a raw identifier in it as well, behind an attribute
        # of the call and at the opening of a module's block, and in the arm of a `macro_rules!` that takes
        # the name it defines as a raw identifier.
        for name in ("control", "inline::t", "in_round_call", "in_square_call", "in_spaced_call", "in_raw_call",
                     "from_raw_arm", "in_raw_keyword_call", "in_path_call", "in_attributed_call",
                     "first::in_first_call", "in_raw_path_call"):
            with self.subTest(listed=name):
                self.assertIsNone(gap("lib.rs", name))
        # The walk expands no macro. Inside the input of a call that stands where an item stands it reads a
        # second call for the macro's grouping, also where a `const` there is set to it: rustc lists no
        # `in_call_in_input`, and the walk credits it.
        self.assertIsNone(gap("lib.rs", "in_call_in_input"))
        # The other two that it lists are `marked::in_marked` and `lined::in_lined`. The walk reads no `mod`
        # item at a header with a mark of direction between its words or behind an attribute on its line, so
        # it holds neither under its module's name, and the block is no module's to it: the test is none of
        # the scope around, where rustc lists no test of that name.
        for name in ("in_marked", "marked::in_marked", "in_lined", "lined::in_lined"):
            with self.subTest(unread=name):
                self.assertEqual(gap("lib.rs", name), absent(name))
        # rustc 1.99.0 refuses a crate with `#[test]` on a fn of an `impl` or of a `trait`, so it lists no test
        # of one: the block of either is no module's.
        for block, name in (("pub struct Held;\nimpl Held {", "in_impl"), ("pub trait Shape {", "in_trait")):
            with self.subTest(refused=name):
                gap, _ = self.walked({"lib.rs": f"{block}\n    #[test]\n    fn {name}() {{}}\n}}\n#[test]\nfn control() {{}}\n"})
                self.assertEqual(gap("lib.rs", name), absent(name))
                self.assertIsNone(gap("lib.rs", "control"))

    def test_the_attribute_test_makes_a_fn_a_test_under_its_raw_identifier_and_with_blank_beside_it(self):
        gap, _ = self.walked({
            "lib.rs": "#[r#test]\nfn raw() {}\n#[ test]\nfn led() {}\n#[test ]\nfn trailed() {}\n"
                      "#[\n    test\n]\nfn broken() {}\n"
                      "#[cfg_attr(not(test), doc([test]))]\nfn noted() {}\n#[cfg(test)]\nfn helper() {}\n"
                      "#[test]\nfn plain() {\n    noted();\n    helper()\n}\n"})
        # rustc 1.99.0 lists `raw`, `led`, `trailed`, `broken` and `plain` of this crate: it reads `r#test` as
        # the attribute `test`, and blank or a line's end inside the bracket parts tokens and nothing else.
        for name in ("raw", "led", "trailed", "broken", "plain"):
            with self.subTest(test=name):
                self.assertIsNone(gap("lib.rs", name))
        # The word inside the bracket of another attribute, alone in a bracket of its own or in parentheses,
        # makes no test.
        for name in ("noted", "helper"):
            with self.subTest(other=name):
                self.assertEqual(gap("lib.rs", name), f"fix.regression 'crates/demo/src/lib.rs' declares no #[test] fn {name!r}")

    def test_a_test_under_conditions_that_no_build_meets_together_is_no_regression(self):
        test, not_a = "#[test]\nfn t() {}\n", '#[cfg(not(feature = "a"))]\n#[test]\nfn t() {}\n'
        gap, _ = self.walked({
            "lib.rs": '#[cfg(feature = "a")]\nmod x;\n#[cfg(feature = "a")]\n#[path = "one.rs"]\nmod twin;\n'
                      '#[cfg(not(feature = "a"))]\n#[path = "two.rs"]\nmod twin;\n'
                      '#[cfg(feature = "a")]\nmod wrapped;\n#[cfg(feature = "a")]\nmod blocked;\n'
                      '#[cfg(feature = "a")]\nmod opened;\n#[cfg(target_arch = "x86_64")]\nmod arch;\n'
                      '#[cfg(feature = "a")]\nmod met;\n#[cfg(all(test, not(loom)))]\nmod both;\n'
                      '#[cfg(target_has_atomic = "8")]\nmod atomic;\n#[cfg_attr(feature = "a", cfg(any()))]\nmod under;\n'
                      '#[cfg(not(true))]\nmod never;\n'
                      '#[cfg(target_endian = "little")]\nmod endian;\n#[cfg(target_os = "linux")]\nmod os;\n'
                      '#[cfg(target_pointer_width = "64")]\nmod width;\n'
                      f'#[cfg(all({", ".join(f"o{at}" for at in range(17))}))]\nmod wide;\n'
                      '#[cfg(all(test)]\nmod torn;\nmod behind;\n',
            "x.rs": not_a, "one.rs": not_a, "two.rs": not_a,
            "wrapped.rs": '#[cfg(all(test, not(feature = "a")))]\n' + test,
            "blocked.rs": '#[cfg(not(feature = "a"))]\nmod y {\n    #[test]\n    fn t() {}\n}\n',
            "opened.rs": '#![cfg(not(feature = "a"))]\n' + test,
            "arch.rs": '#[cfg(target_arch = "aarch64")]\n' + test,
            "endian.rs": '#[cfg(target_endian = "big")]\n' + test, "os.rs": '#[cfg(target_os = "macos")]\n' + test,
            "width.rs": '#[cfg(target_pointer_width = "32")]\n' + test,
            "met.rs": '#[cfg(feature = "b")]\n' + test, "both.rs": "#[cfg(test)]\n" + test,
            "atomic.rs": '#[cfg(target_has_atomic = "64")]\n' + test,
            **{name: test for name in ("under.rs", "torn.rs", "never.rs", "wide.rs", "behind.rs")}})
        # A test counts where some build meets every `cfg` on one way to it. The conditions that no build meets
        # together: an item and the test negate each other, by the word, inside `all`, on a block between them
        # and as the file's inner attribute, the test stands under the condition of the other of two items of
        # its module's name, two values of each key that holds one, and the negation of `true`, which holds in
        # every build.
        for path, name in (("x.rs", "x::t"), ("one.rs", "twin::t"), ("wrapped.rs", "wrapped::t"),
                           ("blocked.rs", "blocked::y::t"), ("opened.rs", "opened::t"), ("arch.rs", "arch::t"),
                           ("endian.rs", "endian::t"), ("os.rs", "os::t"), ("width.rs", "width::t"),
                           ("never.rs", "never::t")):
            with self.subTest(unmet=name):
                self.assertIn(f"fix.regression test {name!r} stands under conditions that no build meets together: cfg(",
                              gap(path, name) or "credited")
        # Conditions that a build meets: the test under its own item's condition, two features, a condition that
        # the item's implies, and two values of a key that holds several. A `cfg` inside a `cfg_attr` holds only
        # where the predicate of the `cfg_attr` does, so a build without the feature meets it. A condition that
        # does not parse is refused by its text.
        for path, name in (("two.rs", "twin::t"), ("met.rs", "met::t"), ("both.rs", "both::t"), ("atomic.rs", "atomic::t"),
                           ("under.rs", "under::t")):
            with self.subTest(met=name):
                self.assertIsNone(gap(path, name))
        with self.subTest(refused="torn::t"):
            self.assertEqual(gap("torn.rs", "torn::t") or "credited", "fix.regression test 'torn::t' stands under "
                             "conditions that cannot be weighed: cfg(all(test) does not parse")
        # The parenthesis that the predicate of `torn` leaves open holds each item behind it in the file, and an
        # item inside a group that is no module is none of its scope, so the walk follows no `mod` item there.
        # rustc refuses the file for that delimiter.
        with self.subTest(refused="behind::t"):
            self.assertEqual(gap("behind.rs", "behind::t"),
                             "fix.regression 'crates/demo/src/behind.rs' declares no #[test] fn 'behind::t'")
        # Seventeen options on one way are more than the walk weighs together, and the test is refused for it.
        with self.subTest(refused="wide::t"):
            self.assertEqual(gap("wide.rs", "wide::t") or "credited", "fix.regression test 'wide::t' stands under "
                             "conditions that cannot be weighed: 17 options and key-value pairs stand in the "
                             "conditions, more than 16")

    def test_a_condition_is_the_predicate_of_a_cfg_attribute_of_the_code_whole_and_as_written(self):
        test, not_a = "#[test]\nfn t() {}\n", '#[cfg(not(feature = "a"))]\n#[test]\nfn t() {}\n'
        gap, _ = self.walked({
            "lib.rs": '#[doc = "] #[cfg(any())]"]\nmod noted;\nmod opened;\n#[cfg(feature = "p)")]\nmod paren;\n'
                      '#[cfg(feature = "s  s")]\nmod blanks;\n#[doc = "(("]\n#[cfg(feature = "a")]\nmod after;\n'
                      '#[cfg(feature = "]")]\nmod bracket;\n'
                      '#[cfg]\nmod bare;\n',
            "noted.rs": '#[should_panic(expected = "#[cfg(false)]")]\n#[test]\nfn t() {\n    panic!("#[cfg(false)]")\n}\n',
            "opened.rs": '#![doc = "#![cfg(any())]"]\n' + test, "paren.rs": '#[cfg(not(feature = "a"))]\n' + test,
            "blanks.rs": '#[cfg(not(feature = "s s"))]\n' + test, "after.rs": not_a, "bare.rs": test,
            "bracket.rs": test})
        # rustc compiles each of these in some build: the words of a `cfg` in a string of another attribute, outer
        # or inner and behind a bracket of that string, are no condition, a parenthesis or a bracket in a value
        # ends no predicate, and two values that differ in their blanks are two values.
        for name in ("noted::t", "opened::t", "paren::t", "bracket::t", "blanks::t"):
            with self.subTest(met=name):
                self.assertIsNone(gap(f"{name[:-3]}.rs", name))
        # A `cfg` behind an attribute that holds a string is read as any other.
        self.assertEqual(gap("after.rs", "after::t"), "fix.regression test 'after::t' stands under conditions that no "
                         'build meets together: cfg(feature = "a"), cfg(not(feature = "a"))')
        # rustc refuses a `cfg` that holds no predicate between parentheses, so no build compiles what it stands on.
        self.assertEqual(gap("bare.rs", "bare::t") or "credited", "fix.regression test 'bare::t' stands under conditions "
                         "that cannot be weighed: cfg() does not parse")

    def test_a_predicate_is_read_token_by_token_as_rustc_reads_it(self):
        test, not_a = "#[test]\nfn t() {}\n", '#[cfg(not(feature = "a"))]\n#[test]\nfn t() {}\n'
        refused = {"unknown": r'feature = "\q"', "wide": r'feature = "\xff"', "long": r'feature = "\u{0000061}"',
                   "half": r'feature = "\u{d800}"', "blank": "_", "bytes": 'feature = b"a"', "ident": "feature = a",
                   "pair": "not(a, b)"}
        gap, _ = self.walked({
            "lib.rs": '#[cfg(feature = "a\\"b")]\nmod quoted;\n#[cfg(feature = r"a(")]\nmod raw;\n'
                      '#[cfg(not(r#true))]\nmod named;\n#[cfg(\u00e9t\u00e9)]\nmod accent;\n'
                      '#[cfg(target_os = "linux")]\nmod twice;\n#[cfg(all)]\nmod word;\n#[cfg(test,)]\nmod comma;\n'
                      '#[cfg(feature = "a")]\nmod escaped;\n#[cfg(feature = r"a")]\nmod spelled;\n'
                      '#[cfg(r#loom)]\nmod rawname;\n#[cfg(feature = "li\\\n    ne")]\nmod broken;\n'
                      '#[cfg(feature = "\\n\\r\\t\\0\\\\")]\nmod letters;\n#[cfg(caf\u00e9)]\nmod composed;\n'
                      '#[cfg(cafe\u0301)]\nmod marked;\n#[cfg(feature = "li\\\n    \u00a0ne")]\nmod spaced;\n'
                      + "".join(f"#[cfg({predicate})]\nmod {name};\n" for name, predicate in refused.items()),
            "raw.rs": '#[cfg(feature = r#"a("#)]\n' + test, "twice.rs": '#[cfg(target_os = "\\x6cinux")]\n' + test,
            "escaped.rs": '#[cfg(not(feature = "\\u{6_1}"))]\n' + test, "spelled.rs": not_a,
            "rawname.rs": "#[cfg(not(loom))]\n" + test, "broken.rs": '#[cfg(not(feature = "line"))]\n' + test,
            "letters.rs": '#[cfg(not(feature = "\\x0a\\x0d\\x09\\x00\\x5c"))]\n' + test,
            "composed.rs": "#[cfg(not(cafe\u0301))]\n" + test,
            "spaced.rs": '#[cfg(not(feature = "li\u00a0ne"))]\n' + test,
            **{f"{name}.rs": test for name in ("quoted", "named", "accent", "marked", "word", "comma", *refused)}})
        # rustc compiles each of these in some build: a value with an escaped quote, a raw string, with marks and
        # without, the negation of the option `r#true`, which is no constant, a name that opens outside ASCII, a
        # name that holds a combining mark, one value of `target_os` written with and without an escape, the
        # option `all`, and a comma that ends the predicate.
        for name in ("quoted::t", "raw::t", "named::t", "accent::t", "marked::t", "twice::t", "word::t", "comma::t"):
            with self.subTest(met=name):
                self.assertIsNone(gap(f"{name[:-3]}.rs", name))
        # No build meets a pair or an option and the negation of the same in another spelling: by its code point,
        # as a raw string, as a raw identifier, across a line's end behind a backslash, by its letter, and a name
        # in its other normal form. A backslash at a line's end takes the ASCII blank behind it and leaves a
        # no-break space in the value.
        for name in ("escaped::t", "spelled::t", "rawname::t", "broken::t", "letters::t", "composed::t", "spaced::t"):
            with self.subTest(unmet=name):
                self.assertIn(f"fix.regression test {name!r} stands under conditions that no build meets together: cfg(",
                              gap(f"{name[:-3]}.rs", name) or "credited")
        # rustc refuses each of these, and so no build compiles what stands under it: an escape it does not know,
        # a byte above 0x7f, a code point of seven digits, half of a surrogate pair, `_` as a name, a byte string
        # and a name as a value, and two predicates in one `not`.
        for name, predicate in refused.items():
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 f"under conditions that cannot be weighed: cfg({predicate}) does not parse")

    def test_the_raw_identifier_of_cfg_names_the_attribute_as_the_word_does(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": '#[r#cfg(feature = "a")]\nmod named;\nmod inner;\n#[r#cfg(any())]\ninclude!("off.rs");\nmod own;\n',
            "named.rs": '#[cfg(not(feature = "a"))]\n' + test, "inner.rs": "#![r#cfg(any())]\n" + test,
            "off.rs": "mod x;\n", "x.rs": test,
            "own.rs": "#[r#cfg(any())]\n" + test + "#[r#cfg(test)]\n#[test]\nfn kept() {}\n"})
        # rustc 1.99.0 reads `r#cfg` as the attribute `cfg` and lists `own::kept` alone of this crate, with the
        # feature and without it. A predicate under that spelling is a condition on the way, whole.
        with self.subTest(unmet="named"):
            self.assertEqual(gap("named.rs", "named::t") or "credited", "fix.regression test 'named::t' stands under "
                             'conditions that no build meets together: cfg(feature = "a"), cfg(not(feature = "a"))')
        self.assertIsNone(gap("own.rs", "own::kept"))
        # An item, an `include!` call and a scope under that spelling of `cfg(any())` are compiled by no build,
        # so each declares nothing: the test below the attribute, the module of the included file, and the test
        # of the file that opens with the inner attribute.
        for name in ("own", "x", "inner"):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t"),
                                 f"fix.regression 'crates/demo/src/{name}.rs' declares no #[test] fn '{name}::t'")

    def test_a_raw_string_between_more_than_255_marks_is_no_value_of_a_predicate(self):
        test, marks = "#[test]\nfn t() {}\n", "#" * 256
        gap, _ = self.walked({
            "lib.rs": f'#[cfg(feature = r{marks}"a"{marks})]\nmod long;\n'
                      f'#[cfg(feature = r{marks[1:]}"a"{marks[1:]})]\nmod most;\nmod behind;\n',
            "long.rs": test, "most.rs": '#[cfg(not(feature = "a"))]\n' + test,
            "behind.rs": f'#[cfg(any())]\n#[cfg(feature = r{marks}"a"{marks})]\n' + test + test})
        # rustc 1.99.0 refuses a raw string between 256 `#` as a fault of its lexer, so it compiles neither the
        # file that holds one above `mod long;` nor the one that holds it behind `#[cfg(any())]`, and the
        # predicate is one that does not parse.
        for name in ("long", "behind"):
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 f'under conditions that cannot be weighed: cfg(feature = r{marks}"a"{marks}) does not parse')
        # Between 255 `#` the raw string is a value, the one that a plain string spells, as rustc reads it.
        self.assertEqual(gap("most.rs", "most::t") or "credited", "fix.regression test 'most::t' stands under conditions "
                         f'that no build meets together: cfg(feature = r{marks[1:]}"a"{marks[1:]}), cfg(not(feature = "a"))')

    def test_a_test_inside_a_block_that_is_no_module_stands_under_the_conditions_ahead_of_the_block(self):
        def wrapped(name, opened="{", closed="}"):
            return f"wrap!{' ' * (opened == '{')}{opened}\n    #[test]\n    fn {name}() {{}}\n{closed}\n"

        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap {\n    ($($body:tt)*) => { $($body)* };\n}\n"
                      "macro_rules! pick {\n    ($skip:tt { $($body:tt)* }) => { $($body)* };\n}\n"
                      '#[cfg(feature = "a")]\n' + wrapped("gated") + "#[cfg(any())]\n" + wrapped("never")
                      + "#[cfg(any())]\n" + wrapped("paren", "(", ");") + "#[cfg(any())]\n" + wrapped("bracket", "[", "];")
                      + "# [cfg(any())]\n" + wrapped("spaced")
                      + '#[cfg(feature = "a")]\nwrap! {\n    #[cfg(not(feature = "a"))]\n    #[test]\n    fn clash() {}\n}\n'
                        '#[cfg(feature = "a")]\nwrap! {\n    wrap! {\n        #[cfg(not(feature = "a"))]\n        #[test]\n'
                        "        fn outer() {}\n    }\n}\n"
                      + "#[cfg(any())]\nuse std::fmt;\n" + wrapped("after_use") + "#[cfg(any())]\nmod gone {}\n"
                      + wrapped("after_block") + "pick!([cfg(any())] {\n    #[test]\n    fn plain() {}\n});\n"
                        "pick!((#[cfg(any())]) {\n    #[test]\n    fn deep() {}\n});\nmod below;\n"
                        "wrap! {\n    #[cfg(any())]\n    wrap! {\n        #[test]\n        fn inner() {}\n    }\n}\n"
                        '#[cfg(feature = "a")]\nmod inline {\n    #[cfg(not(feature = "a"))]\n    wrap! {\n        #[test]\n'
                        "        fn t() {}\n    }\n}\n"
                        '#[cfg(feature = "a")]\nmod first {\n    mod second {\n        #[cfg(not(feature = "a"))]\n'
                        "        wrap! {\n            #[test]\n            fn t() {}\n        }\n    }\n}\n"
                        '#[cfg(feature = "a")]\nwrap! {\n    #[cfg(not(feature = "a"))]\n    wrap! {\n        #[test]\n'
                        "        fn twice() {}\n    }\n}\n",
            "below.rs": "#[cfg(any())]\n" + wrapped("t")})
        # rustc 1.99.0 lists `after_use`, `after_block`, `plain` and `deep` of this crate, and `gated` as well
        # with the feature `a`: it takes a macro call under a `cfg` that is false out of the build with the test
        # its block holds. A test stands under the conditions ahead of each block around it and its own.
        for name in ("gated", "after_use", "after_block", "plain", "deep"):
            with self.subTest(met=name):
                self.assertIsNone(gap("lib.rs", name))
        # No build compiles a test inside a block under `cfg(any())`: a block of braces, of parentheses and of
        # square brackets, one whose attribute holds a blank behind its `#`, the inner of two blocks, and one in
        # a module's file.
        for path, name in (("lib.rs", "never"), ("lib.rs", "paren"), ("lib.rs", "bracket"), ("lib.rs", "spaced"),
                           ("lib.rs", "inner"), ("below.rs", "below::t")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name) or "credited", f"fix.regression test {name!r} stands under conditions "
                                 "that no build meets together: cfg(any())")
        # No build meets the condition of a block and its negation on the test, next to it or one block deeper,
        # nor the condition of a block and its negation on the block inside it, the outer first, nor the
        # condition of an inline module and its negation on a block of that module or of a module inside it,
        # each read once.
        for name in ("clash", "outer", "twice", "inline::t", "first::second::t"):
            with self.subTest(unmet=name):
                self.assertEqual(gap("lib.rs", name) or "credited", f"fix.regression test {name!r} stands under conditions "
                                 'that no build meets together: cfg(feature = "a"), cfg(not(feature = "a"))')
        # The groups of a file that stand under a `cfg`, and no other: each with its span, to the code's end where
        # it does not close, and the predicates ahead of it. The bracket of an attribute between the `cfg` and
        # its group is none, and an attribute that does not close ends no reading.
        text = "wrap! {\n}\n#[cfg(a)]\n# [inline]\nwrap! {\n}\n#[cfg(b)]\nwrap! {\nwrap! (\n"
        second, third = text.index("{", 8), text.rindex("{")
        self.assertEqual(verify.gated_groups(text, text),
                         ((second, text.index("}", second) + 1, ("a",)), (third, len(text), ("b",))))
        self.assertEqual(verify.gated_groups("#[cfg(a", "#[cfg(a"), ())
        # An attribute whose bracket holds a bracket closes at the mark that closes its own, and one that holds
        # another attribute gives the predicate that holds it.
        for inside in ("any(a, [b])", "a, #[cfg(b)]"):
            text = f"#[cfg({inside})]\nwrap! {{\n}}\n"
            self.assertEqual(verify.gated_groups(text, text), ((text.index("{"), len(text) - 1, (inside,)),))
        # A closing mark that opens nothing ends no reading: rustc refuses such a file, and the conditions of the
        # block behind the mark are read as without it.
        stray = ")\n#[cfg(any())]\nwrap! {\n#[test]\nfn t() {}\n}\n"
        self.assertEqual(verify.block_conditions(stray, stray, (0, len(stray)), stray.index("#[test]")), ["any()"])

    def group_readings(self, text):
        """Return the answer of `gated_groups` for the code `text`, read past its cache, the readings it took
        and the calls of `attribute_conditions` on the way: one for each bracket read for its predicates, where
        no bracket holds a `cfg_attr`. A reading is one match that a compiled pattern of the script gave on the
        way, or one search or match of such a pattern that gave none, so the count depends on the text alone
        and on no clock."""
        readings = [0]

        def counted(pattern):
            def once(method):
                def call(*arguments):
                    readings[0] += 1
                    return method(*arguments)
                return call

            def each(*arguments):
                for found in pattern.finditer(*arguments):
                    readings[0] += 1
                    yield found

            return types.SimpleNamespace(finditer=each, search=once(pattern.search), match=once(pattern.match),
                                         fullmatch=once(pattern.fullmatch))

        patterns = {name: counted(value) for name, value in vars(verify).items() if isinstance(value, re.Pattern)}
        pairs = {mark: patterns[name] for mark, pattern in verify.PAIRS.items()
                 for name in patterns if getattr(verify, name) is pattern}
        with mock.patch.multiple(verify, PAIRS=pairs, **patterns), \
                mock.patch.object(verify, "attribute_conditions", wraps=verify.attribute_conditions) as brackets:
            return verify.gated_groups.__wrapped__(text, text), readings[0], brackets.call_count

    def test_the_groups_under_attributes_are_read_in_readings_that_grow_with_the_marks_of_the_code(self):
        def stacked(attributes, pairs):
            return "#[cfg(a)]\n" * attributes + "wrap! {\n" + "{}\n" * pairs + "}\n"

        # Each text holds 1,000 attributes, and its entries are stated by offset: a line `#[cfg(a)] {` is twelve
        # characters with its brace at the tenth, `#[cfg(a)] (` the same with its parenthesis, `{ )` four with
        # the parenthesis at the second, and `}` two.
        count = 1000
        over = stacked(count, 10000)
        nested = "#[cfg(a)] {\n" * count + "}\n" * count
        crossing = "#[cfg(a)] (\n" * count + "{ )\n" * count + "}\n" * count
        cases = {
            # One group of 10,000 pairs under 1,000 attributes: one entry for each attribute, all of the one
            # group. The group is closed once, and the brackets between an attribute and the group are passed
            # once, by the first attribute.
            "stacked": (over, tuple((over.index("{"), len(over) - 1, ("a",)) for _ in range(count))),
            # 1,000 groups, each inside the one before: the outermost first, each through its own closing
            # brace. The second opens inside what the scan of the first has read, so its scan records the
            # closing of each group inside it.
            "nested": (nested, tuple((12 * depth + 10, 12 * count + 2 * (count - 1 - depth) + 1, ("a",))
                                     for depth in range(count))),
            # The same groups with no closing brace: each runs to the code's end, which the scan of the second
            # records for every brace that stands open there.
            "open": (nested[:12 * count], tuple((12 * depth + 10, 12 * count, ("a",)) for depth in range(count))),
            # Groups of two kinds that cross, which rustc refuses and the reader takes as it takes a stray
            # mark: the parenthesis of each attribute closes inside a deeper brace, so each attribute but the
            # first also gives the brace behind that closing, the innermost first. A scan that reaches a brace
            # closed before passes over its group.
            "crossing": (crossing, tuple(entry for depth in range(count) for entry in (
                (12 * depth + 10, 12 * count + 4 * (count - 1 - depth) + 3, ("a",)),
                (12 * count + 4 * (count - depth), 16 * count + 2 * (depth - 1) + 1, ("a",)))[:1 + (depth > 0)])),
        }
        for name, (text, entries) in cases.items():
            with self.subTest(shape=name):
                groups, readings, _ = self.group_readings(text)
                self.assertEqual(groups, entries)
                # The count is of this reading, which takes one match at the least for each attribute, and it
                # stays under three readings for each mark of the text. A reader that closes a group once for
                # each attribute ahead of it, or once more for each group around it, takes hundreds of
                # readings for each mark of these texts.
                self.assertGreaterEqual(readings, count)
                self.assertLessEqual(readings, 3 * len(re.findall(r"[;(){}\[\]]", text)))

    def test_the_predicate_of_an_attribute_is_read_inside_its_bracket_or_where_a_group_stands_behind_it(self):
        cases = {
            # A bracket that does not close runs to the code's end, and so does each of 1,000 of them: no group
            # stands behind any, so none gives an entry whatever its predicate, and no predicate is read. One
            # scan closes the first, and one more records the code's end for each of the others.
            "open": ("#[cfg(a\n" * 1000, 0),
            # 1,000 attributes, each inside the bracket of the one before, and a `)` behind each bracket: the
            # innermost bracket holds no other and is read, and no other is, since no group stands behind it.
            "inside": ("#[cfg(" * 1000 + ")]\n" * 1000, 1),
            # A bracket that holds no other is read whatever stands behind it: the reading stays inside the
            # bracket, and no two such brackets share a character.
            "ended": ("#[cfg(a)]\nuse x;\n" * 1000, 1000),
            # An attribute under another name gives no condition, so neither its bracket is read for one nor
            # what stands behind it.
            "unnamed": ("#[inline]\nfn f() {}\n" * 1000, 0),
        }
        for name, (text, read) in cases.items():
            with self.subTest(shape=name):
                groups, readings, predicates = self.group_readings(text)
                self.assertEqual(groups, ())
                self.assertEqual(predicates, read)
                self.assertLessEqual(readings, 3 * len(re.findall(r"[;(){}\[\]]", text)))
        # An attribute with a group behind it is read once, also where the group stands behind other
        # attributes and where its bracket holds a bracket.
        text = "#[cfg(a)]\n#[inline]\n#[cfg(any(b, [c]))]\nwrap! {\n}\n"
        group = (text.index("{"), len(text) - 1)
        groups, _, predicates = self.group_readings(text)
        self.assertEqual(groups, ((*group, ("a",)), (*group, ("any(b, [c])",))))
        self.assertEqual(predicates, 2)

    def test_an_attribute_gives_a_condition_only_under_a_name_that_condition_name_reads(self):
        named = {"cfg(a)": "cfg", " cfg (a)": "cfg", "r#cfg(a)": "cfg", "cfg": "cfg", "cfg(": "cfg",
                 "cfg_attr(a, cfg(b))": "cfg_attr", " r#cfg_attr(a, cfg(b))": "cfg_attr", "cfg_attr(a)": "cfg_attr",
                 "cfg_attr(a, inline)": "cfg_attr", "inline": None, "test": None, "cfgs(a)": None, "cfg_attrs(a, cfg(b))": None,
                 "allow(cfg(a))": None, "derive(cfg)": None, 'doc = "      "': None, "": None}
        for inside, name in named.items():
            with self.subTest(attribute=inside):
                text = f"#[{inside}]\nwrap! {{\n}}\n"
                conditions = verify.attribute_conditions(text, text, 2, 2 + len(inside))
                self.assertEqual(verify.condition_name(text, 2, 2 + len(inside)), name)
                # An attribute under another name gives no condition, and one that gives a condition gives it
                # to the group behind it: `gated_groups` asks the name before it reads a predicate.
                self.assertTrue(name or not conditions)
                self.assertEqual(verify.gated_groups.__wrapped__(text, text),
                                 ((text.index("{"), len(text) - 1, tuple(conditions)),) if conditions else ())
                # Both take the name from the one function: where it reads none, the attribute gives no
                # condition and its group no entry. A name that only one of the two reads fails here.
                with mock.patch.object(verify, "condition_name", return_value=None):
                    self.assertEqual(verify.attribute_conditions(text, text, 2, 2 + len(inside)), [])
                    self.assertEqual(verify.gated_groups.__wrapped__(text, text), ())

    def test_a_mod_item_inside_a_group_that_is_no_module_stands_under_the_conditions_ahead_of_the_group(self):
        def wrapped(item, opened="(", closed=");"):
            return f"wrap!{' ' * (opened == '{')}{opened}\n    {item}\n{closed}\n"

        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap {\n    ($($body:tt)*) => { $($body)* };\n}\n"
                      "#[cfg(any())]\n" + wrapped("mod never {\n        #[test]\n        fn t() {}\n    }")
                      + "#[cfg(any())]\n" + wrapped("mod gone;") + "#[cfg(any())]\n" + wrapped("mod square;", "[", "];")
                      + "#[cfg_attr(test, cfg(any()))]\n" + wrapped("mod yielded;")
                      + '#[cfg(feature = "a")]\n' + wrapped("mod gated;")
                      + '#[cfg(feature = "a")]\n' + wrapped('#[cfg(not(feature = "a"))]\n    mod clash;')
                      + '#[cfg(feature = "a")]\n' + wrapped('wrap!(\n        #[cfg(not(feature = "a"))]\n        mod outer;\n    );')
                      + wrapped("mod plain;") + "#[cfg(any())]\nuse std::fmt;\n" + wrapped("mod after_use;")
                      + "mod inline {\n    #[cfg(any())]\n    wrap!(\n        mod deep {\n            #[test]\n"
                        "            fn t() {}\n        }\n    );\n}\n"
                        '#[cfg(feature = "a")]\nmod first {\n    #[cfg(not(feature = "a"))]\n    wrap!(\n'
                        "        mod second {\n            #[test]\n            fn t() {}\n        }\n    );\n}\n"
                      + "#[cfg(any())]\n" + wrapped('include!("more.rs");', "{", "}")
                      + "#[cfg( false )]\n" + wrapped('include!("less.rs");', "(", ");")
                      + wrapped('#[cfg(any ( ))]\n    wrap! {\n        include!("inner.rs");\n    }', "{", "}")
                      + '#[cfg(feature = "a")]\n' + wrapped('include!("some.rs");', "{", "}")
                      + wrapped('include!("kept.rs");', "{", "}"),
            "more.rs": "mod included;\n", "less.rs": "mod excluded;\n", "inner.rs": "mod nested;\n",
            "some.rs": "mod chosen;\n", "kept.rs": "mod held;\n",
            **{f"{name}.rs": test for name in ("gone", "square", "yielded", "gated", "clash", "outer", "plain", "after_use",
                                              "included", "excluded", "nested", "chosen", "held")}})
        # rustc 1.99.0 lists `plain::t`, `after_use::t` and `held::t` of this crate, and `gated::t` and
        # `chosen::t` as well with the feature `a`: it takes a macro call under a `cfg` that is false out of the
        # build with the `mod` item that its group holds. A `mod` item in the parentheses or the square brackets
        # of a macro call that stands where an item stands is one of its scope, so it stands under the
        # conditions ahead of each group around it and its own.
        for name in ("gated", "plain", "after_use", "chosen", "held"):
            with self.subTest(met=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))
        # No build compiles a module inside a group under `cfg(any())`: an inline module and a module's file
        # in a group of parentheses, a file in a group of square brackets, and an inline module in a group of
        # an inline module.
        for path, name in (("lib.rs", "never::t"), ("gone.rs", "gone::t"), ("square.rs", "square::t"),
                           ("lib.rs", "inline::deep::t")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name) or "credited", f"fix.regression test {name!r} stands under conditions "
                                 "that no build meets together: cfg(any())")
        # Nor one inside a group under a `cfg` that a `cfg_attr` yields in every test build.
        with self.subTest(unbuilt="yielded::t"):
            self.assertEqual(gap("yielded.rs", "yielded::t") or "credited", "fix.regression test 'yielded::t' stands under "
                             "conditions that no build meets together: cfg(not(all(test, not(any()))))")
        # No build meets the condition of a group and its negation on the `mod` item, next to it or one group
        # deeper, nor the condition of an inline module and its negation on a group of that module, each read
        # once and the outer first.
        for path, name in (("clash.rs", "clash::t"), ("outer.rs", "outer::t"), ("lib.rs", "first::second::t")):
            with self.subTest(unmet=name):
                self.assertEqual(gap(path, name) or "credited", f"fix.regression test {name!r} stands under conditions "
                                 'that no build meets together: cfg(feature = "a"), cfg(not(feature = "a"))')
        # An `include!` call inside a group under `cfg(any())` or `cfg(false)` is expanded in no build, as one
        # with such an attribute above it: in a group of braces, of parentheses, and in the inner of two
        # groups, the predicate with blanks around it and inside it too. The module that its file declares is
        # then no module of the crate.
        for name in ("included", "excluded", "nested"):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited",
                                 f"fix.regression 'crates/demo/src/{name}.rs' declares no #[test] fn '{name}::t'")

    def test_a_comma_behind_the_predicate_that_no_build_meets_leaves_it_that_predicate(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap {\n    ($($body:tt)*) => { $($body)* };\n}\n"
                      '#[cfg(false,)]\nwrap! {\n    include!("more.rs");\n}\n#[cfg(any(),)]\ninclude!("call.rs");\n'
                      '#[r#cfg( any ( ) , )]\ninclude!("spaced.rs");\n#[cfg(any() ,)]\nmod item;\nmod head;\n'
                      "#[cfg(false, )]\n#[test]\nfn own() {}\nmod plain;\n",
            "more.rs": "mod grouped;\n", "call.rs": "mod called;\n", "spaced.rs": "mod apart;\n",
            "head.rs": "#![cfg(false ,)]\n" + test,
            **{f"{name}.rs": test for name in ("grouped", "called", "apart", "item", "plain")}})
        # rustc 1.99.0 lists `plain::t` alone of this crate: a comma may end the list of a `cfg`, so
        # `cfg(any(),)` and `cfg(false,)` are the predicates that no build meets, with blanks around the comma
        # too. The walk reads each spelling as the attribute without the comma: ahead of a group around an
        # `include!` call, on the call, on a `mod` item, at a file's head and on a test.
        self.assertIsNone(gap("plain.rs", "plain::t"))
        for path, name in (("grouped.rs", "grouped::t"), ("called.rs", "called::t"), ("apart.rs", "apart::t"),
                           ("item.rs", "item::t"), ("head.rs", "head::t"), ("lib.rs", "own")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name) or "credited",
                                 f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")

    def test_the_raw_identifier_of_any_names_the_predicate_that_no_build_meets(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap {\n    ($($body:tt)*) => { $($body)* };\n}\n"
                      '#[cfg(r#any())]\ninclude!("off.rs");\n#[cfg(r#any())]\nwrap! {\n    include!("more.rs");\n}\n'
                      "#[cfg(r#any(),)]\nmod item;\nmod head;\n#[cfg(not(r#false))]\nmod option;\n",
            "off.rs": "mod called;\n", "more.rs": "mod grouped;\n", "head.rs": "#![cfg(r#any ( ))]\n" + test,
            **{f"{name}.rs": test for name in ("called", "grouped", "item", "option")}})
        # rustc 1.99.0 lists `option::t` alone of this crate: it reads `r#any()` as `any()`, the predicate that
        # no build meets, on an `include!` call, ahead of a group around one, on a `mod` item and at a file's
        # head. `r#false` is no constant: it names an option, which a build may leave unset.
        self.assertIsNone(gap("option.rs", "option::t"))
        for name in ("called", "grouped", "item", "head"):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited",
                                 f"fix.regression 'crates/demo/src/{name}.rs' declares no #[test] fn '{name}::t'")

    def test_the_raw_identifier_of_false_names_an_option_that_a_build_may_set(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap {\n    ($($body:tt)*) => { $($body)* };\n}\n"
                      '#[cfg(r#false)]\ninclude!("on.rs");\n#[cfg(r#false)]\nwrap! {\n    include!("more.rs");\n}\n'
                      "#[cfg(r#false,)]\nmod item;\nmod head;\n",
            "on.rs": "mod called;\n", "more.rs": "mod grouped;\n", "head.rs": "#![cfg(r#false)]\n" + test,
            **{f"{name}.rs": test for name in ("called", "grouped", "item")}})
        # rustc 1.99.0 lists the four tests of this crate in a build with `--cfg r#false` and none without:
        # `r#false` names an option and is no spelling of `false`, the predicate that no build meets.
        for name in ("called", "grouped", "item", "head"):
            with self.subTest(built=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))

    def test_the_raw_identifiers_of_all_any_and_not_are_the_combinators_inside_a_predicate(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap {\n    ($($body:tt)*) => { $($body)* };\n}\n"
                      '#[cfg(r#any())]\n#[path = "old.rs"]\nmod x;\nmod x;\n#[cfg(r#any())]\n#[test]\nfn own() {}\n'
                      "#[cfg(r#any())]\nwrap! {\n    mod inner;\n    #[test]\n    fn grouped() {}\n}\n"
                      "#[cfg(not(r#any()))]\nmod kept;\n#[cfg(all(r#any(), unix))]\nmod part;\n"
                      "#[cfg(r#not(r#any()))]\nmod rawnot;\n#[cfg(r#all())]\nmod rawall;\n"
                      "#[cfg(r#all(r#not(r#any())))]\nmod rawboth;\n#[cfg(any(r#all()))]\nmod inany;\n"
                      "#[cfg(r#not ( r#any ( ) , ) )]\nmod spaced;\n#[cfg(not(r#all))]\nmod unset;\n"
                      "#[cfg(r#any())]\nwrap!(\n    mod paren;\n);\n",
            "old.rs": test,
            **{f"{name}.rs": test for name in ("x", "inner", "kept", "part", "rawnot", "rawall", "rawboth", "inany",
                                                "spaced", "unset", "paren")}})
        # rustc 1.99.0 lists eight tests of this crate: `x::t`, of the item beside the one under `cfg(r#any())`,
        # and the `t` of `kept`, `rawnot`, `rawall`, `rawboth`, `inany`, `spaced` and `unset`. It reads `r#all`,
        # `r#any` and `r#not` ahead of a parenthesis as the combinators, blanks and the closing comma included,
        # and `r#all` with no parenthesis behind it as an option, which a build may leave unset.
        for name in ("x", "kept", "rawnot", "rawall", "rawboth", "inany", "spaced", "unset"):
            with self.subTest(built=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))
        # It lists no test under `cfg(r#any())`: the walk reads the item's own predicate, a test's and a
        # group's as it reads `cfg(any())` there, and a predicate that holds `r#any()` as one that holds `any()`.
        # The walk follows no `mod` item inside a group of braces, so `inner` is no module to it whatever
        # stands ahead of the group; the item in the group of parentheses is the one that the group's
        # predicate reaches.
        for path, name in (("old.rs", "x::t"), ("lib.rs", "own"), ("inner.rs", "inner::t")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name) or "credited",
                                 f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")
        for path, name, unmet in (("lib.rs", "grouped", "r#any()"), ("paren.rs", "paren::t", "r#any()"),
                                  ("part.rs", "part::t", "all(r#any(), unix)")):
            with self.subTest(unmet=name):
                self.assertEqual(gap(path, name) or "credited", f"fix.regression test {name!r} stands under conditions "
                                 f"that no build meets together: cfg({unmet})")
        self.assertEqual(verify.cfg_formula("r#not ( r#all ( r#any ( ) , ) , )"), verify.cfg_formula("not(all(any()))"))
        self.assertEqual(verify.cfg_formula("r#any"), ("is", "any", None))
        for torn in ("r#not()", "r#not(unix, test)", "r#all("):
            with self.subTest(torn=torn), self.assertRaises(verify.Unparsed):
                verify.cfg_formula(torn)

    def test_a_cfg_that_a_cfg_attr_yields_is_the_condition_that_its_predicate_fails_or_the_cfg_holds(self):
        def gated(name, attribute):
            return f"#[{attribute}]\n#[test]\nfn {name}() {{}}\n"

        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": gated("under_test", "cfg_attr(test, cfg(any()))")
                      + gated("nested", "cfg_attr(test, cfg_attr(all(), cfg(any())))")
                      + gated("raw_attr", "r#cfg_attr(test, cfg(any()))") + gated("raw_inner", "cfg_attr(test, r#cfg(any()))")
                      + gated("listed", "cfg_attr(any(test, a), cfg(any()))") + gated("comma", "cfg_attr(test, cfg(any()),)")
                      + gated("two", 'cfg_attr(test, allow(unused), cfg(feature = "a"), cfg(not(feature = "a")))')
                      + gated("either", "cfg_attr(a, cfg(not(a)))") + gated("bracketed", "cfg_attr(a, foo[x, cfg(any())])")
                      + gated("braced", "cfg_attr(a, foo{x, cfg(any())})") + gated("words", "cfg_attr(a, foo(x, cfg(any())))")
                      + gated("longer", "cfg_attr(a, cfg_attrs(b, cfg(any())))") + gated("pair", "cfg_attr(a, cfg(b, c))")
                      + gated("blanks", "cfg_attr (test, cfg (any()) ) ")
                      + "#[cfg_attr(test, cfg(any()))]\nmod gone;\nmod inner;\n",
            "gone.rs": test, "inner.rs": "#![cfg_attr(test, cfg(any()))]\n" + test})
        # rustc 1.99.0 lists `either`, `bracketed`, `braced`, `words`, `longer` and `pair` of this crate without the
        # option `a`: a `cfg_attr` whose predicate holds stands for the attributes of its list, so a `cfg` among them
        # is the condition that the predicate fails or the `cfg` holds, written `not(all(P, not(Q)))`. No test
        # build meets it where the predicate is `test` and the `cfg` is `any()`: on a test, through a second
        # `cfg_attr`, under the raw identifier of either name, behind a predicate that holds a comma, ahead of a
        # comma that ends the list, with blanks around each list, on a `mod` item and as the inner attribute of
        # a file.
        unmet = {"under_test": "test", "raw_attr": "test", "raw_inner": "test", "comma": "test", "blanks": "test",
                 "gone::t": "test", "inner::t": "test", "listed": "any(test, a)"}
        for name, predicate in unmet.items():
            with self.subTest(unmet=name):
                self.assertEqual(gap(f"{name[:-3]}.rs" if "::" in name else "lib.rs", name) or "credited",
                                 f"fix.regression test {name!r} stands under conditions that no build meets "
                                 f"together: cfg(not(all({predicate}, not(any()))))")
        with self.subTest(unmet="nested"):
            self.assertEqual(gap("lib.rs", "nested") or "credited", "fix.regression test 'nested' stands under conditions "
                             "that no build meets together: cfg(not(all(test, not(not(all(all(), not(any())))))))")
        # Each `cfg` of the list is a condition, behind another attribute of the list too.
        with self.subTest(unmet="two"):
            self.assertEqual(gap("lib.rs", "two") or "credited", "fix.regression test 'two' stands under conditions that "
                             'no build meets together: cfg(not(all(test, not(feature = "a")))), '
                             'cfg(not(all(test, not(not(feature = "a")))))')
        # A build without the option meets the condition. The words of a `cfg` inside another attribute of the
        # list, behind a comma in its square brackets, its braces or its parentheses, are none, and neither are
        # those inside an attribute whose name opens with `cfg_attr`.
        for name in ("either", "bracketed", "braced", "words", "longer"):
            with self.subTest(met=name):
                self.assertIsNone(gap("lib.rs", name))
        # The `cfg` of a list holds one predicate, as a `cfg` of its own does. rustc reads the predicate only in
        # a build that holds `a`, where it refuses it, and the walk refuses the ID by its own reader.
        with self.subTest(refused="pair"):
            self.assertEqual(gap("lib.rs", "pair") or "credited", "fix.regression test 'pair' stands under conditions "
                             "that cannot be weighed: cfg(not(all(a, not(b, c)))) does not parse")
        # rustc refuses a `cfg_attr` whose list stands between other marks than parentheses, and it gives the
        # empty text, which no parser reads, as a `cfg` without parentheses does.
        square = "#[cfg_attr[test, cfg(any())]]"
        self.assertEqual(verify.cfg_predicates(square, square, [(1, len(square))]), [""])

    def test_a_cfg_attr_that_rustc_refuses_for_its_predicate_or_for_a_list_without_a_comma_refuses_the_id(self):
        def gated(name, attribute):
            return f"#[{attribute}]\n#[test]\nfn {name}() {{}}\n"

        test = "#[test]\nfn t() {}\n"
        bare = {"alone": "cfg_attr(test)", "empty": "cfg_attr()", "never": "cfg_attr(any())", "raw": "r#cfg_attr(test)",
                "blank": "cfg_attr(, inline)"}
        torn = {"two": "not(a, b)", "keyword": "fn", "words": "a b", "valued": "feature = 1"}
        inner = {"inner_alone": ("cfg_attr(test, cfg_attr(test))", "not(all(test, not()))"),
                 "inner_two": ("cfg_attr(test, cfg_attr(not(a, b), inline))", "not(all(test, not(not(a, b))))"),
                 "behind": ("cfg_attr(any(), cfg_attr(test))", "not(all(any(), not()))")}
        met = {"plain": "cfg_attr(a, inline)", "ended": "cfg_attr(test,)", "ended_never": "cfg_attr(any(),)",
               "listed": "cfg_attr(any(a, b), inline)", "both": "cfg_attr(a, inline, cfg(not(a)))"}
        deep = "not(" * (verify.CFG_DEPTH + 1) + "a" + ")" * (verify.CFG_DEPTH + 1)
        gap, _ = self.walked({
            "lib.rs": "".join(gated(name, attribute) for name, attribute in bare.items())
                      + "".join(gated(name, f"cfg_attr({predicate}, inline)") for name, predicate in torn.items())
                      + "".join(gated(name, attribute) for name, (attribute, _) in inner.items())
                      + "".join(gated(name, attribute) for name, attribute in met.items())
                      + gated("deep", f"cfg_attr({deep}, inline)")
                      + "#[cfg_attr(test)]\nmod gone;\nmod opened;\n#[cfg_attr(not(a, b), inline)]\nmod named;\n",
            "gone.rs": test, "opened.rs": "#![cfg_attr(test)]\n" + test, "named.rs": test})
        # rustc 1.99.0 refuses a crate that holds one of these on an item it compiles, with the option `a` and
        # without: a `cfg_attr` reads a predicate, a comma and then its attributes, so one with no comma behind
        # its predicate is malformed, whether the predicate holds or not, and so is one with nothing ahead of
        # the comma. Each gives the empty text, which no parser reads, as a `cfg_attr` without a list does: on a
        # test, under the raw identifier, on a `mod` item and as the inner attribute of a file.
        for name in (*bare, "gone::t", "opened::t"):
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name[:-3]}.rs" if "::" in name else "lib.rs", name) or "credited",
                                 f"fix.regression test {name!r} stands under conditions that cannot be weighed: "
                                 "cfg() does not parse")
        # rustc evaluates the predicate of a `cfg_attr` whatever its list holds, so one that does not parse
        # refuses the crate also where the list yields no `cfg`. The walk reads it as the one condition then.
        for name, predicate in {**torn, "named::t": "not(a, b)"}.items():
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name[:-3]}.rs" if "::" in name else "lib.rs", name) or "credited",
                                 f"fix.regression test {name!r} stands under conditions that cannot be weighed: "
                                 f"cfg({predicate}) does not parse")
        # A `cfg_attr` of a list is read the same way. rustc reads it only where the predicate ahead of it
        # holds, so it compiles `behind`, and the walk refuses that ID by its own reader.
        for name, (_, predicate) in inner.items():
            with self.subTest(refused=name):
                self.assertEqual(gap("lib.rs", name) or "credited", f"fix.regression test {name!r} stands under "
                                 f"conditions that cannot be weighed: cfg({predicate}) does not parse")
        # rustc lists each of these without the option `a`: a predicate that parses ahead of a list that yields
        # no `cfg` is no condition, a comma may end the list behind the predicate, and a predicate that parses
        # ahead of a `cfg` stands in the condition the `cfg` yields and in no second one.
        for name in met:
            with self.subTest(met=name):
                self.assertIsNone(gap("lib.rs", name))
        # rustc lists `deep` as well. The walk refuses a predicate that nests deeper than its bound by its text,
        # ahead of a list that yields no `cfg` as on a `cfg` of its own.
        with self.subTest(refused="deep"):
            self.assertEqual(gap("lib.rs", "deep") or "credited", "fix.regression test 'deep' stands under conditions "
                             f"that cannot be weighed: cfg({deep}) nests deeper than {verify.CFG_DEPTH} parentheses")
        for attribute, predicates in (("cfg_attr(a, inline)", []), ("cfg_attr(a, inline, cfg(b))", ["not(all(a, not(b)))"]),
                                      ("cfg_attr(a)", [""]), ("cfg_attr(a b, inline)", ["a b"])):
            with self.subTest(read=attribute):
                self.assertEqual(verify.cfg_predicates(f"#[{attribute}]", f"#[{attribute}]", [(1, len(attribute) + 3)]),
                                 predicates)

    def test_a_cfg_attr_inside_more_than_the_bound_of_others_gives_the_empty_text(self):
        def nested(depth, inner="inline"):
            return "cfg_attr(a, " * depth + inner + ")" * depth

        def composed(depth, inner=""):
            return "not(all(a, not(" * depth + inner + ")))" * depth

        bound = verify.CFG_ATTR_DEPTH
        gap, _ = self.walked({
            "lib.rs": "".join(f"#[{attribute}]\n#[test]\nfn {name}() {{}}\n" for name, attribute in (
                ("full", nested(bound)), ("over", nested(bound + 1)), ("deep", nested(3000)),
                ("gone", nested(3000, "cfg(any())"))))})
        # rustc 1.99.0 lists each test of this crate without the option `a`, and all but `gone` with it: it
        # reads a test under 3000 `cfg_attr`, one in the next. The walk follows a `cfg_attr` of a list down to
        # the bound and reads the next one as the empty text, where its own recursion would end the program
        # instead, so the ID is refused by the text that the `cfg_attr` around it compose, which nests deeper
        # than the reader's parentheses.
        self.assertIsNone(gap("lib.rs", "full"))
        for name in ("over", "deep", "gone"):
            with self.subTest(refused=name):
                self.assertEqual(gap("lib.rs", name) or "credited", f"fix.regression test {name!r} stands under conditions "
                                 f"that cannot be weighed: cfg({composed(bound)}) nests deeper than {verify.CFG_DEPTH} "
                                 "parentheses")
        # A `cfg_attr` at the bound is read, and a `cfg` of its list is one below it.
        for attribute, predicates in ((nested(bound), []), (nested(bound, "cfg(b)"), [composed(bound, "b")]),
                                      (nested(bound + 1), [composed(bound)]), (nested(bound + 1, "cfg(b)"), [composed(bound)])):
            with self.subTest(read=attribute):
                self.assertEqual(verify.cfg_predicates(f"#[{attribute}]", f"#[{attribute}]", [(1, len(attribute) + 3)]),
                                 predicates)

    def test_a_test_fn_counts_only_under_conditions_that_a_test_build_meets(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "#[cfg(not(test))]\nmod sober;\nmod plain;\n#[cfg(test)]\nmod tests;\n"
                      f'#[cfg(all(test, {", ".join(f"not(o{at})" for at in range(16))}))]\nmod full;\n',
            "sober.rs": test, "plain.rs": "#[cfg(not(test))]\n" + test, "tests.rs": "#[cfg(any(test, loom))]\n" + test,
            "full.rs": test})
        # rustc keeps a `#[test]` fn only in a build that holds `test`, so one whose way or whose own attribute
        # negates that option is compiled by no build, and cargo prints no such ID.
        for name in ("sober::t", "plain::t"):
            with self.subTest(unmet=name):
                self.assertEqual(gap(f"{name[:-3]}.rs", name) or "credited", f"fix.regression test {name!r} stands under "
                                 "conditions that no build meets together: cfg(not(test))")
        self.assertIsNone(gap("tests.rs", "tests::t"))
        # `test` is given and none of the names the walk chooses among, so sixteen others beside it are weighed.
        self.assertIsNone(gap("full.rs", "full::t"))

    def test_a_way_from_each_root_of_the_target_is_weighed(self):
        test, not_a = "#[test]\nfn t() {}\n", '#[cfg(not(feature = "a"))]\n#[test]\nfn t() {}\n'
        gap, _ = self.walked({
            "lib.rs": '#[cfg(feature = "a")]\nmod common;\n#[path = "one.rs"]\nmod twin;\n'
                      '#[cfg(feature = "a")]\nmod alone;\n',
            "main.rs": 'mod common;\n#[path = "two.rs"]\nmod twin;\n#[cfg(feature = "a")]\nmod alone;\n',
            "common.rs": not_a, "alone.rs": not_a, "one.rs": test, "two.rs": test})
        # Cargo builds the library and the binary each with its harness. The binary declares `common` under no
        # condition, so its build compiles the test that the library's item rules out, and it names by `twin`
        # another file than the library does: cargo prints each ID for the target that leads to it.
        self.assertIsNone(gap("common.rs", "common::t"))
        self.assertIsNone(gap("one.rs", "twin::t"))
        self.assertIsNone(gap("two.rs", "twin::t"))
        # A test that each root rules out stays refused, by the conditions of the first way to it.
        self.assertEqual(gap("alone.rs", "alone::t"), "fix.regression test 'alone::t' stands under conditions that no "
                         'build meets together: cfg(feature = "a"), cfg(not(feature = "a"))')

    def test_a_keyword_names_no_option(self):
        test = "#[test]\nfn t() {}\n"
        refused = {"strict": "not(fn)", "path": "not(crate)", "own": "not(self)", "above": "not(super)",
                   "typed": "not(Self)", "kept": "not(abstract)", "tried": "not(try)", "made": "not(gen)",
                   "keyed": 'not(fn = "a")', "rawpath": "not(r#crate)", "rawown": "not(r#self)",
                   "rawabove": "not(r#super)", "rawtyped": "not(r#Self)", "rawblank": "not(r#_)"}
        met = {"weak": "not(union)", "soft": "not(default)", "rules": "not(macro_rules)", "rawfn": "not(r#fn)",
               "rawtry": "not(r#try)"}
        gap, _ = self.walked({
            "lib.rs": "".join(f"#[cfg({predicate})]\nmod {name};\n" for name, predicate in {**refused, **met}.items()),
            **{f"{name}.rs": test for name in (*refused, *met)}})
        # rustc 1.99.0 refuses each of these in edition 2024, the workspace's, and so no build compiles what
        # stands under it: a keyword and a reserved word as an option and as a key, a word of a path, and a raw
        # identifier of a word that takes none.
        for name, predicate in refused.items():
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 f"under conditions that cannot be weighed: cfg({predicate}) does not parse")
        # It compiles each of these in some build: a word that is a keyword only in its place, and the raw
        # identifier of a keyword.
        for name in met:
            with self.subTest(met=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))

    def test_a_source_is_read_without_its_byte_order_mark(self):
        test, mark = "#[test]\nfn t() {}\n", "\ufeff"
        gap, _ = self.walked({
            "lib.rs": mark + "#[cfg(not(test))]\nmod gated;\nmod opened;\nmod own;\nmod script;\nmod kept;\nmod first;\n"
                      "mod run;\n",
            "gated.rs": test, "opened.rs": mark + "#![cfg(not(test))]\n" + test,
            "own.rs": mark + "#[cfg(not(test))]\n" + test,
            "script.rs": mark + "#!/usr/bin/env run\n#![cfg(not(test))]\n" + test,
            "kept.rs": mark + "#![cfg(test)]\n" + test, "first.rs": mark + test,
            "run.rs": mark + "#!/usr/bin/env run\n#![cfg(test)]\n" + test})
        # rustc drops a byte-order mark at a file's first character ahead of its lexer, so an attribute behind it
        # is the file's first: on the first item of a root, as the inner attribute of a file, on a file's first
        # test, and behind a shebang that follows the mark. rustc 1.99.0 compiles no test of these.
        for name in ("gated::t", "opened::t", "own::t", "script::t"):
            with self.subTest(unmet=name):
                self.assertEqual(gap(f"{name[:-3]}.rs", name) or "credited", f"fix.regression test {name!r} stands under "
                                 "conditions that no build meets together: cfg(not(test))")
        # It compiles each of these: the mark hides neither a condition that holds nor the `#[test]` behind it.
        for name in ("kept::t", "first::t", "run::t"):
            with self.subTest(met=name):
                self.assertIsNone(gap(f"{name[:-3]}.rs", name))

    def test_a_source_is_read_with_a_line_feed_for_each_pair_of_a_carriage_return_and_a_line_feed(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": '#[cfg(feature = "a\r\nb")]\nmod pair;\n#[cfg(feature = r"a\r\nb")]\nmod raw;\n'
                      '#[cfg(feature = "a\\r\\nb")]\nmod letters;\n#[cfg(feature = "a\\\r\n  b")]\nmod broken;\n'
                      '#[cfg(not(feature = "a\rb"))]\nmod bare;\n#[cfg(not(feature = r"a\rb"))]\nmod rawbare;\n'
                      "#[cfg(any())]\r\nmod never;\r\nmod lines;\r\n",
            "pair.rs": '#[cfg(not(feature = "a\\nb"))]\n' + test, "raw.rs": '#[cfg(not(feature = "a\\nb"))]\n' + test,
            "letters.rs": '#[cfg(not(feature = "a\\nb"))]\n' + test, "broken.rs": '#[cfg(not(feature = "ab"))]\n' + test,
            "lines.rs": "#[cfg(not(test))]\r\n#[test]\r\nfn t() {}\r\n#[test]\r\nfn u() {}\r\n",
            **{f"{name}.rs": test for name in ("bare", "rawbare", "never")}})
        # rustc reads a carriage return and the line feed behind it as one line feed ahead of its lexer, so a
        # value written across such a line's end, in a string and in a raw string, is the value with a line
        # feed, and a backslash ahead of the pair takes the blank behind it. rustc 1.99.0 compiles no test of these.
        for name in ("pair::t", "raw::t", "broken::t"):
            with self.subTest(unmet=name):
                self.assertIn(f"fix.regression test {name!r} stands under conditions that no build meets together: cfg(",
                              gap(f"{name[:-3]}.rs", name) or "credited")
        # The pair that two escapes name stays two characters, so the value differs from the one with a line feed.
        self.assertIsNone(gap("letters.rs", "letters::t"))
        # rustc refuses a carriage return that stands alone in a string and in a raw string.
        for name, predicate in (("bare", 'not(feature = "a\rb")'), ("rawbare", 'not(feature = r"a\rb")')):
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 f"under conditions that cannot be weighed: cfg({' '.join(predicate.split())}) does not parse")
        # A file whose lines end with the pair is read as one whose lines end with a line feed: an attribute line
        # is one, of an item that no build compiles, of a test under a condition and of a test.
        self.assertEqual(gap("never.rs", "never::t"), "fix.regression 'crates/demo/src/never.rs' declares no #[test] fn "
                         "'never::t'")
        self.assertEqual(gap("lines.rs", "lines::t"), "fix.regression test 'lines::t' stands under conditions that no "
                         "build meets together: cfg(not(test))")
        self.assertIsNone(gap("lines.rs", "lines::u"))

    def test_a_predicate_that_does_not_parse_refuses_the_test_beside_a_declaration_that_a_build_meets(self):
        torn, kept = "#[cfg(all(test)]\n#[test]\nfn t() {}\n", "#[cfg(test)]\n#[test]\nfn t() {}\n"
        ahead = "#[cfg(not(a, b))]\n#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": "mod sooner;\nmod later;\nmod wide;\nmod sound;\nmod closed;\n"
                      '#[cfg(not(a, b))]\n#[path = "two.rs"]\nmod first;\n#[cfg(test)]\n#[path = "two.rs"]\nmod first;\n'
                      '#[cfg(test)]\n#[path = "two.rs"]\nmod item;\n#[cfg(all(test)]\n#[path = "two.rs"]\nmod item;\n',
            "sooner.rs": torn + kept, "later.rs": kept + torn, "sound.rs": "#[cfg(not(test))]\n" + kept + kept,
            "closed.rs": ahead + kept,
            "wide.rs": f'#[cfg(all(unix, {", ".join(f"o{at}" for at in range(16))}))]\n' + kept
                       + "#[cfg(not(unix))]\n" + kept,
            "two.rs": kept})
        # rustc refuses a file that holds a predicate it cannot parse, so no build compiles a test of that file,
        # and a second declaration of the name that a build would meet does not make one: ahead of it, behind it,
        # and on another item of the module's name. The parenthesis that `all(test` leaves open holds every item
        # behind it, and an item inside a group that is no module is none of its scope, so `sooner` holds one
        # declaration of its test, and the `mod` item under that predicate is the last of its file, behind the
        # one that a build meets. `not(a, b)` closes each mark it opens and rustc refuses it where it weighs it
        # (E0805): under it the declaration that a build meets stands behind the refused one, a test in `closed`
        # and a `mod` item `first`, and the walk holds both declarations of each.
        for name, predicate in (("sooner", "all(test"), ("later", "all(test"), ("item", "all(test"),
                                ("closed", "not(a, b)"), ("first", "not(a, b)")):
            with self.subTest(refused=name):
                self.assertEqual(gap("two.rs" if name in ("item", "first") else f"{name}.rs", f"{name}::t") or "credited",
                                 f"fix.regression test '{name}::t' stands under conditions that cannot be weighed: "
                                 f"cfg({predicate}) does not parse")
        # Each refusal above but that of `sooner` stands beside a declaration that a build meets: the walk holds
        # two `mod` items of each name in the root, and two tests of the name in each file.
        text = verify.masked(root.read_text())
        for name in ("item", "first"):
            with self.subTest(declared=name):
                self.assertEqual(len(list(verify.direct_matches(text, (0, len(text)), "mod", name))), 2)
        for name, count in (("sooner", 1), ("later", 2), ("closed", 2)):
            with self.subTest(declared=name):
                text = verify.masked(root.with_name(f"{name}.rs").read_text())
                self.assertEqual(len(list(verify.direct_matches(text, (0, len(text)), "fn", "t"))), count)
        # A way that holds more names than the walk weighs is a bound of the walk and no fault of the file, so
        # the declaration that a build meets counts beside it, and so does one beside a declaration that no
        # build meets.
        self.assertIsNone(gap("wide.rs", "wide::t"))
        self.assertIsNone(gap("sound.rs", "sound::t"))

    def test_a_predicate_that_does_not_parse_refuses_the_test_on_a_declaration_that_no_build_compiles(self):
        torn, kept = "#[cfg(all(test)]\n#[test]\nfn t() {}\n", "#[cfg(test)]\n#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "mod hidden;\nmod never;\nmod lone;\nmod off;\n",
            "hidden.rs": "#[cfg(any())]\n" + torn + kept, "never.rs": kept + "#[cfg(false)]\n" + torn,
            "lone.rs": "#[cfg(any())]\n" + torn, "off.rs": "#[cfg(any())]\n" + kept + kept})
        # The walk refuses an ID where a predicate on a declaration of the test fails its own reader, also on a
        # declaration under `#[cfg(any())]` or `#[cfg(false)]`: ahead of a declaration that a build meets, behind
        # it, and alone. rustc refuses these files as well, since the delimiter of `all(test` is a fault of its
        # lexer, which it refuses wherever it stands.
        for name in ("hidden", "never", "lone"):
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 "under conditions that cannot be weighed: cfg(all(test) does not parse")
        # A declaration that no build compiles and whose predicates parse is none, and the one beside it counts.
        self.assertIsNone(gap("off.rs", "off::t"))

    def test_a_predicate_that_does_not_parse_refuses_the_test_on_a_module_item_that_no_build_compiles(self):
        test, torn = "#[test]\nfn t() {}\n", "#[cfg(all(test)]\n"
        gap, _ = self.walked({
            "lib.rs": "mod outer;\n#[cfg(any())]\nmod off;\nmod off;\n"
                      "mod block {\n    #[test]\n    fn t() {}\n}\n#[cfg(false)]\n" + torn + "mod block {\n}\n"
                      "mod behind;\n",
            "main.rs": "mod x;\n#[cfg(any())]\n" + torn + "mod x;\n",
            "outer.rs": "mod inner;\n#[cfg(any())]\n" + torn + "mod inner;\n",
            **{name: test for name in ("x.rs", "outer/inner.rs", "off.rs", "behind.rs")}})
        # The walk refuses an ID where a predicate on a `mod` item of a name on the way fails its own reader,
        # also where the item stands under `#[cfg(any())]` or `#[cfg(false)]` beside one that a build compiles:
        # an item that names a file, an inline block, and an item of a module below the root. rustc refuses
        # these files as well, since the delimiter of `all(test` is a fault of its lexer, which it refuses
        # wherever it stands. Each such item is the last of its file, the binary's root, the library's and a
        # module's: the parenthesis that its predicate leaves open holds every item behind it, and an item
        # inside a group that is no module is none of its scope.
        for path, name in (("x.rs", "x::t"), ("lib.rs", "block::t"), ("outer/inner.rs", "outer::inner::t")):
            with self.subTest(refused=name):
                self.assertEqual(gap(path, name) or "credited", f"fix.regression test {name!r} stands under conditions "
                                 "that cannot be weighed: cfg(all(test) does not parse")
        # An item that no build compiles and whose predicates parse is none, and the one beside it counts.
        self.assertIsNone(gap("off.rs", "off::t"))
        # An item behind the block under the predicate stands behind that parenthesis, so the walk follows it
        # to no module.
        self.assertEqual(gap("behind.rs", "behind::t"),
                         "fix.regression 'crates/demo/src/behind.rs' declares no #[test] fn 'behind::t'")

    def test_a_predicate_that_the_walk_s_reader_refuses_behind_a_false_cfg_refuses_the_test_by_the_walk_s_own_rule(self):
        """The refusal stays though it is stricter than the compiler: it can refuse an ID that a build lists and
        can credit none that no build lists, and without it the reader would have to tell a fault of rustc's
        lexer, which rustc refuses wherever it stands, from a predicate that rustc leaves unread."""
        test, pair = "#[test]\nfn t() {}\n", "#[cfg(not(a, b))]\n"
        gap, _ = self.walked({
            "lib.rs": "#[cfg(any())]\n" + pair + "mod x;\nmod x;\nmod own;\n" + pair + "#[cfg(any())]\nmod ahead;\nmod ahead;\n",
            "own.rs": "#[cfg(false)]\n" + pair + test + test, **{name: test for name in ("x.rs", "ahead.rs")}})
        # `not(a, b)` has matched delimiters, so it is no fault of rustc's lexer, and rustc evaluates an item's
        # `cfg` attributes in source order and reads none behind the first false one: rustc 1.99.0 compiles
        # `x::t` and `own::t` of this crate without its two items `ahead` and lists them. The walk refuses each ID
        # all the same, since the predicate fails its own reader. That refusal is the walk's own rule, stricter
        # than the compiler, and this case pins it: on a `mod` item and on a declaration of the test.
        for name in ("x", "own"):
            with self.subTest(stricter=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 "under conditions that cannot be weighed: cfg(not(a, b)) does not parse")
        # With the predicate ahead of the false `cfg`, rustc evaluates it and refuses the file (E0805), as the
        # walk refuses the ID.
        self.assertEqual(gap("ahead.rs", "ahead::t") or "credited", "fix.regression test 'ahead::t' stands under "
                         "conditions that cannot be weighed: cfg(not(a, b)) does not parse")
        # A bound of the rule: it reads the items of the scope, and an item behind a mark that none closes is
        # none, as one inside any group that is no module. In each crate below the parenthesis that `all(test`
        # leaves open holds a second item `y`, so the walk takes no way through it and credits the test that the
        # item `y` ahead of the mark leads to, where the second item refused it: by its predicate under
        # `#[cfg(any())]`, by its predicate on an item that a build compiles, by the predicate on a test in its
        # block, and by a file it names that cannot be read. rustc 1.99.0 refuses each crate for the mark and
        # lists no test of it.
        mark = "#[cfg(all(test)]\nfn other() {}\n"
        for form, ahead, behind in (
                ("unbuilt", "mod y;\n", "#[cfg(any())]\n" + pair + "mod y;\n"), ("built", "mod y;\n", pair + "mod y;\n"),
                ("block", "mod y {\n" + test + "}\n", "mod y {\n" + pair + test + "}\n"),
                ("unread", "mod y;\n", '#[path = "gone.rs"]\nmod y;\n')):
            with self.subTest(behind=form):
                held, _ = self.walked({"lib.rs": ahead + mark + behind, "y.rs": test})
                self.assertIsNone(held("lib.rs" if form == "block" else "y.rs", "y::t"))

    def test_two_values_of_each_key_that_a_build_holds_one_value_of_are_met_by_no_build(self):
        test = "#[test]\nfn t() {}\n"
        one = {"vendor": ("target_vendor", "unknown", "apple"), "env": ("target_env", "gnu", "musl"),
               "abi": ("target_abi", "", "eabihf"), "unwinding": ("panic", "unwind", "abort")}
        several = {"family": ("target_family", "unix", "wasm"), "feature": ("target_feature", "neon", "aes")}
        gap, _ = self.walked({
            "lib.rs": "".join(f'#[cfg({key} = "{first}")]\nmod {name};\n' for name, (key, first, _) in {**one, **several}.items()),
            **{f"{name}.rs": f'#[cfg({key} = "{second}")]\n' + test for name, (key, _, second) in {**one, **several}.items()}})
        # A target gives one vendor, one environment and one ABI, and a build one panic strategy, and rustc 1.99.0
        # refuses a `--cfg` flag that sets a second value of each, so no build meets two values together.
        for name, (key, first, second) in one.items():
            with self.subTest(unmet=key):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 f'under conditions that no build meets together: cfg({key} = "{first}"), '
                                 f'cfg({key} = "{second}")')
        # A target may be of two families and hold several features, so two values of those keys are met.
        for name in several:
            with self.subTest(met=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))

    def test_a_predicate_that_nests_deeper_than_the_bound_is_refused_by_its_text(self):
        test = "#[test]\nfn t() {}\n"

        def nested(depth):
            return "not(" * depth + "loom" + ")" * depth

        bound = verify.CFG_DEPTH
        gap, _ = self.walked({
            "lib.rs": f"#[cfg({nested(bound)})]\nmod full;\n#[cfg({nested(bound + 1)})]\nmod over;\n"
                      f"#[cfg({nested(3000)})]\nmod deep;\n#[cfg(loom)]\nmod even;\n",
            "even.rs": f"#[cfg({nested(bound - 1)})]\n" + test, **{f"{name}.rs": test for name in ("full", "over", "deep")}})
        # rustc 1.99.0 compiles a test under 3000 operators, one in the next. The walk weighs a predicate down to
        # the bound and refuses a deeper one by its text, where its own recursion would end the program instead.
        self.assertIsNone(gap("full.rs", "full::t"))
        for name, depth in (("over", bound + 1), ("deep", 3000)):
            with self.subTest(refused=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t") or "credited", f"fix.regression test '{name}::t' stands "
                                 f"under conditions that cannot be weighed: cfg({nested(depth)}) nests deeper than "
                                 f"{bound} parentheses")
        # A predicate inside the bound is weighed whole: an odd count of `not` over the option negates it.
        self.assertEqual(gap("even.rs", "even::t"), "fix.regression test 'even::t' stands under conditions that no build "
                         f"meets together: cfg(loom), cfg({nested(bound - 1)})")

    def test_a_module_name_is_read_as_rustc_reads_an_identifier(self):
        test, marked = "#[test]\nfn t() {}\n", "cafe\u0301"
        gap, root = self.walked({
            "lib.rs": f'#[path = "marked.rs"]\nmod {marked};\nmod cafe;\n#[path = "over.rs"]\nmod \u00fcber;\n'
                      "mod r#type;\nmod r#match {\n    mod arm;\n}\n",
            **{name: test for name in ("marked.rs", "cafe.rs", "over.rs", "type.rs", "match/arm.rs", "r.rs")}})
        # A combining mark is a character of a name, so the item written with one declares the module of the
        # whole name and not the module of the letters ahead of the mark. rustc compares names in NFC, and so the
        # item written `e` and a mark is the module that the ID names with the one letter. Each such item names
        # its file by a value, since rustc loads no file by a name outside ASCII.
        self.assertIsNone(gap("marked.rs", "caf\u00e9::t"))
        self.assertIsNone(gap("cafe.rs", "cafe::t"))
        self.assertEqual(gap("cafe.rs", "caf\u00e9::t"),
                         "fix.regression 'crates/demo/src/cafe.rs' declares no #[test] fn 'caf\u00e9::t'")
        crate = root.parents[1]
        self.assertEqual(verify.module_walk(root, [marked], crate)[0].name, "marked.rs")
        self.assertEqual(verify.module_walk(root, ["\u00fcber"], crate)[0].name, "over.rs")
        # A raw identifier is the module of its word, in the file or the directory of that word. Cargo lists a
        # test below it with the mark, so the word alone names no module, and neither does the `r` ahead of the mark.
        self.assertEqual(verify.module_walk(root, ["r#type"], crate)[0].name, "type.rs")
        self.assertEqual(verify.module_walk(root, ["r#match", "arm"], crate)[0], (root.parent / "match/arm.rs").resolve())
        self.assertIsNone(verify.module_walk(root, ["type"], crate))
        self.assertIsNone(verify.module_walk(root, ["r"], crate))
        self.assertEqual(verify.module_names(verify.file_scope(root, crate, True), crate),
                         ["caf\u00e9", "cafe", "\u00fcber", "r#type", "r#match"])

    def test_a_mod_item_inside_a_block_that_is_no_module_of_its_scope_declares_no_module_there(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": 'fn held() {\n    #[path = "child.rs"]\n    mod child;\n    mod local {\n        mod deep;\n    }\n}\n'
                      "mod child {\n    #[test]\n    fn inline() {}\n}\n"
                      "macro_rules! unused {\n    () => {\n        mod ghost;\n    };\n}\n"
                      "const _: () = {\n    mod konst;\n};\n"
                      "mod outer {\n    mod inner {\n        mod leaf;\n    }\n    fn held() {\n        mod leaf;\n    }\n}\n"
                      "mod open {\n    mod last;\n",
            **{name: test for name in ("child.rs", "ghost.rs", "konst.rs", "local/deep.rs", "outer/inner/leaf.rs",
                                       "outer/leaf.rs", "open/last.rs")}})
        # A module that a fn body, a `macro_rules!` arm or a block expression holds is no module that a path from
        # the crate's root names, so the scope's own inline module of that name is the one the walk enters.
        self.assertIsNone(gap("lib.rs", "child::inline"))
        for path, name in (("child.rs", "child::t"), ("ghost.rs", "ghost::t"), ("konst.rs", "konst::t"),
                           ("local/deep.rs", "local::deep::t"), ("outer/leaf.rs", "outer::leaf::t")):
            with self.subTest(held=path):
                self.assertEqual(gap(path, name), f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")
        # An item in an inline module of the scope is an item of that module, and a block that no brace closes
        # runs to the code's end.
        self.assertIsNone(gap("outer/inner/leaf.rs", "outer::inner::leaf::t"))
        self.assertIsNone(gap("open/last.rs", "open::last::t"))
        crate = root.parents[1]
        self.assertEqual(verify.module_names(verify.file_scope(root, crate, True), crate), ["child", "outer", "open"])

    def test_a_mod_item_in_the_input_of_a_macro_call_that_stands_where_no_item_stands_declares_no_module_there(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": "macro_rules! block { ($($t:tt)*) => { { $($t)* 1 } }; }\n"
                      "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }\n"
                      "const ROUND: u8 = block!(\n    mod twin {\n        #[test]\n        fn local() {}\n    }\n"
                      "    #[path = \"named.rs\"]\n    mod named;\n);\n"
                      "const SQUARE: u8 = block![\n    #[cfg(any())]\n    #[cfg(not(a, b))]\n    mod torn {}\n"
                      "    mod square {\n        #[test]\n        fn t() {}\n    }\n];\n"
                      "mod twin {\n    #[test]\n    fn t() {}\n}\nmod torn {\n    #[test]\n    fn t() {}\n}\n"
                      "wrap!(\n    mod placed;\n);\nwrap![\n    mod bracketed;\n];\n",
            **{f"{name}.rs": test for name in ("named", "placed", "bracketed")}})
        # rustc 1.99.0 lists `twin::t`, `torn::t`, `placed::t` and `bracketed::t` of this crate. A macro call
        # that a `const` is set to gives an expression, so a `mod` item in its parentheses or its square
        # brackets is local to a block of that expression: the walk follows neither the inline module nor the
        # item that names its file there.
        for path, name in (("lib.rs", "twin::local"), ("lib.rs", "square::t"), ("named.rs", "named::t")):
            with self.subTest(local=name):
                self.assertEqual(gap(path, name), f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")
        crate = root.parents[1]
        scope = verify.file_scope(root, crate, True)
        with self.subTest(steps=("square", "named")):
            self.assertEqual([list(verify.module_steps(scope, name, crate)) for name in ("square", "named")], [[], []])
        # The scope's own inline module `twin` is the one the walk enters. The item `torn` under `cfg(any())`
        # in the square brackets is none of the scope either, so the predicate on it that does not parse
        # stands on no way to `torn::t` of the scope's own module.
        with self.subTest(own="twin::t"):
            self.assertIsNone(gap("lib.rs", "twin::t"))
        with self.subTest(torn="torn::t"):
            self.assertIsNone(gap("lib.rs", "torn::t"))
            self.assertEqual(verify.unparsed_conditions(scope, "torn", crate), [])
        # A call that stands where an item stands gives its items to the scope, in parentheses and in square
        # brackets, so the modules of the scope are those and its own.
        for name in ("placed", "bracketed"):
            with self.subTest(placed=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))
        with self.subTest(names="lib.rs"):
            self.assertEqual(verify.module_names(scope, crate), ["twin", "torn", "placed", "bracketed"])

    def test_a_scope_that_opens_with_an_inner_attribute_no_build_meets_declares_nothing(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": "mod off {\n    #![cfg(any())]\n    mod a;\n    mod b;\n    #[test]\n    fn t() {}\n}\n"
                      "mod gone;\n"
                      "mod late {\n    #![allow(dead_code)]\n    // a comment\n    #![ cfg ( false ) ]\n    mod a;\n}\n"
                      "mod on {\n    #![cfg(test)]\n    mod a;\n}\n"
                      "mod under {\n    #![cfg_attr(any(), cfg(any()))]\n    mod a;\n}\n"
                      "mod behind {\n    mod a;\n    const WORDS: &str = \"#![cfg(any())]\";\n}\n",
            "gone.rs": "//! A module that no build compiles.\n#![cfg(false)]\nmod b;\ninclude!(\"parts.rs\");\n" + test,
            "parts.rs": "mod c;\n",
            **{name: test for name in ("off/a.rs", "off/b.rs", "gone/b.rs", "gone/c.rs", "late/a.rs", "on/a.rs",
                                       "under/a.rs", "behind/a.rs")}})
        # `#![cfg(any())]` or `#![cfg(false)]` at the top of a block or of a file takes the whole module out of
        # every build: each item behind it, the first and the later ones, each test, and each item of a file
        # that it includes.
        for path, name in (("off/a.rs", "off::a::t"), ("off/b.rs", "off::b::t"), ("lib.rs", "off::t"),
                           ("gone.rs", "gone::t"), ("gone/b.rs", "gone::b::t"), ("gone/c.rs", "gone::c::t"),
                           ("late/a.rs", "late::a::t")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name), f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")
        # Another condition is not weighed, the words inside a `cfg_attr` are an attribute only where its
        # condition holds, and the words in a string behind an item are no attribute.
        for path, name in (("on/a.rs", "on::a::t"), ("under/a.rs", "under::a::t"), ("behind/a.rs", "behind::a::t")):
            with self.subTest(built=name):
                self.assertIsNone(gap(path, name))

    def test_an_inner_attribute_closes_behind_the_brackets_it_holds_however_deep_they_nest(self):
        test, deep = "#[test]\nfn t() {}\n", "#![cfg_attr(any(), doc([[[1]]]))]\n"
        gap, _ = self.walked({
            "lib.rs": f"mod deep {{\n    {deep}    #![cfg(any())]\n    #[test]\n    fn t() {{}}\n}}\n"
                      f"mod opened {{\n    {deep}    #![cfg(not(test))]\n    #[test]\n    fn t() {{}}\n}}\n"
                      f"mod kept {{\n    {deep}    #[test]\n    fn t() {{}}\n}}\nmod below;\n",
            "below.rs": deep + "#![cfg(any())]\n" + test})
        # rustc 1.99.0 lists `kept::t` of this crate alone: an inner attribute whose brackets nest four deep is
        # one attribute, and the inner attributes behind it open the scope as well, in a block and in a file.
        self.assertIsNone(gap("lib.rs", "kept::t"))
        for path, name in (("lib.rs", "deep::t"), ("below.rs", "below::t")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name), f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")
        self.assertEqual(gap("lib.rs", "opened::t"), "fix.regression test 'opened::t' stands under conditions that no "
                         "build meets together: cfg(not(test))")
        # A bracket that never closes is no attribute: rustc refuses such a file, and the reading ends there.
        self.assertEqual(list(verify.scope_opening("#![allow(a)]\n#![cfg(any()", (0, 25))), [(2, 12)])

    def test_a_shebang_line_is_passed_over_ahead_of_the_inner_attributes_of_a_file(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "mod run;\nmod first;\nmod spaced;\nmod plain;\n"
                      "mod held {#!/usr/bin/env run\n    #![cfg(false)]\n    mod a;\n}\n",
            "run.rs": "#!/usr/bin/env run\n#![cfg(false)]\nmod b;\n" + test,
            "first.rs": "#![cfg(false)]\n" + test,
            "spaced.rs": "#! [cfg(false)]\n" + test,
            "plain.rs": "#!/usr/bin/env run\n#![allow(dead_code)]\nmod b;\n" + test,
            **{name: test for name in ("run/b.rs", "plain/b.rs", "held/a.rs")}})
        # rustc passes over a file's first line where it opens with `#!` and no `[` follows: the inner attribute
        # behind it takes the module out of every build. Where a `[` follows, next to the `!` or behind blank,
        # the line is an inner attribute itself.
        for path, name in (("run.rs", "run::t"), ("run/b.rs", "run::b::t"), ("first.rs", "first::t"),
                           ("spaced.rs", "spaced::t")):
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(path, name), f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")
        # A shebang line takes no module out of a build, and it is a file's first line alone: the same words
        # behind the brace of a block are none, so the walk reads no inner attribute behind them.
        for path, name in (("plain.rs", "plain::t"), ("plain/b.rs", "plain::b::t"), ("held/a.rs", "held::a::t")):
            with self.subTest(built=name):
                self.assertIsNone(gap(path, name))

    def test_an_include_of_a_file_that_cannot_be_read_adds_no_item_and_takes_none(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": '#[cfg(feature = "made")]\ninclude!("made.rs");\ninclude!("open.rs");\nmod kept;\n'
                      'include!("parts.rs");\n',
            "open.rs": "/* never closed\nmod cut;\n",
            "parts.rs": "mod part;\n",
            **{name: test for name in ("kept.rs", "part.rs", "cut.rs")}})
        # rustc refuses a build that compiles an `include!` of a file it cannot read, so a tree that builds holds
        # such a call behind a condition. The file that the tree lacks and the one whose block comment never
        # closes add no item; the item beside them and the item of the file included behind them keep theirs.
        self.assertIsNone(gap("kept.rs", "kept::t"))
        self.assertIsNone(gap("part.rs", "part::t"))
        crate = root.parents[1]
        self.assertEqual(verify.module_names(verify.file_scope(root, crate, True), crate), ["kept", "part"])
        # A name that only such a file could declare is the name of no module.
        self.assertEqual(gap("cut.rs", "cut::t"), "fix.regression 'crates/demo/src/cut.rs' declares no #[test] fn 'cut::t'")
        # A file that a `mod` item names is still a source that the walk must read.
        (root.parent / "kept.rs").write_text("/* never closed\n" + test)
        verify.crate_source.cache_clear()
        verify.bounded_text.cache_clear()
        self.assertIn("opens a block comment that never closes", gap("kept.rs", "kept::t"))

    def test_an_include_under_a_condition_that_no_build_meets_adds_no_item(self):
        test = "#[test]\nfn t() {}\n"
        gap, root = self.walked({
            "lib.rs": '#[cfg(false)]\ninclude!("off.rs");\n'
                      '#[cfg( any ( ) )]\n#[allow(\n    unused\n)]\n\ninclude!("none.rs");\n'
                      '#[cfg(test)]\ninclude!("on.rs");\n#[cfg_attr(a, cfg(false))]\ninclude!("under.rs");\n'
                      '#[cfg(false)]\nmod gone;\ninclude!("after.rs");\n'
                      'const WORDS: &str = "#[cfg(false)]";\ninclude!("behind.rs");\ninclude!("outer.rs");\n',
            "off.rs": "mod x;\n", "none.rs": "mod y;\n", "on.rs": "mod z;\n", "under.rs": "mod u;\n",
            "after.rs": "mod a;\n", "behind.rs": "mod b;\n",
            "outer.rs": '#[cfg(any())]\ninclude!("inner.rs");\nmod o;\n', "inner.rs": "mod i;\n",
            **{f"{name}.rs": test for name in "xyzuabio"}})
        # rustc takes an `include!` call under `#[cfg(false)]` or `#[cfg(any())]` out of every build, as it
        # takes an item: the file adds no item to its scope, whether the attribute stands next to the call or
        # among its other attribute lines, in a crate's root or in a file that is included itself.
        for name in "xyi":
            with self.subTest(unbuilt=name):
                self.assertEqual(gap(f"{name}.rs", f"{name}::t"),
                                 f"fix.regression 'crates/demo/src/{name}.rs' declares no #[test] fn '{name}::t'")
        # A call under a condition that a test build meets is followed, as one under `cfg(test)` and one under
        # the words of `cfg(false)` inside a `cfg_attr`, which are an attribute only where its condition
        # holds; the attribute of the item ahead of a call is not the call's, and the words in a
        # string ahead of a call are no attribute.
        for name in "zuabo":
            with self.subTest(built=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))
        crate = root.parents[1]
        self.assertEqual(verify.module_names(verify.file_scope(root, crate, True), crate), ["z", "u", "a", "b", "o"])

    def test_a_mod_item_of_an_included_file_stands_under_the_conditions_of_the_call(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": "macro_rules! wrap { ($($t:tt)*) => { $($t)* }; }\n"
                      '#[cfg(not(test))]\ninclude!("off.rs");\n#[cfg(test)]\ninclude!("on.rs");\n'
                      '#[cfg(feature = "a")]\ninclude!("a.rs");\n#[cfg_attr(test, cfg(any()))]\ninclude!("under.rs");\n'
                      'wrap! {\n    #[cfg(not(test))]\n    wrap! {\n        include!("grouped.rs");\n    }\n}\n'
                      'wrap! {\n    include!("plain.rs");\n}\n'
                      '#[cfg(feature = "a")]\ninclude!("outer.rs");\n#[cfg(not(test))]\ninclude!("block.rs");\n',
            "off.rs": "mod x;\n", "on.rs": "mod z;\n", "a.rs": "mod w;\n", "under.rs": "mod u;\n",
            "grouped.rs": "mod g;\n", "plain.rs": "mod p;\n",
            "outer.rs": '#[cfg(not(feature = "a"))]\ninclude!("inner.rs");\nmod o;\n', "inner.rs": "mod i;\n",
            "block.rs": "mod b {\n    #[test]\n    fn t() {}\n}\n",
            "w.rs": '#[cfg(not(feature = "a"))]\n' + test,
            **{f"{name}.rs": test for name in "xzugpoi"}})
        unmet = "fix.regression test {!r} stands under conditions that no build meets together: {}".format
        # rustc 1.99.0 lists `z::t` and `p::t` of this crate, and `o::t` as well with the feature `a`: an
        # `include!` call under a `cfg` that is false is in no build, and neither is a `mod` item of its file.
        # A call under a condition that a test build meets, one in a group under no condition, and a `mod`
        # item beside a call of an included file give their tests.
        for name in "zpo":
            with self.subTest(met=name):
                self.assertIsNone(gap(f"{name}.rs", f"{name}::t"))
        # No test build meets the condition of a call that excludes `test`, on a file's item and on a block
        # of the file, the condition of a call beside its negation on the test, the `cfg` that a `cfg_attr`
        # of the call yields where `test` holds, the condition ahead of a group around a call, and the
        # condition of a call beside its negation on a call of the file it includes.
        both = 'cfg(feature = "a"), cfg(not(feature = "a"))'
        for path, name, conditions in (
                ("x.rs", "x::t", "cfg(not(test))"), ("block.rs", "b::t", "cfg(not(test))"), ("w.rs", "w::t", both),
                ("u.rs", "u::t", "cfg(not(all(test, not(any()))))"), ("g.rs", "g::t", "cfg(not(test))"),
                ("i.rs", "i::t", both)):
            with self.subTest(unmet=name):
                self.assertEqual(gap(path, name), unmet(name, conditions))
        # rustc refuses a file with a malformed predicate on a call that it evaluates, and the walk refuses
        # the ID of a test behind the call.
        gap, _ = self.walked({"lib.rs": '#[cfg(not(a, b))]\ninclude!("torn.rs");\n', "torn.rs": "mod q;\n", "q.rs": test})
        self.assertEqual(gap("q.rs", "q::t"), "fix.regression test 'q::t' stands under conditions that cannot be "
                         "weighed: cfg(not(a, b)) does not parse")
        # The call's predicate is on the way to a `mod` item of its file that stands under `cfg(false)` as
        # well: rustc 1.99.0 refuses this crate for the predicate, and the walk refuses the ID beside the
        # declaration of the module that a build meets.
        gap, _ = self.walked({"lib.rs": '#[cfg(not(a, b))]\ninclude!("off.rs");\nmod q;\n',
                              "off.rs": "#[cfg(false)]\nmod q;\n", "q.rs": test})
        self.assertEqual(gap("q.rs", "q::t"), "fix.regression test 'q::t' stands under conditions that cannot be "
                         "weighed: cfg(not(a, b)) does not parse")

    def test_a_mod_item_of_an_included_file_has_its_file_from_the_directory_of_that_file(self):
        test = "#[test]\nfn t() {}\n"
        gap, _ = self.walked({
            "lib.rs": 'include!("inc/parts.rs");\nmod b;\nmod c {\n    include!("side.rs");\n}\n',
            "inc/parts.rs": 'mod x;\nmod m {\n    mod z;\n    #[path = "v.rs"]\n    mod v;\n}\n#[path = "w.rs"]\nmod w;\n',
            "b.rs": 'include!("beside.rs");\n',
            "beside.rs": "mod y;\n",
            "side.rs": "mod d;\n",
            **{name: test for name in ("inc/x.rs", "x.rs", "inc/m/z.rs", "m/z.rs", "inc/m/v.rs", "m/v.rs", "inc/w.rs",
                                       "w.rs", "y.rs", "b/y.rs", "d.rs", "c/d.rs")}})
        # An included file owns its directory, as rustc 1.99.0 compiles this tree: an item of the file has its
        # file there, a block of the file its directory there, and a `path` value of the file is relative to it.
        # Neither the stem of the file that includes, as `b.rs`, nor the inline block around the call, as `c`,
        # is a directory on the way.
        for path, name in (("inc/x.rs", "x::t"), ("inc/m/z.rs", "m::z::t"), ("inc/m/v.rs", "m::v::t"),
                           ("inc/w.rs", "w::t"), ("y.rs", "b::y::t"), ("d.rs", "c::d::t")):
            with self.subTest(named=path):
                self.assertIsNone(gap(path, name))
        for path, name in (("x.rs", "x::t"), ("m/z.rs", "m::z::t"), ("m/v.rs", "m::v::t"), ("w.rs", "w::t"),
                           ("b/y.rs", "b::y::t"), ("c/d.rs", "c::d::t")):
            with self.subTest(unnamed=path):
                self.assertEqual(gap(path, name), f"fix.regression 'crates/demo/src/{path}' declares no #[test] fn {name!r}")

    def test_a_block_comment_that_the_text_s_end_cuts_is_refused_or_with_cut_a_comment_to_that_end(self):
        text = 'mod a;\n// one\nconst S: &str = "two";\n/* mod b;\n/* nested */\nmod c;\n'
        with self.assertRaises(verify.Unreadable) as refused:
            verify.rust_views(text, "open.rs")
        self.assertIn("open.rs:4 opens a block comment that never closes", str(refused.exception))
        code, masked, strings = verify.rust_views(text, "open.rs", cut=True)
        # The comment runs to the text's end, the nested one inside it, and the views ahead of it are those of
        # the text without it: the lines stay, the code keeps the literal, the masked code its first character.
        self.assertEqual(code, 'mod a;\n      \nconst S: &str = "two";\n         \n            \n      \n')
        self.assertEqual(masked, 'mod a;\n      \nconst S: &str = "    ;\n         \n            \n      \n')
        self.assertEqual(strings, {text.index('"'): "two"})
        self.assertEqual(verify.rust_views(text[:text.index("/*")], "closed.rs"),
                         (code[:text.index("/*")], masked[:text.index("/*")], strings))

    def test_the_item_index_holds_each_match_of_the_item_pattern_in_its_order(self):
        # `item_matches` passes over the starts at which `ITEM` cannot match. Each text holds a start that a wider
        # pass would lose: an item behind a run of blank lines and a line that is no item, an item whose match
        # opens at the first of the blank lines above it, two items with nothing between them, an item behind an
        # attribute over lines, a blank line inside the attribute lines, an item on the text's first line and one
        # on its last without a line end, a run of blank lines at the text's end, an item of each first word
        # behind a line that is none, and a match that ends at the start of the next item's line.
        texts = (
            "\n\n    \nlet x = 1;\nfn after() {}\n",
            "\n \n\nfn below() {}\n",
            "mod a;\nmod b;\nfn c() {}\npub(crate) mod d {\n}\n",
            "#[cfg_attr(\n    test,\n    allow(dead_code)\n)]\nmod wrapped;\n",
            "#[cfg(test)]\n\n   \n#[allow(dead_code)]\npub async fn spaced() {}\n",
            "fn first() {}\nstruct S;\n\n\nimpl S {\n    fn method() {}\n}\nmod last",
            "const A: u8 = 1;\n\n\n#[test]\nfn t() {}\n\n\n\n",
            "\n\n#[derive(Debug)]\nstruct S;\n\nasync fn held() {}\nmodest();\nfnord();\npublic();\n  mod inner {\n\n    fn deep() {}\n}\n",
            "let a;\npub fn p() {}\nlet b;\nfn f() {}\nlet c;\nmod m;\nlet d;\n#[test]\nfn t() {}\nlet e;\nasync fn g() {}\n",
            "mod a\nmod b;\n",
            "", "\n", "mod only;",
        )
        for text in texts:
            with self.subTest(text=text):
                expected = [(found.span(), found.groups()) for found in verify.ITEM.finditer(text)]
                self.assertEqual([(found.span(), found.groups()) for found in verify.item_matches(text)], expected)
        self.assertEqual(sum(len(list(verify.ITEM.finditer(text))) for text in texts), 23)
        # The index is the matches by kind and name.
        self.assertEqual({key: [found.start() for found in found] for key, found in verify.item_index(texts[2]).items()},
                         {("mod", "a"): [0], ("mod", "b"): [7], ("fn", "c"): [14], ("mod", "d"): [24]})

    def test_a_regression_list_is_checked_once_per_path_and_refuses_a_repeated_test(self):
        test = self.REGRESSION["tests"][0]
        refusals, _ = self.edited("excluded", lambda row: row["fix"]["regression"].update(tests=[test, test]))
        self.assertEqual([r["reason"] for r in refusals], [f"fix.regression lists the test {test!r} more than once"])
        refusals, _ = self.edited("excluded", lambda row: row["fix"]["regression"].update(path="/etc/passwd", tests=["a::b", "a::c"]))
        self.assertEqual([r["reason"] for r in refusals],
                         ["fix.regression '/etc/passwd' is no Rust source of a crate's src or tests"])

    def test_a_merged_site_is_still_a_path_relative_to_the_checkout(self):
        for path in ("/usr/bin/ls", "../outside.rs"):
            with self.subTest(path=path):
                self.assertRefused(self.edited("excluded", lambda row: row["site"].update(path=path)), "excluded",
                                   "the path relative to the checkout")

    def test_admit_refuses_an_intake_row_with_code_intake(self):
        self.put("open", "[]")
        self.put("dispute", {**self.ROWS["dispute"], "sources": [[[["deep"]]], "one"]})
        code, report = self.admit_report(self.register)
        self.assertEqual((code, report["credited"]), (verify.REFUSED, False), report)
        self.assertEqual({r["code"] for r in report["refusals"]}, {"intake"})
        self.assertIn("intake", verify.REFUSALS)
        self.assertEqual((report["command"], report["records"], report["census_needs_kernel"]),
                         ("admit", len(CATALOG["records"]), []))
        self.assertIn({"code": "intake", "record": "open", "reason": "open.json is no JSON object"}, report["refusals"])
        self.assertIn({"code": "intake", "record": "dispute", "reason": "sources needs two citations"}, report["refusals"])
        self.assertEqual(report["open_disagreements"], [{"id": "dispute", "sources": []}])
        self.assertEqual(report["intake"]["escape"], 2)

    def test_admit_refuses_an_absent_register(self):
        code, report = self.admit_report(self.register.parent / "absent")
        self.assertEqual((code, report["credited"]), (verify.REFUSED, False), report)
        self.assertEqual([r["record"] for r in report["refusals"]], ["."], report)

    REVIEW_RULES = (
        "An intake row's `evidence` supports its `cause` with a run or a file a reviewer can read",
        "A cause without that evidence is unverified",
        "A pull request that fixes an escape, changing the code its row's `site` names, sets that row's `fix`",
        "A reviewer reports such a pull request that leaves the row unchanged",
        "A pull request is a contract change when it changes an `invariant` of `verification/obligations.json`, a rule text of "
        "`crates/kestrike/src/net/world_tests/narrate/rules.rs`, a model under `tla/` or `quint/`, or an item a row of "
        "`verification/models/links.json` cites",
        "It adds its `contract-change` row with `property_action`",
        "names each record whose `invariant` the pull request changes: the record's id is the `reference` of the row's "
        "`property_action`, or stands whole in `changed`, with no letter, digit or `-` beside it",
        "`python3 scripts/verify-receipts.py admit --base REF` holds that rule for a changed `invariant`",
        "refuses, under the code `contract-change`, a changed one that no `contract-change` row absent from the merge base "
        "names; the refusal names the record",
        "A record the merge base lacks is new and needs no row",
        "A call that names no base compares no earlier text and says so",
        "`admit` compares no rule text, model or cited item with a base: a reviewer reports one of those changed without "
        "its row",
    )
    UNBASED_STEP = ("The `Obligation catalog admission` step of CI is such a call, so a reviewer still reports a changed "
                    "`invariant` without its row")

    def test_the_guide_states_the_review_rules_and_every_word_admit_reads_and_review_md_points_at_it(self):
        self.assertIn("(docs/agents/ci.md#intake)", (verify.ROOT / "REVIEW.md").read_text())
        guide = (verify.ROOT / "docs/agents/ci.md").read_text()
        self.assertEqual(guide.count("\n### Intake\n"), 1)
        section = " ".join(guide.split("\n### Intake\n", 1)[1].split("\n## ", 1)[0].split())
        for rule in self.REVIEW_RULES:
            with self.subTest(rule=rule):
                self.assertIn(rule, section)
        words = [*verify.INTAKE_KINDS, *verify.ESCAPE_CLASSES, *verify.AGREED_PLACES, *verify.CAUSE_EVIDENCE,
                 *(key for keys in verify.CAUSE_EVIDENCE.values() for key in keys), *verify.CATCH_FIELDS,
                 *verify.FIX_STATES, *verify.ACTION_PLACES, "id", "kind", "class", "property", "site", "fix", "pair",
                 "cause", "evidence", "catch", "exclusion", "property_action", "sources", "holds", "corrected",
                 "reason", "covers", "approval", "added", "none", "reference", "pull_request", "fix.regression",
                 "catch.also", "changed"]
        for word in words:
            with self.subTest(word=word):
                self.assertIn(f"`{word}`", section)
        for cause, (first, second) in verify.CAUSE_EVIDENCE.items():
            with self.subTest(cause=cause):
                self.assertIn(f"`{first}` and `{second}`", section)

    def test_the_guide_says_the_ci_step_names_no_base_exactly_while_the_workflow_step_names_none(self):
        guide = (verify.ROOT / "docs/agents/ci.md").read_text()
        section = " ".join(guide.split("\n### Intake\n", 1)[1].split("\n## ", 1)[0].split())
        self.assertEqual(WORKFLOW.count("      - name: Obligation catalog admission\n"), 1)
        step = WORKFLOW.split("      - name: Obligation catalog admission\n", 1)[1].split("\n      - name: ", 1)[0]
        self.assertIn("python3 scripts/verify-receipts.py admit", step)
        self.assertEqual(self.UNBASED_STEP in section, "--base" not in step)

    BASED_STEP = ("The `Obligation catalog admission` step of CI names the base the `Weakened-test scan` step names: on a "
                  "pull request `HEAD^1`, the first parent of the test merge, so the step refuses what the pull request "
                  "changes and nothing `main` changed; on a push the commit the push started from; on the schedule and "
                  "a manual run `origin/main`")

    def test_the_ci_step_names_the_first_parent_of_the_test_merge_as_its_base_and_the_guide_says_so(self):
        guide = (verify.ROOT / "docs/agents/ci.md").read_text()
        section = " ".join(guide.split("\n### Intake\n", 1)[1].split("\n## ", 1)[0].split())
        self.assertEqual(WORKFLOW.count("scripts/verify-receipts.py admit"), 1, "one step runs admit")
        self.assertIn("      - name: Obligation catalog admission\n"
                      "        env:\n"
                      "          ADMIT_BASE: ${{ github.event_name == 'pull_request' && 'HEAD^1' "
                      "|| github.event.before || 'origin/main' }}\n"
                      '        run: python3 scripts/verify-receipts.py admit --base "$ADMIT_BASE"\n', WORKFLOW)
        self.assertIn(self.BASED_STEP, section)
        # The admission's job holds the history the base names: a shallow checkout has no `HEAD^1`.
        job = re.split(r"(?m)^  (?=\S)", WORKFLOW.split("\n  comment-policy:\n", 1)[1], maxsplit=1)[0]
        self.assertIn("      - name: Obligation catalog admission\n", job)
        checkout = job.split("      - uses: actions/checkout@", 1)[1].split("\n      - ", 1)[0]
        self.assertIn("          fetch-depth: 0\n", checkout + "\n")

    def test_the_simulation_guide_counts_every_model_directory_admit_resolves_as_an_agreed_place(self):
        guide = " ".join((verify.ROOT / "docs/agents/simulation.md").read_text().split())
        roots = " or ".join(f"`{root}/`" for root in verify.MODEL_SUFFIXES)
        self.assertEqual(roots, "`tla/` or `quint/`")
        self.assertIn(f"5. An invariant of a model under {roots}.", guide.split("## An agreed property", 1)[1].split(" ## ", 1)[0])
        self.assertIn(f"5. When a model under {roots} covers the property, its model case passes.",
                      guide.split("## Prove a bug", 1)[1].split(" ## ", 1)[0])


class ControlRatchet(unittest.TestCase):
    """The control ratchet inside `admit`, each case fed a synthetic catalog of two listed records and a controlled
    one, and a scratch list."""

    LISTED = ("legacy-a", "legacy-b")

    @staticmethod
    def record(name, controls=()):
        return {"id": name, "property": "p", "transition": "t", "invariant": "i", "job": "workspace", "tests": ["a_test"],
                "controls": list(controls), "reference": "r"}

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="kestrike-ratchet-")
        self.addCleanup(temp.cleanup)
        self.list = Path(temp.name) / "control-less.json"
        self.controlled = self.record("controlled", [{"test": "a_control", "violation": "v"}])
        self.catalog = {"records": [*(self.record(name) for name in self.LISTED), self.controlled]}
        self.new = self.record("a-new-record-without-a-control")

    def judge(self, listed=None, added=()):
        self.list.write_text(json.dumps(sorted(self.LISTED if listed is None else listed), indent=2) + "\n")
        return verify.ratchet_judgment({"records": [*self.catalog["records"], *added]}, self.list)

    def assertRefused(self, judgment, record, fragment):
        refusals, _ = judgment
        self.assertEqual({r["code"] for r in refusals}, {"control-ratchet"}, refusals)
        self.assertIn("control-ratchet", verify.REFUSALS)
        self.assertEqual([(r["record"], fragment in r["reason"]) for r in refusals], [(record, True)], refusals)

    def test_a_new_control_less_record_off_the_list_without_a_reason_is_refused(self):
        self.assertRefused(self.judge(added=[self.new]), self.new["id"], "add a control, or record the reason")

    def test_the_same_record_with_a_no_control_reason_is_admitted(self):
        self.assertEqual(self.judge(added=[{**self.new, "no_control": "its property has no violating input"}]),
                         ([], len(self.LISTED)))

    def test_a_listed_record_is_admitted(self):
        self.assertEqual(self.judge([*self.LISTED, self.new["id"]], added=[self.new]), ([], len(self.LISTED) + 1))

    def test_an_empty_list_admits_reasoned_records_and_refuses_an_unreasoned_one(self):
        self.catalog = {"records": [*({**self.record(name), "no_control": "a reason"} for name in self.LISTED), self.controlled]}
        self.assertEqual(self.judge([]), ([], 0))
        judgment = self.judge([], added=[self.new])
        self.assertRefused(judgment, self.new["id"], "add a control, or record the reason")
        self.assertEqual(judgment[1], 0)

    def test_a_list_entry_whose_record_has_a_control_is_refused(self):
        self.assertRefused(self.judge([*self.LISTED, self.controlled["id"]]), self.controlled["id"],
                           "the record has a control: remove its entry from")

    def test_a_list_entry_without_a_record_or_with_a_reason_is_refused(self):
        self.assertRefused(self.judge([*self.LISTED, "no-such-record"]), "no-such-record", "names no catalog record")
        reasoned = {**self.new, "no_control": "its property has no violating input"}
        self.assertRefused(self.judge([*self.LISTED, reasoned["id"]], added=[reasoned]), reasoned["id"],
                           "carries a no_control reason: remove its entry from")

    def test_a_malformed_record_carries_only_the_records_refusal_on_or_off_the_list(self):
        malformed = {key: value for key, value in self.new.items() if key != "transition"}
        self.assertIsNotNone(verify.check_shape(malformed))
        self.assertEqual(self.judge([*self.LISTED, malformed["id"]], added=[malformed]), ([], len(self.LISTED) + 1))
        self.assertEqual(self.judge(added=[malformed]), ([], len(self.LISTED)))

    def test_a_record_with_a_non_text_id_carries_only_the_records_refusal(self):
        for name in ([], {}):
            with self.subTest(id=name):
                self.assertEqual(self.judge(added=[{**self.new, "id": name}]), ([], len(self.LISTED)))

    def test_a_listed_record_with_a_blank_reason_is_told_only_to_state_one(self):
        for blank in (" ", True, None):
            with self.subTest(no_control=blank):
                record = {**self.new, "no_control": blank}
                self.assertRefused(self.judge([*self.LISTED, record["id"]], added=[record]), record["id"], "must state the reason")

    def test_a_blank_reason_or_a_reason_beside_a_control_is_refused(self):
        for blank in (" ", True, None):
            with self.subTest(no_control=blank):
                self.assertRefused(self.judge(added=[{**self.new, "no_control": blank}]), self.new["id"], "must state the reason")
        for reason in ("a reason", " ", True, None):
            with self.subTest(beside=reason):
                beside = {**self.controlled, "id": "a-controlled-copy", "no_control": reason}
                self.assertRefused(self.judge(added=[beside]), beside["id"], "the record has a control: remove its no_control member")

    def test_an_unsorted_or_repeating_list_is_refused(self):
        for listed in ([self.LISTED[0], *self.LISTED], list(reversed(self.LISTED))):
            self.list.write_text(json.dumps(listed))
            self.assertRefused(verify.ratchet_judgment(self.catalog, self.list), None, "sorted list of distinct")
        for listed in ({"ids": list(self.LISTED)}, [*self.LISTED, 7]):
            self.list.write_text(json.dumps(listed))
            self.assertEqual(verify.ratchet_judgment(self.catalog, self.list),
                             ([{"code": "control-ratchet", "record": None, "reason": "control-less.json is no list of record ids"}], 0))

    def admit(self):
        catalog = self.list.with_name("obligations.json")
        catalog.write_text(json.dumps(self.catalog))
        out = io.StringIO()
        with contextlib.ExitStack() as stack:
            for patch in (mock.patch.object(verify, "CONTROL_LESS", self.list), mock.patch.object(verify, "CATALOG", catalog),
                          mock.patch.object(verify, "admit", return_value=[]),
                          mock.patch.object(verify, "census_judgment", return_value=([], [])),
                          mock.patch.object(verify, "intake_judgment", return_value=([], {})),
                          contextlib.redirect_stdout(out), contextlib.redirect_stderr(io.StringIO())):
                stack.enter_context(patch)
            code = verify.main(["admit"])
        return code, json.loads(out.getvalue())

    def test_admit_refuses_with_code_control_ratchet_and_prints_the_lists_length(self):
        self.list.write_text(json.dumps(self.LISTED[1:]))
        code, report = self.admit()
        self.assertEqual((code, report["credited"], report["control_less"]), (verify.REFUSED, False, len(self.LISTED) - 1), report)
        self.assertEqual([(r["code"], r["record"]) for r in report["refusals"]], [("control-ratchet", self.LISTED[0])])

    def test_admit_crashes_on_a_missing_or_unparsable_list(self):
        for name, contents in (("a missing list", None), ("conflict markers", "<<<<<<< HEAD\n[]\n=======\n[]\n>>>>>>> x\n")):
            with self.subTest(name):
                self.list.unlink(missing_ok=True)
                if contents is not None:
                    self.list.write_text(contents)
                code, report = self.admit()
                self.assertEqual((code, report["credited"]), (verify.CRASHED, False), report)
                self.assertIn(f"unreadable {self.list}", report["crash"])



class ContractChange(unittest.TestCase):
    """The comparison `admit --base` makes: a record whose `invariant` differs from the base's needs a
    `contract-change` row the base lacks that names it. The judgment cases feed `contract_judgment` fixed records
    and rows; the command cases run `admit` over a scratch repository the test commits."""

    CHANGED, UNCHANGED, NEW = "store-keeps-order", "store-keeps-order-verified", "a-record-new-on-the-head"
    EARLIER, LATER = "the earlier text", "the earlier text, and a clause"

    @staticmethod
    def record(name, invariant="i"):
        return {**ControlRatchet.record(name), "invariant": invariant}

    @staticmethod
    def row(name, reference=None, changed="one clause", kind="contract-change"):
        action = {"action": "added", "place": "obligation", "reference": reference} if reference else {"action": "none", "reason": "r"}
        return {"id": name, "kind": kind, "changed": changed, "property_action": action}

    def head(self, changed=LATER):
        return {"records": [self.record(self.CHANGED, changed), self.record(self.UNCHANGED), self.record(self.NEW, "a new text")]}

    def judge(self, *rows, held=(), catalog=None, base=None):
        base = {self.CHANGED: self.EARLIER, self.UNCHANGED: "i"} if base is None else base
        return verify.contract_judgment(catalog or self.head(), {row["id"]: row for row in rows}, base, set(held))

    def assertRefused(self, judgment, *records):
        refusals, _ = judgment
        self.assertEqual([(r["code"], r["record"]) for r in refusals], [("contract-change", name) for name in records], refusals)
        for refusal in refusals:
            self.assertIn(f"the invariant of {refusal['record']} differs from the base's", refusal["reason"])

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="kestrike-contract-")
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name) / "repo"
        self.environment = {**{name: value for name, value in os.environ.items() if not name.startswith("GIT_")},
                            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull}
        self.git("init", "-q", "-b", "main", str(self.repo), at=temp.name)

    def git(self, *args, at=None):
        return subprocess.run(("git", "-c", "user.name=t", "-c", "user.email=t@example.com", *args), cwd=at or self.repo,
                              env=self.environment, capture_output=True, text=True, check=True).stdout.strip()

    def commit(self, catalog, *rows):
        """Commits the tree that holds `catalog`, a catalog or its text or None for no catalog, and the intake
        `rows` alone, and returns the commit."""
        register = self.repo / "verification/intake"
        shutil.rmtree(self.repo / "verification", ignore_errors=True)
        register.mkdir(parents=True)
        (self.repo / "kept").write_text("the tree is never empty\n")
        if catalog is not None:
            (self.repo / "verification/obligations.json").write_text(catalog if isinstance(catalog, str) else json.dumps(catalog))
        for row in rows:
            (register / f"{row['id']}.json").write_text(json.dumps(row))
        self.git("add", "-A")
        self.git("commit", "-q", "--allow-empty", "-m", "a tree")
        return self.git("rev-parse", "HEAD")

    def admit(self, *argv):
        """Runs `admit` with `argv` in the scratch repository, with catalog admission, the census and the control
        ratchet stubbed, and returns its exit code, its JSON report and its standard error."""
        out, err = io.StringIO(), io.StringIO()
        with contextlib.ExitStack() as stack:
            for patch in (mock.patch.object(verify, "ROOT", self.repo), mock.patch.object(verify, "load_select_tests", return_value=select),
                          mock.patch.object(verify, "CATALOG", self.repo / "verification/obligations.json"),
                          mock.patch.object(verify, "INTAKE", self.repo / "verification/intake"),
                          mock.patch.object(verify, "admit", return_value=[]),
                          mock.patch.object(verify, "census_judgment", return_value=([], [])),
                          mock.patch.object(verify, "ratchet_judgment", return_value=([], 0)),
                          contextlib.redirect_stdout(out), contextlib.redirect_stderr(err)):
                stack.enter_context(patch)
            code = verify.main(["admit", *argv])
        return code, json.loads(out.getvalue()), err.getvalue()

    def earlier(self, *rows):
        return self.commit({"records": [self.record(self.CHANGED, self.EARLIER), self.record(self.UNCHANGED)]}, *rows)

    def assertRefusedBy(self, result, base, *records):
        code, report, err = result
        self.assertEqual((code, report["credited"], report.get("contract_base")), (verify.REFUSED, False, base), report)
        self.assertEqual([(r["code"], r["record"]) for r in report["refusals"]], [("contract-change", name) for name in records])
        for name in records:
            self.assertIn(f"verify-receipts: contract-change: the invariant of {name} differs from the base's", err)

    def assertAdmittedBy(self, result, base, changes):
        code, report, _ = result
        self.assertEqual((code, report["credited"], report["refusals"]), (verify.ADMITTED, True, []), report)
        self.assertEqual((report.get("contract_base"), report.get("contract_changes")), (base, changes))

    def test_a_changed_invariant_with_a_new_row_that_names_its_record_is_admitted(self):
        self.assertIn("contract-change", verify.REFUSALS)
        rows = [self.row("by-reference", reference=self.CHANGED)]
        rows += [self.row(f"by-text-{at}", changed=text) for at, text in enumerate((
            self.CHANGED, f"The invariant of {self.CHANGED} gains one clause.", f"{self.CHANGED}: one clause",
            f"one clause of `{self.CHANGED}`", f"{self.CHANGED}'s invariant, and that of {self.UNCHANGED}"))]
        for row in rows:
            with self.subTest(row=row["id"]):
                self.assertEqual(self.judge(row), ([], [{"record": self.CHANGED, "rows": [row["id"]]}]))
        self.assertEqual(self.judge(*rows), ([], [{"record": self.CHANGED, "rows": sorted(row["id"] for row in rows)}]))

    def test_a_changed_invariant_without_a_row_is_refused_and_the_refusal_names_the_record(self):
        judgment = self.judge()
        self.assertRefused(judgment, self.CHANGED)
        self.assertEqual(judgment[1], [{"record": self.CHANGED, "rows": []}])
        self.assertEqual(self.judge(catalog=self.head(self.EARLIER)), ([], []))

    def test_a_record_new_on_the_head_is_admitted(self):
        self.assertNotIn(self.NEW, {self.CHANGED, self.UNCHANGED})
        self.assertEqual(self.judge(catalog=self.head(self.EARLIER)), ([], []))
        self.assertEqual(self.judge(base={}), ([], []))
        self.assertRefused(self.judge(base={self.CHANGED: self.EARLIER, self.UNCHANGED: "i", self.NEW: "an earlier text"}),
                           self.CHANGED, self.NEW)

    def test_a_row_that_names_another_record_is_refused(self):
        longer, later = self.UNCHANGED, f"warm-{self.CHANGED}"
        self.assertTrue(longer.startswith(self.CHANGED) and later.endswith(self.CHANGED))
        # A small letter, a capital and a digit, each before the id and after it: the `-` rows alone would pass
        # with the letters and digits gone from the pattern.
        beside = [self.row(f"{mark}-{side}", changed=text) for mark in ("s", "S", "2") for side, text in (
            ("before", f"{mark}{self.CHANGED} gains a clause"), ("after", f"{self.CHANGED}{mark} gain a clause"))]
        self.assertEqual(len(beside), 6)
        for row in (self.row("other-reference", reference=longer), self.row("other-text", changed=f"The invariant of {longer}."),
                    self.row("longer-id", changed=longer), self.row("later-id", changed=f"{later} gains a clause"), *beside,
                    self.row("no-name"), {"id": "wrong-types", "kind": "contract-change", "changed": [self.CHANGED],
                                          "property_action": self.CHANGED}):
            with self.subTest(row=row["id"]):
                judgment = self.judge(row)
                self.assertRefused(judgment, self.CHANGED)
                self.assertEqual(judgment[1], [{"record": self.CHANGED, "rows": []}])

    def test_a_row_the_base_holds_or_of_another_kind_names_no_change(self):
        named = self.row("names-it", reference=self.CHANGED, changed=f"The invariant of {self.CHANGED}.")
        self.assertEqual(self.judge(named)[0], [])
        self.assertRefused(self.judge(named, held=["names-it"]), self.CHANGED)
        for kind in ("incident", "escape", "disagreement", None):
            with self.subTest(kind=kind):
                self.assertRefused(self.judge({**named, "kind": kind}), self.CHANGED)

    def test_each_changed_record_needs_a_row_that_names_it(self):
        catalog = {"records": [self.record(self.CHANGED, self.LATER), self.record(self.UNCHANGED, "another text")]}
        both = self.row("both", reference=self.CHANGED, changed=f"The invariants of {self.CHANGED} and {self.UNCHANGED}.")
        self.assertEqual(self.judge(both, catalog=catalog),
                         ([], [{"record": self.CHANGED, "rows": ["both"]}, {"record": self.UNCHANGED, "rows": ["both"]}]))
        one = self.row("one", reference=self.CHANGED)
        judgment = self.judge(one, catalog=catalog)
        self.assertRefused(judgment, self.UNCHANGED)
        self.assertEqual(judgment[1], [{"record": self.CHANGED, "rows": ["one"]}, {"record": self.UNCHANGED, "rows": []}])

    def test_admit_with_a_base_refuses_a_changed_invariant_until_a_row_the_base_lacks_names_it(self):
        stale = self.row("contract-change-earlier", reference=self.CHANGED, changed=f"The invariant of {self.CHANGED}.")
        base = self.earlier(stale)
        self.assertAdmittedBy(self.admit("--base", base), base, [])
        self.commit(self.head(), stale)
        self.assertRefusedBy(self.admit("--base", base), base, self.CHANGED)
        self.assertRefusedBy(self.admit("--base", "HEAD^"), base, self.CHANGED)
        other = self.row("contract-change-other", reference=self.UNCHANGED)
        self.commit(self.head(), stale, other)
        self.assertRefusedBy(self.admit("--base", base), base, self.CHANGED)
        named = self.row("contract-change-later", changed=f"The invariant of {self.CHANGED} gains a clause.")
        head = self.commit(self.head(), stale, other, named)
        self.assertAdmittedBy(self.admit("--base", base), base, [{"record": self.CHANGED, "rows": ["contract-change-later"]}])
        self.assertAdmittedBy(self.admit("--base", head), head, [])

    def test_admit_without_a_base_compares_nothing_and_says_so(self):
        self.earlier()
        self.commit(self.head())
        code, report, err = self.admit()
        self.assertEqual((code, report["credited"], report["refusals"]), (verify.ADMITTED, True, []), report)
        self.assertEqual((report["contract_base"], report["contract_changes"]), (None, None))
        self.assertIn("verify-receipts: no --base names a commit", err)
        self.assertNotIn("no --base", self.admit("--base", "HEAD")[2])

    def test_admit_without_a_base_ends_and_reports_as_it_did_before_the_comparison_and_reads_no_commit(self):
        # The call of `AGENTS.md`, and of the pre-push hook with no base. `before` is `admit` with the comparison taken
        # out: a call with no base ends with its code and prints its report with two null members more, and its
        # standard error holds one line more, over a changed invariant with no row and over a refused register.
        self.earlier()
        self.commit(self.head())
        for refused in (False, True):
            with self.subTest(refused=refused):
                if refused:
                    (self.repo / "verification/intake/no-row.json").write_text("{")
                with mock.patch.object(verify, "contract_command", return_value=([], {})):
                    before = self.admit()
                with mock.patch.object(verify, "git_read", side_effect=AssertionError("a call with no base reads no commit")):
                    code, report, err = self.admit()
                self.assertEqual(code, verify.REFUSED if refused else verify.ADMITTED)
                self.assertEqual([r["code"] for r in report["refusals"]], ["intake"] * refused)
                self.assertNotIn("contract_base", before[1])
                self.assertEqual((code, report), (before[0], {**before[1], "contract_base": None, "contract_changes": None}))
                said = [line for line in err.splitlines() if "no --base names a commit" in line]
                self.assertEqual(len(said), 1, err)
                self.assertEqual([line for line in err.splitlines() if line not in said], before[2].splitlines())

    def test_admit_judges_the_tree_against_the_merge_base_so_a_change_on_the_bases_side_is_none_of_its_own(self):
        fork = self.earlier()
        self.git("checkout", "-q", "-b", "side")
        (self.repo / "kept").write_text("a change of the head's side\n")
        self.git("commit", "-q", "-a", "-m", "the head's side")
        self.git("checkout", "-q", "main")
        ahead = self.commit(self.head())
        self.git("checkout", "-q", "side")
        self.assertNotEqual(ahead, fork)
        self.assertAdmittedBy(self.admit("--base", "main"), fork, [])
        self.assertAdmittedBy(self.admit("--base", ahead), fork, [])
        self.git("merge", "-q", "--no-edit", "main")
        self.assertAdmittedBy(self.admit("--base", "main"), ahead, [])
        self.assertRefusedBy(self.admit("--base", fork), fork, self.CHANGED)

    def test_on_a_test_merge_the_first_parent_is_the_base_so_admit_judges_the_pull_requests_side_alone(self):
        # The CI step's call on a pull request: the checkout is the test merge and the base is `HEAD^1`.
        fork = self.earlier()
        self.git("checkout", "-q", "-b", "pull")
        pull = self.commit(self.head())
        self.git("checkout", "-q", "-b", "quiet", fork)
        (self.repo / "kept").write_text("a change that touches no catalog\n")
        self.git("commit", "-q", "-a", "-m", "no change of the catalog")
        quiet = self.git("rev-parse", "HEAD")
        # The pull request changes the invariant with no row, and its base moved without the catalog.
        self.git("merge", "-q", "--no-ff", "-m", "test merge", pull)
        self.assertEqual(self.git("rev-parse", "HEAD^1"), quiet)
        self.assertRefusedBy(self.admit("--base", "HEAD^1"), quiet, self.CHANGED)
        # The base changed the invariant with no row, and the pull request leaves the catalog alone.
        self.git("checkout", "-q", "pull")
        self.git("merge", "-q", "--no-ff", "-m", "test merge", quiet)
        self.assertEqual(self.git("rev-parse", "HEAD^1"), pull)
        self.assertAdmittedBy(self.admit("--base", "HEAD^1"), pull, [])
        self.assertRefusedBy(self.admit("--base", "HEAD^2"), quiet, self.CHANGED)

    def test_a_base_without_a_catalog_holds_no_record_so_every_record_is_new(self):
        empty = self.commit(None)
        self.commit(self.head())
        self.assertAdmittedBy(self.admit("--base", empty), empty, [])

    def test_a_base_git_cannot_compare_or_whose_catalog_is_no_json_is_a_crash(self):
        broken = self.commit("<<<<<<< HEAD\n{}\n")
        listed = self.commit({"records": 7})
        self.commit(self.head())
        unrelated = self.git("commit-tree", "-m", "another history", self.git("hash-object", "-t", "tree", os.devnull))
        for base, fragment in (("no-such-ref", "--base 'no-such-ref' names no commit"), ("", "--base '' names no commit"),
                               ("HEAD:kept", "names no commit"), (unrelated, "shares no history with HEAD"),
                               (broken, f"unreadable verification/obligations.json at {broken}"),
                               (listed, f"unreadable verification/obligations.json at {listed}")):
            with self.subTest(base=base):
                code, report, err = self.admit("--base", base)
                self.assertEqual((code, report["credited"], report["refusals"]), (verify.CRASHED, False, []), report)
                self.assertIn(fragment, report["crash"])
        read = verify.git_read
        for command, fragment in (("ls-tree", "unreadable tree of "), ("show", "unreadable verification/obligations.json at ")):
            with self.subTest(failed=command), mock.patch.object(
                    verify, "git_read", side_effect=lambda *args, failed=command: None if args[0] == failed else read(*args)):
                code, report, _ = self.admit("--base", "HEAD")
                self.assertEqual(code, verify.CRASHED, report)
                self.assertIn(fragment + self.git("rev-parse", "HEAD"), report["crash"])

    def test_the_base_is_read_from_the_checkouts_own_repository_whatever_repository_the_caller_names(self):
        base = self.earlier()
        self.commit(self.head())
        other = self.repo.parent / "other"
        self.git("init", "-q", "-b", "main", str(other), at=self.repo.parent)
        self.git("commit", "-q", "--allow-empty", "-m", "another repository", at=other)
        places = {"GIT_DIR": other / ".git", "GIT_COMMON_DIR": other / ".git", "GIT_OBJECT_DIRECTORY": other / ".git/objects"}
        for name, place in places.items():
            with self.subTest(variable=name), mock.patch.dict(os.environ, {name: str(place)}):
                self.assertRefusedBy(self.admit("--base", base), base, self.CHANGED)
        self.assertEqual(set(verify.GIT_PLACES), set(places))

    def test_the_base_is_listed_from_the_root_of_its_tree_whatever_work_tree_the_caller_or_the_repository_names(self):
        # Under a work tree above the checkout, Git reads a pathspec below the checkout's place in that work tree.
        # The base holds the record's earlier text and the one row that names it, so a refusal reads both.
        stale = self.row("contract-change-earlier", reference=self.CHANGED)
        base = self.earlier(stale)
        self.commit(self.head(), stale)
        above = self.repo.parent
        for place in (str(above), "..", str(above.parent)):
            with self.subTest(GIT_WORK_TREE=place), mock.patch.dict(os.environ, {"GIT_WORK_TREE": place}):
                self.assertRefusedBy(self.admit("--base", base), base, self.CHANGED)
        self.git("config", "core.worktree", str(above))
        with self.subTest(configured="core.worktree"):
            self.assertRefusedBy(self.admit("--base", base), base, self.CHANGED)

    def test_a_base_with_another_command_is_an_argument_error(self):
        scratch = str(self.repo.parent / "unwritten")
        for command in (["credit", "--job", "workspace", "--evidence", scratch], ["receipt", "--job", "workspace", "--evidence", scratch],
                        ["gate", "--event", "push"], ["aggregate", "--lanes", scratch, "--event", "push"]):
            with self.subTest(command=command[0]):
                with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as err, \
                        self.assertRaises(SystemExit) as stop:
                    verify.main([*command, "--base", "main"])
                self.assertEqual(stop.exception.code, 2)
                self.assertIn("--base names the commit admit compares the catalog with", err.getvalue())


if __name__ == "__main__":
    unittest.main()
