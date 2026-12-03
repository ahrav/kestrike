#!/usr/bin/env python3
"""Exercise readiness.py check over mutated copies of a base record (the committed record with every gate unlifted, the
alarm catalog pin null and the runbook index pin on the test's empty index EMPTY_INDEX) against contexts whose evidence
each case fixes: the acceptance check's open gates, the Quint cases of the END obligation that stay blocked, the
acceptance record's unrun domains, the open items of the hit-gate check, the hit-gate profile's disposition, the
preservation qualification, the platform rows and the optional pinned files. Every context carries the committed
game-day catalog with each package's runbooks emptied, since EMPTY_INDEX holds no entry, so an edit to it can change the
base and game-day cases; a sibling landing the alarm catalog, an index entry or setting a platform row supported changes
none of them, a change to a file whose pin is not null still needs its pin updated, and the live cases and the command
line read the committed record and files. The class cases cover evidence-kind separation, one home per receipt, the
delegated rows and the failure-class map over the live acceptance record's classes, sources, catalog records, packages
and unrun kinds; the item cases cover the item table, floors, waves and authority, the runbook index and the alarm
cross-check, and the route-guide cases read the committed index, catalog and guides to hold every paging row to a
procedure, each runbook header to its index entries and its paging entry points, and each guide's counter rows to the
deviation of its first step; the game-day cases cover the catalog's shape, its budgets, bindings and fault actions,
each package's digest, the links between packages, items and class rows, and the gates the catalog keeps open. The judge
cases run readiness.py judge over Fake owning-judge results the test supplies: the grade rules, aging, the exception
register, the verdict, the gates a lift contradicts and the class cells, each grade row under the tests' ages and under
the committed null ages. The adapter cases run the real owning-judge adapters over files in a temp directory, with a
stub hardware lane where the lane must refuse or credit. One command case runs the script as a process. The pin cases
run readiness.py pin over copies of the committed record, against the committed pinned files and against copies of
them under a temp root, and once as a process whose search path holds no program."""

import atexit
import copy
import ctypes
import functools
import hashlib
import importlib.util
import io
import json
import os
import posixpath
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import types
import typing
import unittest
from contextlib import contextmanager, nullcontext, redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("readiness", ROOT / "scripts/readiness.py")
assert SPEC is not None and SPEC.loader is not None
rd = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(rd)
gate, mf = rd.gate, rd.mf

LIVE = rd.context(gate.lane_module())
GATES = ("end-contract", "store-qualification", "real-path", "suffix-damage", "platform-row", "acceptance",
         "trace-replay", "models", "simulation", "monitors", "runbooks", "gamedays", "hardware-multi-shard",
         "fis-multi-attach", "attach-slots", "deploy-gate", "budgets", "authority", "evidence-age")
HARDWARE = ("platform-row", "real-path", "hardware-multi-shard", "fis-multi-attach")
OWNER_INPUTS = ("budgets", "authority", "evidence-age")
OPTIONAL = ("gamedays_sha256", "runbooks_sha256", "alarms_sha256")
EMPTY_INDEX = b'{"index": "failover-runbooks", "version": 2, "sections": [], "entries": []}'
UNJUDGED = ("models", "simulation", "attach-slots", "deploy-gate")
ALARMS = "crates/kestrike/src/failover/report/alarms.json"
FIRED = "crates/kestrike/src/failover/report/alarm_tests/mod.rs"
STORE = mf.COLUMNS["store"]
ROW = "aarch64-r8gb-4xlarge-ebs"
ROW_8X = "aarch64-r8gb-8xlarge-ebs"
X86 = "x86_64-nitro-ebs"
PLATFORM = "no aarch64-r8gb-* platform row of machine aarch64 reads supported: true"
OBLIGATION = LIVE["document"]["qualification"]["preservation"]["obligation"]
HIT = "the manifest's hit-gate qualification is open: "
HIT_OPEN = (f"platform row {X86} is unsupported", "workload request-weighted is blocked: no fleet records",
            "the workload manifest declares no offered_rate", "recovery is blocked: no recovery record",
            f"preservation {OBLIGATION} is unqualified: warm takeover stays closed")
CLEAR = {"hit_open": (), "runs": {ROW}, "supported": {ROW}}


def state(acceptance_gates=(STORE, "another acceptance gate"), end_blocked=True, replayed=False, hit_open=HIT_OPEN,
          runs=(), preserved=False, supported=(), machines=None, files=None, root=None):
    """A context over the live acceptance record and manifest whose evidence the test fixes: the acceptance check's
    open gates; the END obligation's cases, one of them blocked or none; trace-replay unrun or not; the open items
    of the hit-gate check; the platform rows on which the hit-gate profile reads runs; the preservation
    qualification; the platform rows that read supported and their machines; the optional pinned files present (only
    the committed runbook index EMPTY_INDEX and the committed game-day catalog by default, `files` applied last), with
    no package naming a runbook that index lacks; and optionally a root its runbook files resolve against."""
    ctx = copy.deepcopy(LIVE)
    ctx["acceptance_gates"] = list(acceptance_gates)
    ctx["end_cases"] = ["preserve-run-faultLocal", "preserve-run-faultRepaired"]
    ctx["quint_blocked"] = {"detect-progress": "AQ-15"}
    if end_blocked:
        ctx["quint_blocked"]["preserve-run-faultLocal"] = "a provider premise no case establishes"
    unrun = ctx["acceptance"]["unrun"]
    unrun.pop("trace-replay", None)
    if not replayed:
        unrun["trace-replay"] = "no trace replays"
    ctx["hit_gate_open"] = list(hit_open)
    document = ctx["document"]
    q = document["qualification"]
    dispositions = document["profiles"][q["profile"]]["platforms"]
    for name in dispositions:
        if name.startswith("aarch64-"):
            dispositions[name] = "runs" if name in runs else "pending"
    q["preservation"]["qualified"] = preserved
    for name, row in document["platforms"].items():
        row["supported"] = name in supported
        row["machine"] = (machines or {}).get(name, row["machine"])
    ctx["files"] = {key: None if key in OPTIONAL and key != "gamedays_sha256" else data
                    for key, data in LIVE["files"].items()}
    ctx["files"]["runbooks_sha256"] = EMPTY_INDEX
    for e in ctx["gamedays"]["entries"]:
        e["runbooks"] = []
    ctx["files"].update(files or {})
    if root is not None:
        ctx["root"] = root
    return ctx


CTX = state()
RECORD = rd.parse(gate.read_file(rd.RECORD, "readiness record"), "readiness record")
BASE = copy.deepcopy(RECORD)
BASE["pins"].update(dict.fromkeys(key for key in OPTIONAL if key != "gamedays_sha256"),
                   runbooks_sha256=hashlib.sha256(EMPTY_INDEX).hexdigest())
for gate_entry in BASE["gates"].values():
    gate_entry["lifted"] = False
CONTRADICTED = [name for name in GATES if name not in UNJUDGED]
CYCLES = "warm-cycle-histories-judge-four-verdicts-and-conserve-at-the-boundary"
FAILURE_CLASS_MAP = {
    "FC1": ["same-host-restart", "controller-reset", "process-kill", "deploy-restart"],
    "FC2": ["host-loss", "host-loss-multi-shard", "isolated-live-owner", "isolated-live-owner-fleet"],
    "FC3": ["observed-deposition"], "FC4": ["unknown-write"], "FC5": ["store-outage"], "FC6": ["az-loss-return"],
    "FC7": ["volume-impairment-hold"], "FC8": ["actual-volume-loss", "isolated-volume-loss", "correlated-volume-loss"],
    "FC9": ["owner-standby-loss"], "FC10": ["successor-death"], "FC11": ["retirement-request"],
    "FC12": ["partition-loss"]}
REQUIREMENT_ROWS = {"planned-handoff": "R5", "rollback-refusal": "R6", "control-plane-outage": "R2",
                    "reconciler-stop": "R2", "census-full": "R8", "attach-slots-exhausted": "R4", "power-loss": "R7",
                    "physical-hot-removal": "R7", "store-restore-reopen": "#120 R12"}


def edited(*edits):
    record = copy.deepcopy(BASE)
    for edit in edits:
        edit(record)
    return record


def drop_class(name):
    """An edit that removes class row `name` and the items that name it."""
    def edit(record):
        record["classes"].pop(name)
        record["items"] = [i for i in record["items"] if i["class"] != name]
    return edit


def source(name, kind):
    """An edit that adds a readiness source `name` of `kind`."""
    def edit(record):
        record["sources"][name] = {"kind": kind, "owner": "#290", "evidence": f"a {kind} receipt"}
    return edit


def cite(cls, kind, *cites):
    """An edit that drops any exclusion of `kind` from class `cls` and makes it cite `cites` under `kind`."""
    def edit(record):
        record["classes"][cls]["excluded"].pop(kind, None)
        record["classes"][cls]["evidence"].setdefault(kind, []).extend(cites)
    return edit


def lift(name):
    return edited(lambda r: r["gates"][name].update(lifted=True))


def item(record, name):
    """Item `name` of `record`."""
    return next(i for i in record["items"] if i["id"] == name)


def sha(data):
    return hashlib.sha256(data).hexdigest()


def header(effect=b"| Highest effect and overlays | REVERSIBLE |\n", names=None):
    """The header table of a runbook in the README's form, its effect row as the bytes `effect` and its other rows
    named `names` (rd.HEADER_ROWS without the effect row unless given), in order."""
    names = [name for name in rd.HEADER_ROWS if name != rd.EFFECT] if names is None else names
    at = rd.HEADER_ROWS.index(rd.EFFECT)
    rows = [f"| {name} | x |\n".encode() for name in names]
    return b"| Row | Content |\n| --- | --- |\n" + b"".join(rows[:at]) + effect + b"".join(rows[at:])


# A runbook whose header states a mild effect over plain text, with the anchors of two slugs: the rung rule holds
# an entry of it only for what the alarm catalog asks.
MILD_BODY = b"# Hold\n\n" + header() + b'\n<a id="rb-hold-device"></a>\n<a id="rb-hold-store"></a>\n'


def rested(*parts):
    """The digest an entry records over runbook bytes and the README sections it links: the SHA-256 of the parts'
    SHA-256 digests."""
    return sha(b"".join(hashlib.sha256(part).digest() for part in parts))


WAIVED = ["rollback-refusal-retention", "correlated-volume-loss-retention"]
CONTAINMENT = ["host-loss-containment", "same-host-restart-containment", "controller-reset-containment",
               "process-kill-containment", "actual-volume-loss-containment", "isolated-volume-loss-containment",
               "correlated-volume-loss-containment"]
STANDING = ("this check holds no inventory of operator actions, so the coverage of operator procedures (item "
            "operator-procedures) is judged outside it")


class Check(unittest.TestCase):
    def refused(self, record, message, ctx=None):
        with self.assertRaises(rd.Refusal) as caught:
            rd.check(record, ctx or CTX)
        self.assertIn(message, str(caught.exception))

    def admitted(self, name, ctx):
        report = rd.check(lift(name), ctx)
        self.assertNotIn(name, report["gates"], name)
        self.assertNotIn(name, report["open"], name)
        self.assertEqual(report["verdict"], "NOT READY")

    def test_the_base_record_lists_every_gate_open_and_reads_not_ready(self):
        report = rd.check(BASE, CTX)
        self.assertEqual(report["gates"], list(GATES))
        self.assertEqual(report["verdict"], "NOT READY")
        reasons = {"end-contract": ["1 cases of obligation preserve-p4-retention-proposed stay blocked in "
                                    "verification/quint/expected.json"],
                   "store-qualification": [f"acceptance.py check lists the store gate {STORE!r}"],
                   "real-path": [*(f"{HIT}{item}" for item in HIT_OPEN), PLATFORM],
                   "suffix-damage": [f"preservation {OBLIGATION} is unqualified"],
                   "platform-row": [PLATFORM],
                   "acceptance": ["acceptance.py check lists 2 open gates, so no receipt is accepted"],
                   "trace-replay": ["the acceptance record lists trace-replay as an unrun domain"],
                   "monitors": [f"pin alarms_sha256 is null, so the record pins no {ALARMS}",
                                "the alarm catalog is absent, so the alarm cross-check is skipped"],
                   "runbooks": ["the runbook index holds no entry",
                                "the alarm catalog is absent, so no runbook slug is checked", STANDING],
                   "hardware-multi-shard": [PLATFORM, "#255 defers the multi-shard hardware cells"],
                   "fis-multi-attach": [PLATFORM, "#255 defers the two-role fault-injection episode"],
                   "authority": ["authority role launch is null", "authority role risk is null",
                                 *(f"item {name} reads not applicable with no approver: " for name in WAIVED)],
                   "evidence-age": [f"POLICY UNDEFINED: item {i['id']} has a null max_age_days"
                                    for i in RECORD["items"]]}
        self.assertEqual(list(report["open"]), CONTRADICTED)
        for name, prefixes in reasons.items():
            self.assertEqual(len(report["open"][name]), len(prefixes), (name, report["open"][name]))
            for index, prefix in enumerate(prefixes):
                why = report["open"][name][index]
                self.assertTrue(why.startswith(prefix), (name, why))
        self.assertTrue(report["open"]["gamedays"][0].startswith("GD-1 is blocked: a staging environment"))
        self.assertEqual(report["open"]["budgets"][0], "budget planned-handoff-dark-time is null")
        self.assertEqual(report["alarm_cross_check"], "skipped: the alarm catalog is absent")
        self.assertEqual({fc: sorted(rows) for fc, rows in report["failure_classes"].items()},
                         {fc: sorted(rows) for fc, rows in FAILURE_CLASS_MAP.items()})
        self.assertEqual(report["unmapped"], {})
        classes = report["classes"]
        self.assertEqual({name: row["requirement"] for name, row in classes.items() if row["failure_class"] is None},
                         REQUIREMENT_ROWS)
        own = {"failure_class": "FC2", "requirement": None, "delegated": None, "excluded": [],
               "open": [k for k in rd.KINDS if k != "staging"]}
        self.assertEqual(classes["host-loss-multi-shard"], own)
        self.assertEqual(classes["correlated-volume-loss"], {**own, "failure_class": "FC8", "excluded": ["staging"]})
        self.assertEqual(classes["isolated-volume-loss"], {**own, "failure_class": "FC8", "excluded": ["staging"]})
        self.assertEqual(classes["isolated-live-owner-fleet"]["open"], ["simulation", "rehearsal", "review"])
        self.assertEqual(classes["isolated-live-owner"]["open"], [])
        self.assertEqual(classes["power-loss"]["excluded"], list(rd.KINDS))
        self.assertEqual((classes["planned-handoff"]["failure_class"], classes["planned-handoff"]["requirement"]),
                         (None, "R5"))
        self.assertEqual(classes["store-restore-reopen"]["requirement"], "#120 R12")
        self.assertEqual(classes["controller-reset"], {"failure_class": "FC1", "requirement": None,
                                                       "delegated": "acceptance", "open": [],
                                                       "excluded": ["staging", "rehearsal", "review"],
                                                       "unrun": ["model", "store"]})
        self.assertEqual(classes["host-loss"]["unrun"], ["store"])

    def test_the_live_repository_checks_and_reads_not_ready(self):
        self.assertEqual(list(RECORD["gates"]), list(GATES))
        self.assertLessEqual({ROW, X86}, set(LIVE["document"]["platforms"]))
        report = rd.check(RECORD, LIVE)
        self.assertEqual(report["gates"], [name for name in GATES if not RECORD["gates"][name]["lifted"]])
        self.assertEqual(report["verdict"], "NOT READY")
        self.assertTrue(RECORD["pins"]["gamedays_sha256"] and RECORD["pins"]["runbooks_sha256"])
        quint = rd.parse(gate.read_file(ROOT / "verification/quint/expected.json", "Quint manifest"), "Quint manifest")
        catalog = rd.parse(gate.read_file(ROOT / "verification/obligations.json", "catalog"), "catalog")
        row = next(r for r in catalog["records"] if r["id"] == "preserve-p4-retention-proposed")
        cases = [*row["tests"], *(control["test"] for control in row["controls"])]
        self.assertGreater(len(cases), len(row["tests"]))
        self.assertEqual(LIVE["end_cases"], cases)
        self.assertEqual("end-contract" in report["open"], any(case in quint.get("blocked", {}) for case in cases))
        document = LIVE["document"]
        q = document["qualification"]
        real_path = report["open"]["real-path"]
        for row, disposition in document["profiles"][q["profile"]]["platforms"].items():
            self.assertEqual(f"{HIT}platform row {row} is unsupported" in real_path,
                             disposition == "runs" and not document["platforms"][row]["supported"], row)
        self.assertEqual(any(why.startswith(f"{HIT}preservation {OBLIGATION} is unqualified") for why in real_path),
                         not q["preservation"]["qualified"])
        self.assertTrue(any(why.startswith(f"{HIT}recovery is blocked: ") for why in real_path), real_path)

    def test_a_gate_dropped_added_or_reshaped_is_refused(self):
        self.refused(edited(lambda r: r["gates"].pop("runbooks")), "gates are not")
        self.refused(edited(lambda r: r["gates"].update(extra={"owner": "x", "lifts_when": "y", "lifted": False})),
                     "gates are not")
        self.refused(edited(lambda r: r["gates"].update(runbooks=r["gates"].pop("runbooks"))), "in order")
        for edit in (lambda g: g.pop("owner"), lambda g: g.update(lifted="no"), lambda g: g.update(owner=""),
                     lambda g: g.update(lifts_when=""), lambda g: g.update(owner="   "),
                     lambda g: g.update(lifts_when="\n"), lambda g: g.update(extra=1)):
            self.refused(edited(lambda r, edit=edit: edit(r["gates"]["runbooks"])), "gate runbooks is not")

    def test_a_lift_the_repository_evidence_contradicts_is_refused(self):
        for name in CONTRADICTED:
            self.refused(lift(name), f"gate {name} is lifted while")
        self.refused(lift("store-qualification"),
                     f"gate store-qualification is lifted while acceptance.py check lists the store gate {STORE!r}")
        self.refused(lift("acceptance"), "gate acceptance is lifted while acceptance.py check lists 1 open gates",
                     state(acceptance_gates=["another acceptance gate"]))

    def test_a_lift_is_admitted_once_the_evidence_that_contradicted_it_is_gone(self):
        supported = {ROW}
        cases = {"end-contract": state(end_blocked=False), "store-qualification": state(acceptance_gates=["a gate"]),
                 "acceptance": state(acceptance_gates=[]), "trace-replay": state(replayed=True),
                 "suffix-damage": state(preserved=True), "platform-row": state(supported=supported),
                 "real-path": state(**CLEAR)}
        for name, ctx in cases.items():
            self.admitted(name, ctx)

    def test_each_hardware_gate_keeps_its_own_contradiction_on_a_supported_row(self):
        ctx = state(**CLEAR)
        self.refused(lift("hardware-multi-shard"), "#255 defers the multi-shard hardware cells", ctx)
        self.refused(lift("fis-multi-attach"), "#255 defers the two-role fault-injection episode", ctx)
        self.refused(lift("real-path"), f"gate real-path is lifted while {PLATFORM}", state(hit_open=(), runs={ROW}))
        for item in HIT_OPEN:
            ctx = state(**{**CLEAR, "hit_open": (item,)})
            self.assertEqual(rd.check(BASE, ctx)["open"]["real-path"], [f"{HIT}{item}"], item)
            self.refused(lift("real-path"), f"gate real-path is lifted while {HIT}{item}", ctx)
        pending = state(**{**CLEAR, "runs": ()})
        self.assertEqual(rd.check(BASE, pending)["open"]["real-path"],
                         ["profile hit-gate reads runs on no supported aarch64-r8gb-* row"])
        self.refused(lift("real-path"), "gate real-path is lifted while profile hit-gate reads runs on no", pending)
        undeclared = state(**{**CLEAR, "hit_open": ("the recovery manifest declares no n_max",)})
        why = f"{HIT}the recovery manifest declares no n_max"
        self.assertEqual(rd.check(BASE, undeclared)["open"]["real-path"], [why])
        self.refused(lift("real-path"), f"gate real-path is lifted while {why}", undeclared)
        self.assertLessEqual({ROW, ROW_8X}, set(LIVE["document"]["platforms"]))
        self.admitted("real-path", state(hit_open=(), runs={ROW}, supported={ROW, ROW_8X}))

    def test_a_row_counts_only_with_its_prefix_its_machine_and_supported(self):
        for ctx in (state(supported={X86}), state(supported={ROW}, machines={ROW: "x86_64"}),
                    state(supported={X86}, machines={X86: "aarch64"})):
            report = rd.check(BASE, ctx)
            for name in HARDWARE:
                self.assertIn(PLATFORM, report["open"][name], name)
                self.refused(lift(name), f"gate {name} is lifted while", ctx)

    def test_a_lift_the_repository_holds_no_evidence_for_leaves_the_gate_off_the_open_list(self):
        for name in UNJUDGED:
            self.admitted(name, CTX)

    def test_a_pin_other_than_the_committed_bytes_is_refused(self):
        for key, path in (("acceptance_sha256", "verification/measurement/acceptance.json"),
                          ("hardware_profiles_sha256", "scripts/hardware-profiles.json"),
                          ("fis_profiles_sha256", "scripts/fis-profiles.json")):
            def off(r, key=key):
                value = r["pins"][key]
                r["pins"][key] = value[:-1] + ("0" if value[-1] != "0" else "1")
            self.refused(edited(off), f"pin {key} is not the SHA-256 of {path}")
            self.refused(edited(lambda r, key=key: r["pins"].update({key: None})), f"pin {key} is null")
        self.refused(edited(lambda r: r["pins"].pop("alarms_sha256")), "pins are not")
        self.refused(edited(lambda r: r["pins"].update(extra_sha256=None)), "pins are not")

    def test_a_null_pin_is_an_open_item_and_never_a_match(self):
        catalog = b'{"rows": []}'
        present = state(files={"alarms_sha256": catalog})
        self.assertEqual(rd.check(BASE, present)["open"]["monitors"][0],
                         f"pin alarms_sha256 is null, so the record pins no {ALARMS} although the file exists")
        record = edited(lambda r: r["pins"].update(alarms_sha256=hashlib.sha256(catalog).hexdigest()))
        self.assertEqual(rd.check(record, present)["open"]["monitors"], ["the alarm catalog holds no row",
                                                                          rd.STANDING["monitors"]])
        lifted = copy.deepcopy(record)
        lifted["gates"]["monitors"]["lifted"] = True
        self.refused(lifted, "gate monitors is lifted while the alarm catalog holds no row", present)
        one = alarm_catalog(("a1", "ticket", SLUG))
        lifted["pins"]["alarms_sha256"] = hashlib.sha256(one).hexdigest()
        report = rd.check(lifted, state(files={"alarms_sha256": one}))
        self.assertNotIn("monitors", report["gates"])
        self.assertNotIn("monitors", report["open"])
        for basis in (None, {}):
            row = json.dumps({"rows": [{"id": "a1", "severity": "ticket", "runbook": SLUG,
                                        "basis": basis}]}).encode()
            lifted["pins"]["alarms_sha256"] = hashlib.sha256(row).hexdigest()
            self.refused(lifted, "gate monitors is lifted while alarm rows ['a1'] state no basis",
                         state(files={"alarms_sha256": row}))
        self.refused(record, f"pin alarms_sha256 names {ALARMS}, which is absent")
        self.refused(record, f"pin alarms_sha256 is not the SHA-256 of {ALARMS}", state(files={"alarms_sha256": b"[]"}))

    def test_a_lane_source_beside_the_delegated_acceptance_citation_has_two_homes(self):
        record = edited(cite("host-loss", "simulation", f"cycles:{CYCLES}"))
        self.refused(record, f"class host-loss cites cycles:{CYCLES}, whose receipt has two homes: the acceptance "
                     "record cites cycles")
        record = edited(source("fleet", "simulation"),
                        cite("host-loss-multi-shard", "simulation", "fleet:run-1", f"fleet:{CYCLES}"))
        self.refused(record, f"class host-loss-multi-shard cites fleet:{CYCLES}, whose receipt has two homes: the "
                     f"acceptance record cites {CYCLES}")
        self.refused(edited(source("cycles", "simulation")),
                     "are named like the acceptance record or one of its sources")
        self.refused(edited(source("acceptance", "model")), "are named like the acceptance record")

    def test_a_citation_under_another_kind_than_its_source_is_refused(self):
        record = edited(source("tabletop", "rehearsal"), cite("unknown-write", "staging", "tabletop:run-11"))
        self.refused(record, "class unknown-write cites rehearsal source tabletop under staging")
        record = edited(source("drill", "staging"), cite("host-loss-multi-shard", "hardware", "drill:run-2"))
        self.refused(record, "class host-loss-multi-shard cites staging source drill under hardware")
        record = edited(source("drill", "staging"), cite("successor-death", "staging", "drill:run-10"))
        row = rd.check(record, CTX)["classes"]["successor-death"]
        self.assertEqual((row["excluded"], row["open"]), ([], [k for k in rd.KINDS if k != "staging"]))
        record = edited(source("tabletop", "rehearsal"),
                        cite("az-loss-return", "rehearsal", "tabletop:run-5"),
                        cite("host-loss-multi-shard", "staging", "tabletop:run-11"))
        self.refused(record, "class host-loss-multi-shard cites rehearsal source tabletop under staging")

    def test_a_row_may_cite_every_kind(self):
        others = [k for k in rd.KINDS if k != "staging"]
        record = edited(*(source(f"{k}-drill", k) for k in others),
                        *(cite("census-full", k, f"{k}-drill:run-9") for k in others))
        row = rd.check(record, CTX)["classes"]["census-full"]
        self.assertEqual((row["open"], row["excluded"]), ([], []))

    def test_a_citation_list_is_distinct_and_non_empty_under_a_known_kind(self):
        self.refused(edited(lambda r: r["classes"]["census-full"]["evidence"].update(staging=[])),
                     "class census-full evidence is no distinct non-empty")
        twice = cite("census-full", "staging", "drill:run-9", "drill:run-9")
        self.refused(edited(source("drill", "staging"), twice), "class census-full evidence is no distinct non-empty")
        self.refused(edited(source("drill", "staging"), cite("census-full", "canary", "drill:run-9")),
                     "class census-full evidence is no distinct non-empty")

    def test_a_package_the_acceptance_record_judges_has_one_home(self):
        record = edited(source("recovery", "hardware"), cite("deploy-restart", "hardware", "recovery:run-1",
                                                             "recovery:CR-1"))
        self.refused(record, "class deploy-restart cites recovery:CR-1, whose receipt has two homes: the acceptance "
                     "record cites CR-1")
        for padded in ("recovery:CR-1 ", "recovery: CR-1", "recovery:CR-1\t"):
            record = edited(source("recovery", "hardware"), cite("deploy-restart", "hardware", padded))
            self.refused(record, f"class deploy-restart cites {padded!r}, which holds whitespace")
        record = edited(source("drill", "staging"), cite("census-full", "staging", "drill:run-9", "drill:run-9 "))
        self.refused(record, "class census-full cites 'drill:run-9 ', which holds whitespace")

    def test_a_row_of_its_own_that_names_a_failure_class_keeps_a_kind(self):
        def exclude_all(r):
            r["classes"]["deploy-restart"]["evidence"] = {}
            r["classes"]["deploy-restart"]["excluded"] = {k: {"reason": "not measured yet", "owner": "#255"}
                                                          for k in rd.KINDS}
        self.refused(edited(exclude_all), "class deploy-restart names FC1 and excludes every kind")

    def test_sources_are_cited_known_and_of_a_kind(self):
        self.refused(edited(source("drill", "staging")), "sources ['drill'] are cited by no class")
        self.refused(edited(source("drill", "canary"), cite("census-full", "staging", "drill:run-9")),
                     "source drill is not {kind, owner, evidence} with a kind of")
        self.refused(edited(cite("census-full", "staging", "drill:run-9")),
                     "class census-full cites drill:run-9, whose source drill is not in the source table")
        self.refused(edited(cite("census-full", "staging", "drill")), "which names no source and item")
        self.refused(edited(source("drill", "staging"), lambda r: r["sources"]["drill"].pop("owner"),
                            cite("census-full", "staging", "drill:run-9")),
                     "source drill is not {kind, owner, evidence}")
        for delegate in ("", " "):
            self.refused(edited(lambda r, d=delegate: r["classes"]["census-full"].update(delegated=d)),
                         "class census-full delegate is neither null nor a text")
        for field in ("owner", "evidence"):
            def blank(r, field=field):
                r["sources"]["drill"][field] = " "
            self.refused(edited(source("drill", "staging"), blank, cite("census-full", "staging", "drill:run-9")),
                         "source drill is not")
        self.refused(edited(source("drill", "staging"), lambda r: r["sources"]["drill"].update(extra=1),
                            cite("census-full", "staging", "drill:run-9")), "source drill is not")
        self.refused(edited(lambda r: r.update(sources=[])), "sources is no map of sources")
        self.refused(edited(cite("census-full", "staging", "drill: ")), "which names no source and item")

    def test_the_acceptance_record_is_cited_only_by_its_own_delegated_class(self):
        self.refused(edited(cite("census-full", "simulation", "acceptance:host-loss")),
                     "only a row delegated to the acceptance record cites it")
        self.refused(edited(lambda r: r["classes"]["host-loss"]["evidence"].update(model=["acceptance:process-kill"])),
                     "class host-loss is delegated to the acceptance record and cites anything but")
        self.refused(edited(lambda r: r["classes"]["host-loss"]["evidence"].pop("store")),
                     "cites anything but acceptance:host-loss under each of")
        self.refused(edited(cite("host-loss", "staging", "acceptance:host-loss")), "cites anything but "
                     "acceptance:host-loss under each of")
        self.refused(edited(lambda r: r["classes"]["host-loss"].update(delegated=None)),
                     "only a row delegated to the acceptance record cites it")

        def undelegate(r):
            r["classes"]["process-kill"].update(delegated=None, evidence={})
        self.refused(edited(undelegate), "the rows delegated to the acceptance record are not its classes")

        def rename(r):
            r["classes"]["host-loss-v2"] = r["classes"].pop("host-loss")
            r["classes"]["host-loss-v2"]["evidence"] = {k: ["acceptance:host-loss-v2"] for k in mf.EVIDENCE}
        self.refused(edited(rename), "class host-loss-v2 is delegated to the acceptance record, which holds no such "
                     "class")

    def test_a_delegated_row_names_the_failure_class_its_acceptance_class_evidences(self):
        def swap(r):
            r["classes"]["host-loss"]["failure_class"] = "FC8"
            r["classes"]["actual-volume-loss"]["failure_class"] = "FC2"
        self.refused(edited(swap), "class host-loss is delegated to the acceptance record, whose host-loss class "
                     "evidences FC2, and names FC8")
        self.refused(edited(lambda r: r["classes"]["process-kill"].update(failure_class="FC2")),
                     "whose process-kill class evidences FC1, and names FC2")
        self.refused(edited(lambda r: r["classes"]["process-kill"].update(failure_class=None, requirement="R2")),
                     "whose process-kill class evidences FC1, and names None")

    def test_the_failure_class_bindings_name_exactly_the_acceptance_classes(self):
        added = copy.deepcopy(CTX)
        added["acceptance"]["classes"]["torn-write"] = copy.deepcopy(added["acceptance"]["classes"]["process-kill"])

        def add(r):
            r["classes"]["torn-write"] = copy.deepcopy(r["classes"]["process-kill"])
            r["classes"]["torn-write"].update(failure_class=None, requirement="R7",
                                              evidence={k: ["acceptance:torn-write"] for k in mf.EVIDENCE})
        self.refused(edited(add), "readiness.py binds failure classes to the acceptance classes", added)
        removed = copy.deepcopy(CTX)
        removed["acceptance"]["classes"].pop("process-kill")
        self.refused(edited(lambda r: r["classes"].pop("process-kill")),
                     "readiness.py binds failure classes to the acceptance classes", removed)

    def test_a_row_delegated_to_named_owners_cites_nothing_and_excludes_every_kind(self):
        self.refused(edited(lambda r: r["classes"]["isolated-live-owner"]["excluded"].pop("model")),
                     "class isolated-live-owner is delegated to #148 and #137 and cites evidence or leaves a kind "
                     "unexcluded")
        self.refused(edited(source("drill", "staging"), cite("isolated-live-owner", "staging", "drill:run-2")),
                     "class isolated-live-owner is delegated to #148 and #137 and cites evidence")

        def kept(r):
            r["classes"]["isolated-live-owner"]["evidence"]["staging"] = ["gameday:GD-2"]
        self.refused(edited(kept), "class isolated-live-owner both cites and excludes ['staging']")

    def test_a_failure_class_keeps_a_row_that_can_hold_its_evidence(self):
        every = {k: {"reason": "graded elsewhere", "owner": "#255"} for k in rd.KINDS}
        self.refused(edited(lambda r: r["classes"]["observed-deposition"].update(delegated="blotter pull request 1999", excluded=every)),
                     "failure classes ['FC3'] are named only by rows that exclude every kind")

        def two(r):
            r["classes"]["observed-deposition"].update(delegated="blotter pull request 1999", excluded=copy.deepcopy(every))
            r["classes"]["observed-deposition-fleet"] = copy.deepcopy(r["classes"]["observed-deposition"])
        self.refused(edited(two), "failure classes ['FC3'] are named only by rows that exclude every kind")
        report = rd.check(edited(lambda r: r["classes"]["power-loss"].update(excluded=every, evidence={}),
                                 lambda r: r.update(items=[i for i in r["items"] if i["class"] != "power-loss"])), CTX)
        self.assertEqual(report["classes"]["power-loss"]["open"], [])

    def test_a_kind_is_cited_or_excluded_never_both(self):
        self.refused(edited(source("drill", "staging"),
                            lambda r: r["classes"]["actual-volume-loss"]["evidence"].update(staging=["drill:run-8"])),
                     "class actual-volume-loss both cites and excludes ['staging']")
        self.refused(edited(lambda r: r["classes"]["power-loss"]["excluded"]["staging"].pop("owner")),
                     "class power-loss exclusions are not a {reason, owner} of text per kind")
        for field in ("reason", "owner"):
            blank = edited(lambda r, f=field: r["classes"]["host-loss"]["excluded"]["staging"].update({f: "\t "}))
            self.refused(blank, "class host-loss exclusions are not a {reason, owner} of text per kind")
        self.refused(edited(lambda r: r["classes"]["power-loss"]["excluded"]["staging"].update(extra="x")),
                     "class power-loss exclusions are not")

        def typo(r):
            r["classes"]["deploy-restart"]["excluded"] = {k: {"reason": "graded elsewhere", "owner": "#255"}
                                                          for k in (*rd.KINDS, "canary")}
        self.refused(edited(typo), "class deploy-restart exclusions are not")

    def test_every_failure_class_is_named_or_explained(self):
        self.refused(edited(drop_class("successor-death")),
                     "failure classes ['FC10'] are named by no class row and explained by no unmapped entry")
        record = edited(drop_class("successor-death"),
                        lambda r: r["unmapped"].update(FC10="a successor death is judged under owner-standby-loss"))
        report = rd.check(record, CTX)
        self.assertEqual((report["failure_classes"]["FC10"], report["unmapped"]),
                         ([], {"FC10": "a successor death is judged under owner-standby-loss"}))
        self.refused(edited(drop_class("successor-death"), drop_class("partition-loss"),
                            lambda r: r["unmapped"].update(FC10="judged under owner-standby-loss")),
                     "failure classes ['FC12'] are named by no class row and explained by no unmapped entry")
        self.refused(edited(lambda r: r["unmapped"].update(FC10="judged elsewhere")),
                     "failure classes ['FC10'] are named by a class row and listed unmapped")
        self.refused(edited(lambda r: r["classes"]["successor-death"].update(failure_class="FC13")),
                     "class successor-death holds neither a failure class")
        self.refused(edited(lambda r: r["classes"]["census-full"].update(requirement=None)),
                     "class census-full holds neither a failure class")
        self.refused(edited(lambda r: r["classes"]["successor-death"].update(requirement="R5")),
                     "class successor-death holds neither a failure class")
        self.refused(edited(lambda r: r["classes"]["census-full"].update(requirement="R13")),
                     "class census-full holds neither a failure class")
        for reason in ("", " ", "\t"):
            self.refused(edited(drop_class("successor-death"), lambda r, why=reason: r["unmapped"].update(FC10=why)),
                         "unmapped is no reason per failure class")
        self.refused(edited(lambda r: r["unmapped"].update(FC13="x")), "unmapped is no reason per failure class")

    def test_the_parent_is_the_contract_the_acceptance_record_pins_and_the_plan(self):
        self.refused(edited(lambda r: r["parent"]["specification"].update(body_sha256="0" * 64)),
                     "parent specification is not #120")
        self.refused(edited(lambda r: r["parent"].update(digest="another digest")), "parent specification is not")
        self.refused(edited(lambda r: r["parent"]["plan"].update(issue="#120")), "parent plan is not #255")
        self.refused(edited(lambda r: r["parent"]["plan"].update(body_sha256="0" * 63)), "parent plan is not #255")
        self.refused(edited(lambda r: r["parent"]["plan"].update(extra=1)), "parent plan keys are not")
        self.refused(edited(lambda r: r["parent"]["plan"].pop("issue")), "parent plan keys are not")
        self.refused(edited(lambda r: r["parent"].pop("plan")), "parent keys are not")
        self.refused(edited(lambda r: r["parent"].update(extra=1)), "parent keys are not")

    def test_the_record_shape_kinds_and_version_are_fixed(self):
        self.refused(edited(lambda r: r.update(extra=1)), "keys are not")
        self.refused(edited(lambda r: r.update(version=0)), "record kind and version")
        self.refused(edited(lambda r: r.update(version=True)), "record kind and version")
        self.refused(edited(lambda r: r.update(record="acceptance")), "record kind and version")
        self.refused(edited(lambda r: r.update(version=1 << 64)), "record kind and version")
        self.assertEqual(rd.check(edited(lambda r: r.update(version=(1 << 64) - 1)), CTX)["verdict"], "NOT READY")
        self.refused(edited(lambda r: r["kinds"].reverse()), "kinds are not")
        self.refused(edited(lambda r: r["classes"]["census-full"].pop("meaning")), "class census-full keys")
        for meaning in ("", "  "):
            self.refused(edited(lambda r, m=meaning: r["classes"]["census-full"].update(meaning=m)),
                         "class census-full meaning is no text")
        self.refused(edited(lambda r: r.update(classes={})), "classes is no non-empty map of class rows")
        self.refused(edited(lambda r: r.update(classes=["census-full"])), "classes is no non-empty map of class rows")
        self.refused(edited(lambda r: r.update(unmapped=[])), "unmapped is no reason per failure class")
        self.refused(edited(lambda r: r["classes"]["census-full"].update(extra=1)), "class census-full keys")

    def test_a_container_of_another_json_type_is_refused_by_its_own_rule(self):
        def names(path):
            """An edit that replaces the object at `path` with the list of its keys."""
            def edit(r):
                for part in path[:-1]:
                    r = r[part]
                r[path[-1]] = list(r[path[-1]])
            return edit
        for edit, message in (
                (names(("pins",)), "pins are not"), (names(("gates",)), "gates are not"),
                (names(("gates", "runbooks")), "gate runbooks is not"),
                (names(("classes", "census-full")), "class census-full keys are not"),
                (names(("classes", "census-full", "evidence")), "class census-full evidence is no distinct"),
                (lambda r: r["classes"]["census-full"].update(excluded=["model"]),
                 "class census-full exclusions are not"),
                (names(("classes", "power-loss", "excluded", "staging")), "class power-loss exclusions are not"),
                (lambda r: r["sources"].update(drill=["kind", "owner", "evidence"]), "source drill is not"),
                (lambda r: item(r, "support-model").update(applicability=["not_applicable", "approver"]),
                 "item support-model applicability"),
                (lambda r: item(r, "support-model").update(requirement=5), "item support-model names no requirement"),
                (lambda r: r.update(items=5), "items are no list"), (names(("items", 0)), "items are no list"),
                (names(("floors",)), "floors are not"), (names(("waves",)), "waves are not"),
                (names(("authority",)), "authority is not the roles"), (names(("parent",)), "parent keys are not"),
                (names(("parent", "plan")), "parent plan keys are not")):
            self.refused(edited(edit), message)
        self.refused(list(BASE), "keys are not")

    def test_a_rule_names_what_it_refuses_before_a_later_rule_can(self):
        self.refused(edited(cite("census-full", "staging", ":run-9")), "which names no source and item")
        self.refused(edited(cite("census-full", "simulation", "cycles:run-9")),
                     "class census-full cites cycles:run-9, whose receipt has two homes: the acceptance record cites "
                     "cycles")
        self.refused(edited(lambda r: r.update(items=[])), "items are no list")
        self.refused(edited(lambda r: r.update(unmapped=dict.fromkeys(rd.FAILURE_CLASSES, "judged elsewhere"))),
                     "are named by a class row and listed unmapped")

        def swap(r):
            item(r, "end-contract")["source"], item(r, "suffix-damage")["source"] = (
                "gate:suffix-damage", "gate:end-contract")
        self.assertEqual(rd.ACTIVATION["end-contract"], rd.ACTIVATION["suffix-damage"])
        self.refused(edited(swap), "a gate source belongs to the activation floor item named for that gate")

    def test_class_and_source_names_are_lowercase_words_joined_by_hyphens(self):
        for key in ("", " successor-death", "successor-death ", "Successor-death", "successor_death",
                    "successor--death", "-successor-death", "successor-death-"):
            record = edited(lambda r, k=key: r["classes"].update({k: r["classes"].pop("successor-death")}))
            self.refused(record, f"names [{key!r}] are not lowercase words joined by hyphens")
        self.refused(edited(source("Game Day", "staging"), cite("census-full", "staging", "Game Day:run-9")),
                     "names ['Game Day'] are not lowercase words joined by hyphens")
        record = edited(source("Cycles", "simulation"), cite("host-loss-multi-shard", "simulation", "Cycles:run-1"))
        self.refused(record, "names ['Cycles'] are not lowercase words joined by hyphens")


class Context(unittest.TestCase):
    """The context judges the acceptance record, the hardware manifest and the Quint manifest from the bytes their
    digests name, and reads the always-pinned files before the acceptance context."""

    def judged(self, **changes):
        quint = (ROOT / "verification/quint/expected.json").read_bytes()
        return {"manifest_sha256": hashlib.sha256(LIVE["files"]["hardware_profiles_sha256"]).hexdigest(),
                "quint_sha256": hashlib.sha256(quint).hexdigest(), "document": {"judged": True},
                "catalog": {rd.END: {"tests": ["case-a", "case-b"],
                                     "controls": [{"test": "control-a"}, {"test": "control-b"}]}}, **changes}

    def context(self, files, judged, checked=(["gate-a", "gate-b"], ["unrun-a"])):
        with mock.patch.object(rd, "pinned_files", return_value=files), \
                mock.patch.object(rd.acc, "context", return_value=(judged, None)), \
                mock.patch.object(rd.acc, "check", return_value=checked) as check, \
                mock.patch.object(rd.gate, "check", return_value=["item-a", "item-b"]) as hit:
            return rd.context(None), check, hit

    def reading(self, quint):
        """Patch the Quint manifest's bytes to `quint`; every other file reads from disk."""
        read = rd.gate.read_file
        return mock.patch.object(rd.gate, "read_file",
                                 lambda path, name: quint if path == rd.acc.QUINT else read(path, name))

    def test_the_context_carries_the_evidence_of_the_bytes_it_pins(self):
        acceptance = copy.deepcopy(LIVE["acceptance"])
        acceptance["unrun"].pop("trace-replay", None)
        acceptance["unrun"]["only-in-these-bytes"] = "a domain the committed record lacks"
        files = {**LIVE["files"], "acceptance_sha256": json.dumps(acceptance).encode()}
        ctx, check, hit = self.context(files, self.judged())
        quint = rd.parse(gate.read_file(ROOT / "verification/quint/expected.json", "Quint manifest"), "Quint manifest")
        self.assertEqual(check.call_args.args[0], acceptance)
        self.assertEqual(hit.call_args.args, ({"judged": True}, {rd.END}))
        self.assertEqual(ctx["hit_gate_open"], ["item-a", "item-b"])
        self.assertEqual(ctx["acceptance"], acceptance)
        self.assertEqual(ctx["acceptance_gates"], ["gate-a", "gate-b"])
        self.assertEqual(ctx["quint_blocked"], quint["blocked"])
        self.assertEqual(ctx["end_cases"], ["case-a", "case-b", "control-a", "control-b"])
        self.assertEqual(ctx["document"], {"judged": True})
        self.assertIs(ctx["files"], files)
        self.assertEqual(ctx["root"], ROOT)

    def test_a_blocked_control_of_the_end_obligation_contradicts_the_end_contract_lift(self):
        quint = json.dumps({"blocked": {"control-b": "a provider premise no case establishes"}}).encode()
        with self.reading(quint):
            judged, *_ = self.context(dict(LIVE["files"]), self.judged(quint_sha256=hashlib.sha256(quint).hexdigest()))
        ctx = {**state(), "end_cases": judged["end_cases"], "quint_blocked": judged["quint_blocked"]}
        why = "1 cases of obligation preserve-p4-retention-proposed stay blocked in verification/quint/expected.json"
        self.assertEqual(rd.check(BASE, ctx)["open"]["end-contract"], [why])
        with self.assertRaises(rd.Refusal) as caught:
            rd.check(lift("end-contract"), ctx)
        self.assertIn(f"gate end-contract is lifted while {why}", str(caught.exception))

    def test_evidence_other_than_the_judged_bytes_is_refused(self):
        for changes, message in (({"manifest_sha256": "0" * 64}, "scripts/hardware-profiles.json changed"),
                                 ({"quint_sha256": "0" * 64}, "verification/quint/expected.json changed")):
            with self.assertRaises(rd.Refusal) as caught:
                self.context(dict(LIVE["files"]), self.judged(**changes))
            self.assertIn(message, str(caught.exception))
        def repeat(data, member):
            changed = data.decode().replace(member, f"{member} {member}", 1).encode()
            self.assertNotEqual(changed, data, member)
            return changed

        def refused(what, files, judged, quint=None):
            with self.reading(quint or (ROOT / "verification/quint/expected.json").read_bytes()), \
                    self.assertRaises(rd.FAULTS) as caught:
                self.context(files, judged)
            self.assertIn(f"{what} repeats an object key", str(caught.exception))

        acceptance = repeat(LIVE["files"]["acceptance_sha256"], '"record": "acceptance",')
        refused("acceptance record", {**LIVE["files"], "acceptance_sha256": acceptance}, self.judged())
        manifest = repeat(LIVE["files"]["hardware_profiles_sha256"], '"version": 1,')
        refused("hardware manifest", {**LIVE["files"], "hardware_profiles_sha256": manifest},
                self.judged(manifest_sha256=hashlib.sha256(manifest).hexdigest()))
        quint = (ROOT / "verification/quint/expected.json").read_bytes().replace(b"{", b'{"java": {},', 1)
        refused("Quint manifest", dict(LIVE["files"]), self.judged(quint_sha256=hashlib.sha256(quint).hexdigest()),
                quint)
        gamedays = repeat(LIVE["files"]["gamedays_sha256"], '"version": 1,')
        refused("game-day catalog", {**LIVE["files"], "gamedays_sha256": gamedays}, self.judged())

    def test_an_absent_always_pinned_file_is_refused_before_the_acceptance_context(self):
        absent = {**rd.PINS, "fis_profiles_sha256": ("scripts/absent-fis-profiles.json", None)}
        with mock.patch.object(rd, "PINS", absent), \
                mock.patch.object(rd.acc, "context", side_effect=AssertionError("acceptance context built")), \
                self.assertRaises(rd.Refusal) as caught:
            rd.context(None)
        self.assertIn("scripts/absent-fis-profiles.json", str(caught.exception))

    def test_a_fault_injection_table_without_a_profiles_map_is_refused_before_the_acceptance_context(self):
        for table, message in ((b'{"profiles": "fis-pause"}',
                                "scripts/fis-profiles.json holds no profiles map of profile objects"),
                               (b'{"profiles": ["fis-pause"]}', "holds no profiles map of profile objects"),
                               (b'{"profiles": {"fis-pause": 1}}', "holds no profiles map of profile objects"),
                               (b'{"profiles": {"fis-pause": {}, "fis-stop": 1}}',
                                "holds no profiles map of profile objects"),
                               (b'[]', "holds no profiles map of profile objects"),
                               (b'{"profiles": {}, "profiles": {}}', "fault-injection profiles repeats an object key")):
            files = {**LIVE["files"], "fis_profiles_sha256": table}
            with mock.patch.object(rd, "pinned_files", return_value=files), \
                    mock.patch.object(rd.acc, "context", side_effect=AssertionError("acceptance context built")), \
                    self.assertRaises(rd.Refusal) as caught:
                rd.context(None)
            self.assertIn(message, str(caught.exception))

ANCHOR = {"path": "scripts/readiness.py", "symbol": "def check"}
RUNBOOK = "docs/runbooks/failover/hold-device.md"
SLUG = "RB-hold-device"


def alarm_catalog(*rows):
    """Alarm catalog bytes holding `rows`, each (id, severity, runbook slug), with one derived number each."""
    return json.dumps({"record": "failover-alarms", "rows": [
        {"id": a, "severity": severity, "runbook": slug, "basis": {"window.reports": "derived"}}
        for a, severity, slug in rows]}).encode()


ACTION = {**ANCHOR, "sha256": hashlib.sha256((ROOT / ANCHOR["path"]).read_bytes()).hexdigest()}


def indexed(entries, sections=()):
    """Runbook index bytes holding `entries` and the README sections list `sections`."""
    return json.dumps({**rd.INDEX, "sections": list(sections), "entries": list(entries)}).encode()


def entry(slug=SLUG, /, **changes):
    """A DRAFT runbook index entry for `slug` over the fixture runbook whose action anchor resolves."""
    value = {"id": slug, "file": RUNBOOK, "kind": "procedure", "actions": [{**ANCHOR, "sha256": None}],
             "alarms": [], "status": "DRAFT", "verified_sha256": None, "verified_revision": None, "rungs": [],
             "paths": [], "limitations": [], "rehearsal": None}
    value.update(changes)
    return value


def rehearsed(body, **rehearsal):
    """Changes that mark an entry VERIFIED over runbook bytes `body` and the action source's bytes, rehearsed by a
    non-author over both anchors of the fixture runbook."""
    return {"status": "VERIFIED", "verified_sha256": hashlib.sha256(body).hexdigest(), "verified_revision": "c" * 40,
            "actions": [dict(ACTION)], "rungs": ["tabletop"], "paths": ["rb-hold-device", "rb-hold-store"],
            "rehearsal": {
                "record_sha256": "d" * 64, "executor": "operator-b", "author": "operator-a", "date": "2026-11-21",
                "result": "MET", **rehearsal}}


class Items(unittest.TestCase):
    refused = Check.refused

    def test_an_item_with_no_criterion_is_refused(self):
        for criterion in ("", "  "):
            self.refused(edited(lambda r, c=criterion: item(r, "support-model").update(criterion=c)),
                         "item support-model has no criterion")
        self.refused(edited(lambda r: item(r, "support-model").pop("criterion")), "items are no list")

    def test_a_null_max_age_prints_policy_undefined_under_evidence_age(self):
        def aged(r):
            for i in r["items"]:
                i["max_age_days"] = 30
        report = rd.check(edited(aged), CTX)
        self.assertNotIn("evidence-age", report["open"])
        report = rd.check(edited(aged, lambda r: item(r, "alarm-basis").update(max_age_days=None)), CTX)
        self.assertEqual(report["open"]["evidence-age"], ["POLICY UNDEFINED: item alarm-basis has a null max_age_days"])
        self.refused(edited(lambda r: r["gates"]["evidence-age"].update(lifted=True)), "gate evidence-age is lifted "
                     "while POLICY UNDEFINED")
        self.refused(edited(lambda r: item(r, "alarm-basis").update(max_age_days=0)), "item alarm-basis "
                     "max_age_days")

    def approve(self, r):
        for i in r["items"]:
            if i["applicability"] != "applicable":
                i["applicability"]["approver"] = "the owner"

    def test_every_authority_role_is_null_and_an_unset_role_keeps_the_gate_open(self):
        self.assertEqual(RECORD["authority"], {"launch": None, "risk": None})
        report = rd.check(edited(self.approve, lambda r: r["authority"].update(launch="launch-authority")), CTX)
        self.assertEqual(report["open"]["authority"], ["authority role risk is null"])
        roles = edited(self.approve, lambda r: r["authority"].update(launch="launch-authority", risk="risk-authority"),
                       lambda r: r["gates"]["authority"].update(lifted=True))
        self.assertNotIn("authority", rd.check(roles, CTX)["gates"])
        self.refused(edited(lambda r: r["authority"].update(extra=None)), "authority is not the roles")
        self.refused(edited(lambda r: r["authority"].update(launch=" ")), "authority is not the roles")
        one = edited(self.approve, lambda r: r["authority"].update(launch="release-board", risk=" Release-Board"))
        self.assertEqual(rd.check(one, CTX)["open"]["authority"], [
            "authority roles launch and risk name one role, and the launch authority is never the only accepter of "
            "the residual risk"])

    def test_a_not_applicable_item_is_reported_and_stays_open_until_approved(self):
        report = rd.check(BASE, CTX)
        self.assertEqual(list(report["not_applicable"]), WAIVED)
        self.assertEqual(report["not_applicable"]["rollback-refusal-retention"]["approver"], None)
        for name in ("census-full-retention", "attach-slots-exhausted-retention"):
            self.assertNotIn(name, report["not_applicable"])
        def roles(r):
            r["authority"].update(launch="launch-authority", risk="risk-board")
        approved = rd.check(edited(self.approve, roles), CTX)
        self.assertNotIn("authority", approved["open"])
        self.assertEqual(approved["not_applicable"]["rollback-refusal-retention"]["approver"], "the owner")
        pending = edited(self.approve, roles,
                         lambda r: item(r, "rollback-refusal-retention")["applicability"].update(approver=None))
        self.assertEqual(rd.check(pending, CTX)["open"]["authority"], [
            "item rollback-refusal-retention reads not applicable with no approver: no shard recovers in this "
            "scenario, so it has no retained set to keep"])
        pending["gates"]["authority"]["lifted"] = True
        self.refused(pending, "gate authority is lifted while item rollback-refusal-retention reads not applicable")

    def test_an_item_source_names_evidence_of_the_item_kind(self):
        self.refused(edited(lambda r: item(r, "route-monotonic").update(kind="model")),
                     "item route-monotonic cites record client-route-high-water of job workspace, which is no model")
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source="record:no-such-record")),
                     "which the catalog lacks")
        cited = "takeover-history-preserves-the-retained-set"
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source=f"record:{cited}")),
                     f"item route-monotonic cites {cited}, whose receipt has two homes")
        self.refused(edited(lambda r: item(r, "hit-latency").update(kind="staging")), "a hit-gate or fault")
        self.refused(edited(lambda r: item(r, "fis-pause").update(source="fis:fis-unknown")),
                     "a hit-gate or fault")
        self.refused(edited(lambda r: item(r, "support-model").update(kind="staging")),
                     "item support-model cites a reviewer but is of kind staging")
        self.refused(edited(lambda r: item(r, "alarm-controls").update(kind="review", source="hit-gate")),
                     "is a review item whose source 'hit-gate' is a machine receipt")
        self.refused(edited(lambda r: item(r, "host-loss-containment").update(
            source="acceptance:process-kill/containment")),
                     "an acceptance item reads one acceptance kind cell of its own delegated class")
        self.refused(edited(lambda r: item(r, "host-loss-safety").update(source="acceptance:process-kill/safety")),
                     "item host-loss-safety is a safety floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/safety or is an open gap")
        self.refused(edited(lambda r: item(r, "host-loss-safety").update(source="record:client-route-high-water")),
                     "item host-loss-safety is a safety floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/safety or is an open gap, and cites record:client-route-high-water")
        self.assertIn("host-loss-safety", rd.check(edited(lambda r: item(r, "host-loss-safety").update(source=None)),
                                                    CTX)["gaps"])
        opened = edited(lambda r: r["classes"]["host-loss"]["excluded"].pop("rehearsal"),
                        lambda r: item(r, "host-loss-containment").update(kind="rehearsal"))
        self.refused(opened, "item host-loss-containment cites acceptance:host-loss/containment: an acceptance item "
                     "reads one acceptance kind cell of its own delegated class")
        self.refused(edited(lambda r: item(r, "census-full-safety").update(source="acceptance:census-full/safety")),
                     "item census-full-safety cites acceptance:census-full/safety: an acceptance item reads one "
                     "acceptance kind cell of its own delegated class")
        self.refused(edited(lambda r: item(r, "host-loss-containment").update(source="acceptance:x/containment")),
                     "an acceptance item reads one acceptance kind cell")
        self.refused(edited(lambda r: item(r, "host-loss-containment").update(source="acceptance:host-loss/health")),
                     "an acceptance item reads one acceptance kind cell")
        self.refused(edited(lambda r: item(r, "actual-volume-loss-safety").update(
            source="acceptance:actual-volume-loss/safety")), "a cell the acceptance record cites nothing in")
        self.refused(edited(lambda r: item(r, "runbook-coverage").update(source="runbook:RB-missing")),
                     "a runbook item is a rehearsal of an index entry")
        self.refused(edited(lambda r: item(r, "end-contract").update(source="gate:no-gate")), "which is no gate")
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source="lane:x")), "names no source")

    def test_a_record_source_reads_its_job_kind(self):
        sweep = "sweep-seqlock-accepts-only-coherent-copies"
        self.assertIn("route-monotonic", rd.check(edited(lambda r: item(r, "route-monotonic").update(
            kind="model", source=f"record:{sweep}")), CTX)["domains"]["overload-and-client-behavior"])
        self.refused(edited(lambda r: item(r, "route-monotonic").update(source=f"record:{sweep}")),
                     f"item route-monotonic cites record {sweep} of job sweep, which is no simulation evidence")
        miri = "miri-arena-rollback-releases-once"
        self.refused(edited(lambda r: item(r, "route-monotonic").update(kind="model", source=f"record:{miri}")),
                     f"item route-monotonic cites record {miri} of job miri, which is no model evidence")

    def test_each_lane_job_reads_as_model_or_simulation_evidence(self):
        kinds = {**dict.fromkeys(("quint", "tlc", "kani", "verus", "loom", "genmc", "rc11", "sweep"), "model"),
                 **dict.fromkeys(("workspace", "long-run", "campaigns", "search", "search-nightly"), "simulation")}
        ctx = {**CTX, "catalog": {**CTX["catalog"], **{f"lane-{job}": {"job": job} for job in kinds}}}
        for job, kind in kinds.items():
            other = "simulation" if kind == "model" else "model"
            with self.subTest(job):
                cited = edited(lambda r, kind=kind, job=job: item(r, "route-monotonic").update(
                    kind=kind, source=f"record:lane-{job}"))
                self.assertIn("route-monotonic", rd.check(cited, ctx)["domains"]["overload-and-client-behavior"])
                item(cited, "route-monotonic")["kind"] = other
                self.refused(cited, f"item route-monotonic cites record lane-{job} of job {job}, which is no {other} "
                             "evidence", ctx)

    def test_a_gate_source_belongs_to_the_activation_item_of_that_gate_and_kind(self):
        def swap(r):
            item(r, "real-path")["source"], item(r, "store-qualification")["source"] = (
                "gate:store-qualification", "gate:real-path")
        self.refused(edited(swap), "a gate source belongs to the activation floor item named for that gate")
        for name, kind in (("end-contract", "store"), ("store-qualification", "review"), ("real-path", "rehearsal"),
                           ("suffix-damage", "hardware")):
            self.refused(edited(lambda r, n=name, k=kind: item(r, n).update(kind=k)), f"item {name} ")
        self.refused(edited(lambda r: item(r, "wave-authorization").update(source="gate:deploy-gate")),
                     "item wave-authorization cites gate:deploy-gate: a gate source belongs to the activation floor")
        self.refused(edited(lambda r: item(r, "suffix-damage").update(source=None)),
                     "the activation floor is not the items of gates")
        self.refused(edited(lambda r: item(r, "suffix-damage").update(floor=None)),
                     "item suffix-damage cites gate:suffix-damage: a gate source belongs to the activation floor")

    def test_the_floors_cover_activation_safety_retention_the_wave_halt_and_the_safety_alarms(self):
        report = rd.check(BASE, CTX)
        self.assertEqual(sorted(report["floors"]["activation"]),
                         ["end-contract", "real-path", "store-qualification", "suffix-damage"])
        self.assertEqual(report["floors"]["wave-halt"], ["wave-halt"])
        self.assertEqual(sorted(report["floors"]["safety-alarms"]),
                         ["safety-alarm-routing-production", "safety-alarm-routing-staging"])
        self.assertIn("host-loss-safety", report["floors"]["safety"])
        self.assertNotIn("actual-volume-loss-retention", report["floors"]["retention"])
        self.refused(edited(lambda r: item(r, "census-full-safety").update(floor=None)),
                     "class census-full holds 0 safety floor items, not at least one and at most one per kind")
        self.refused(edited(lambda r: item(r, "census-full-retention").update(floor=None)),
                     "class census-full holds 0 retention floor items")
        self.refused(edited(lambda r: item(r, "host-loss-safety").update(source="acceptance:host-loss/retention")),
                     "item host-loss-safety is a safety floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/safety")
        cold = {"id": "actual-volume-loss-retention", "class": "actual-volume-loss", "floor": None,
                "source": "acceptance:actual-volume-loss/retention"}
        self.refused(edited(lambda r: r["items"].append({**item(r, "host-loss-retention"), **cold})),
                     "starts cold and claims no retention")
        doubled = {"floor": "retention", "class": "host-loss", "kind": "simulation", "source": None}
        self.refused(edited(lambda r: item(r, "support-model").update(doubled)),
                     "class host-loss holds 2 retention floor items, not at least one and at most one per kind")
        self.refused(edited(lambda r: item(r, "wave-halt").update(floor=None)),
                     "floors ['wave-halt'] hold no item")
        self.refused(edited(lambda r: item(r, "wave-halt").update(floor="halt")), "item wave-halt floor")
        self.refused(edited(lambda r: r["floors"].pop("wave-halt")), "floors are not")

    def test_the_halt_and_alarm_floors_hold_an_item_of_each_named_kind(self):
        self.refused(edited(lambda r: item(r, "safety-alarm-routing-production").update(floor=None)),
                     "the safety-alarms floor lacks ['safety-alarm-routing-production (review)']")
        self.refused(edited(lambda r: item(r, "safety-alarm-routing-production").update(floor=None),
                            lambda r: item(r, "operator-training").update(floor="safety-alarms")),
                     "the safety-alarms floor lacks ['safety-alarm-routing-production (review)']")
        self.refused(edited(lambda r: item(r, "wave-halt").update(floor=None),
                            lambda r: item(r, "safety-alarm-routing-staging").update(floor="wave-halt")),
                     "the wave-halt floor lacks ['wave-halt (staging)']")
        extra = edited(lambda r: item(r, "deploy-gate-table").update(floor="wave-halt"))
        self.assertIn("deploy-gate-table", rd.check(extra, CTX)["floors"]["wave-halt"])
        self.refused(edited(lambda r: item(r, "safety-alarm-routing-staging").update(floor=None)),
                     "the safety-alarms floor lacks ['safety-alarm-routing-staging (staging)']")

    def test_two_kinds_share_one_class_floor(self):
        staged = {**item(RECORD, "census-full-safety"), "id": "census-full-safety-staging", "kind": "staging"}
        report = rd.check(edited(lambda r: r["items"].append(dict(staged))), CTX)
        self.assertIn("census-full-safety", report["floors"]["safety"])
        self.assertIn("census-full-safety-staging", report["floors"]["safety"])

    def test_a_cold_class_holds_no_retention_item_and_a_warm_acceptance_class_keeps_its_own(self):
        cold = {**item(RECORD, "host-loss-multi-shard-retention"), "id": "actual-volume-loss-retention",
                "class": "actual-volume-loss", "source": None}
        self.refused(edited(lambda r: r["items"].append(dict(cold))), "class actual-volume-loss starts cold and "
                     "claims no retention, but holds retention floor items ['actual-volume-loss-retention']")
        waived = {"not_applicable": "asserted", "approver": None}
        for name in ("host-loss", "same-host-restart"):
            self.refused(edited(lambda r, n=name: item(r, f"{n}-retention").update(applicability=dict(waived))),
                         f"class {name} is a warm acceptance class, so its retention floor items")
        for name in ("census-full", "attach-slots-exhausted"):
            self.assertNotIn(f"{name}-retention", rd.check(BASE, CTX)["not_applicable"])
        self.refused(edited(lambda r: item(r, "host-loss-retention").update(source="record:client-route-high-water")),
                     "item host-loss-retention is a retention floor item of acceptance class host-loss, so it cites "
                     "acceptance:host-loss/retention or is an open gap, and cites record:client-route-high-water")

    def test_a_row_that_excludes_simulation_keeps_its_staging_safety_item_alone(self):
        def staged_only(r):
            r["classes"]["planned-handoff"]["excluded"]["simulation"] = {"reason": "judged in staging only",
                                                                         "owner": "#290"}
            r["items"] = [i for i in r["items"] if i["id"] != "planned-handoff-safety"]
            item(r, "planned-handoff-retention").update(kind="staging")
        report = rd.check(edited(staged_only), CTX)
        self.assertEqual(report["classes"]["planned-handoff"]["excluded"], ["simulation"])
        self.assertIn("planned-handoff-staging-safety", report["floors"]["safety"])

    def test_each_delegated_class_and_each_fleet_volume_loss_row_holds_a_containment_item(self):
        report = rd.check(BASE, CTX)
        self.assertEqual([i for i in report["domains"]["resilience-tests"] if i.endswith("-containment")], CONTAINMENT)
        for name in CONTAINMENT:
            self.assertNotIn(name, [i for held in report["floors"].values() for i in held])
        for cls in ("isolated-volume-loss", "correlated-volume-loss", "host-loss"):
            self.assertEqual(item(RECORD, f"{cls}-safety")["criterion"],
                             "the scenario keeps one owner per shard per tenure and loses no acknowledged invalidation")

    def test_an_applicable_item_holds_no_kind_its_class_excludes(self):
        self.refused(edited(lambda r: item(r, "security-review").update(**{"class": "host-loss"})),
                     "item security-review is an applicable review item of class host-loss, which excludes review")
        self.refused(edited(lambda r: item(r, "fis-pause").update(**{"class": "isolated-live-owner"})),
                     "item fis-pause is an applicable hardware item of class isolated-live-owner")
        waived = {"not_applicable": "the class excludes review", "approver": None}
        report = rd.check(edited(lambda r: item(r, "security-review").update(
            **{"class": "host-loss"}, applicability=waived)), CTX)
        self.assertIn("security-review", report["not_applicable"])

    def test_every_domain_holds_an_item_and_the_item_shape_is_fixed(self):
        self.refused(edited(lambda r: r.update(items=[i for i in r["items"] if i["domain"] != "security"])),
                     "domains ['security'] hold no item")
        self.refused(edited(lambda r: item(r, "support-model").update(domain="support")), "item support-model "
                     "domain")
        self.refused(edited(lambda r: r["items"].append(dict(r["items"][0]))), "item ids are no distinct texts")
        self.refused(edited(lambda r: item(r, "support-model").update(id=" ")), "item ids are no distinct texts")
        self.refused(edited(lambda r: r["floors"].update(safety=" ")), "floors are not")
        self.refused(edited(lambda r: item(r, "alarm-controls").update(kind="canary")),
                     "item alarm-controls kind 'canary' is none of")
        self.refused(edited(lambda r: item(r, "support-model").update(applicability="not applicable: no reason")),
                     "item support-model applicability")
        for invalidators in (["moon"], [" "], ["policy", "policy"], []):
            self.refused(edited(lambda r, v=invalidators: item(r, "support-model").update(invalidators=v)),
                         "item support-model invalidators")
        for owner in ("", " "):
            self.refused(edited(lambda r, o=owner: item(r, "support-model").update(gap_owner=o)),
                         "names no gap owner")
        self.refused(edited(lambda r: item(r, "support-model").update(requirement="R99")), "names no requirement")
        self.refused(edited(lambda r: item(r, "support-model").update(**{"class": "no-class"})),
                     "item support-model names no class row")
        report = rd.check(edited(lambda r: item(r, "vendor-escalation").update(
            applicability={"not_applicable": "the store service has no vendor", "approver": None})), CTX)
        self.assertIn("vendor-escalation", report["domains"]["dependencies"])

    def test_an_item_carries_every_invalidator_label_and_an_age_of_one_day(self):
        labels = ["revision", "manifest", "catalog", "runbook", "format", "incident", "guardrail", "policy"]
        report = rd.check(edited(lambda r: item(r, "support-model").update(invalidators=labels, max_age_days=1)), CTX)
        self.assertEqual(len(report["open"]["evidence-age"]), len(RECORD["items"]) - 1)
        self.assertFalse(any("item support-model " in why for why in report["open"]["evidence-age"]))

    def test_the_report_lists_each_applicable_item_with_no_source_as_a_gap_with_its_owner(self):
        gaps = rd.check(BASE, CTX)["gaps"]
        self.assertEqual(gaps["alarm-controls"], item(RECORD, "alarm-controls")["gap_owner"])
        self.assertEqual(set(gaps), {i["id"] for i in RECORD["items"]
                                     if i["source"] is None and i["applicability"] == "applicable"})
        for name in ("support-model", "wave-halt", "rollback-refusal-retention"):
            self.assertNotIn(name, gaps)
        self.assertIsNone(item(RECORD, "rollback-refusal-retention")["source"])

    def test_only_a_retention_floor_item_may_read_not_applicable(self):
        waived = {"not_applicable": "asserted", "approver": "someone"}
        for name in ("host-loss-safety", "suffix-damage", "wave-halt", "safety-alarm-routing-staging"):
            self.refused(edited(lambda r, name=name: item(r, name).update(applicability=waived)),
                         f"item {name} is a ")
        self.assertIn("census-full-retention", rd.check(BASE, CTX)["floors"]["retention"])

    def test_an_item_names_its_class_requirement_and_typed_fields(self):
        self.refused(edited(lambda r: item(r, "census-full-safety").update(requirement="R7")),
                     "item census-full-safety names R7, but its class census-full evidences R8")
        self.refused(edited(lambda r: item(r, "support-model").update(**{"class": ["x"]})),
                     "item support-model names no class row")
        self.refused(edited(lambda r: item(r, "support-model").update(source=5)),
                     "item support-model source is neither null nor a text")
        self.refused(edited(lambda r: item(r, "vendor-escalation").update(
            applicability={"not_applicable": "no vendor"})), "item vendor-escalation applicability")
        for waiver in ({"not_applicable": " ", "approver": None}, {"not_applicable": "no vendor", "approver": " "}):
            self.refused(edited(lambda r, w=waiver: item(r, "vendor-escalation").update(applicability=w)),
                         "item vendor-escalation applicability")

    def test_the_wave_plan_is_one_az_color_at_a_time_with_a_fixed_authorization(self):
        self.refused(edited(lambda r: r["waves"].update(unit="az")), "waves are not one az-color unit")
        self.refused(edited(lambda r: r["waves"]["authorization"].pop()), "waves are not one az-color unit")
        self.refused(edited(lambda r: r["waves"].update(order=[" "])), "waves are not one az-color unit")
        for order in ([], "ab", ["staging", " "], ["staging", "staging"]):
            self.refused(edited(lambda r, o=order: r["waves"].update(order=o)), "waves are not one az-color unit")
        self.refused(edited(lambda r: r["waves"].update(extra=1)), "waves are not one az-color unit")


class Runbooks(unittest.TestCase):
    refused = Check.refused

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-runbooks-")
        self.root = Path(self.temp.name).resolve()
        (self.root / RUNBOOK).parent.mkdir(parents=True)
        self.body = (b"# Hold on one impaired volume\n\n" + header()
                     + b'\n<a id="rb-hold-device"></a>\n\n## RB hold store\n')
        (self.root / "docs/x.md").write_bytes(self.body)
        (self.root / "docs/runbooks/failover/other.md").write_bytes(self.body)
        (self.root / RUNBOOK).write_bytes(self.body)

    def tearDown(self):
        self.temp.cleanup()

    def pair(self, *entries, alarms=None, record=BASE, pin_alarms=True, index=None, sections=()):
        """A record and a context over the index `entries` and README `sections` (or the index bytes `index`) and
        the alarm catalog bytes `alarms`, resolving under the temp root, the record pinning the bytes the context
        holds unless `pin_alarms` is false."""
        index = index if index is not None else indexed(entries, sections)
        files = {"runbooks_sha256": index, **({"alarms_sha256": alarms} if alarms is not None else {})}
        record = copy.deepcopy(record)
        record["pins"].update(runbooks_sha256=sha(index),
                              alarms_sha256=sha(alarms) if alarms is not None and pin_alarms else None)
        return record, state(files=files, root=self.root)

    def check(self, *entries, **pairing):
        return rd.check(*self.pair(*entries, **pairing))

    def refuse(self, message, *entries, **pairing):
        record, ctx = self.pair(*entries, **pairing)
        self.refused(record, message, ctx)

    def test_the_index_is_judged_from_the_bytes_its_pin_covers(self):
        slug = SLUG
        record, ctx = self.pair(entry())
        self.assertEqual(rd.check(record, ctx)["runbooks"], {slug: "DRAFT"})
        ctx["files"]["runbooks_sha256"] = indexed([entry(**rehearsed(self.body))])
        self.refused(record, "pin runbooks_sha256 is not the SHA-256 of docs/runbooks/failover/index.json", ctx)
        for version in ("true", "2.0", "1", "3"):
            self.refuse("the index is not", index=EMPTY_INDEX.replace(b'"version": 2', b'"version": %s'
                                                                      % version.encode()))
        self.refuse("runbook index repeats an object key",
                    index=EMPTY_INDEX.replace(b'"version": 2,', b'"version": 2, "version": 2,'))

    def test_an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused(self):
        unpinned = edited(lambda r: r["pins"].update(runbooks_sha256=None))
        report = rd.check(unpinned, state(files={"runbooks_sha256": None}))
        self.assertEqual(report["runbooks"], {})
        self.assertEqual(report["open"]["runbooks"][:2], [
            "pin runbooks_sha256 is null, so the record pins no docs/runbooks/failover/index.json",
            "the runbook index holds no entry"])
        self.refused(BASE, "pin runbooks_sha256 names docs/runbooks/failover/index.json, which is absent",
                     state(files={"runbooks_sha256": None}))

    def test_an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check(self):
        report = self.check(entry(alarms=["any-alarm"]))
        self.assertEqual(report["alarm_cross_check"], "skipped: the alarm catalog is absent")
        self.assertIn("the alarm catalog is absent, so the alarm cross-check is skipped", report["open"]["monitors"])
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT"})

    def test_a_paging_slug_with_no_index_entry_is_refused(self):
        alarms = alarm_catalog(("hold-device", "page", "RB-missing"),
                               ("hold-recorded", "ticket", SLUG))
        self.refuse("page alarm hold-device names runbook RB-missing, which has no index entry",
                    entry(alarms=["hold-recorded"]), alarms=alarms)
        named = alarm_catalog(("hold-device", "page", SLUG), ("hold-recorded", "ticket", SLUG))
        self.assertEqual(self.check(entry(alarms=["hold-device", "hold-recorded"]), alarms=named)["runbooks"],
                         {SLUG: "DRAFT"})

    def test_an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open(self):
        slug = SLUG
        alarms = alarm_catalog(("hold-device", "page", slug))
        verified = entry(alarms=["hold-device"], **{**rehearsed(self.body), "rungs": ["tabletop", "isolated-live"]})
        self.assertEqual(self.check(verified, alarms=alarms)["open"]["runbooks"], [STANDING])
        self.assertEqual(self.check(verified, alarms=alarms, pin_alarms=False)["open"]["runbooks"], [
            "pin alarms_sha256 is null, so the rows these entries answer are unpinned", STANDING])

    def test_an_entry_naming_an_unknown_alarm_is_refused(self):
        alarms = alarm_catalog(("hold-device", "page", SLUG))
        self.refuse(f"runbook {SLUG} names unknown alarms ['no-such-alarm']",
                    entry(alarms=["no-such-alarm"]), alarms=alarms)

    def test_a_runbook_edited_after_verification_reads_stale_and_exits_clean(self):
        cited = edited(lambda r: item(r, "runbook-coverage").update(source=f"runbook:{SLUG}"))
        record, ctx = self.pair(entry(**rehearsed(self.body)), record=cited)
        self.assertEqual(rd.check(record, ctx)["runbooks"], {SLUG: "VERIFIED"})
        (self.root / RUNBOOK).write_bytes(self.body + b"An edited step.\n")
        report = rd.check(record, ctx)
        self.assertEqual(report["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: {RUNBOOK} changed after its verified_sha256 was "
                      "recorded", report["open"]["runbooks"])

    def test_a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale(self):
        slug = SLUG
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        live = {**rehearsed(self.body), "rungs": ["tabletop", "game-day"]}
        record, ctx = self.pair(entry(alarms=["hold-device"], **live),
                                alarms=alarm_catalog(("hold-device", "page", slug)), record=lifted)
        self.assertNotIn("runbooks", rd.check(record, ctx)["open"])
        unlifted, _ = self.pair(entry(alarms=["hold-device"], **live),
                                alarms=alarm_catalog(("hold-device", "page", slug)))
        self.assertEqual(rd.check(unlifted, ctx)["open"]["runbooks"], [STANDING])
        (self.root / RUNBOOK).write_bytes(self.body + b"An edited step.\n")
        self.refused(record, f"gate runbooks is lifted while runbook {slug} is STALE", ctx)

    def test_an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        shared = ("# Runbooks\n\n## Shared observations\n\n### Editing the directory file\n\nStep one.\n\n"
                  "### Reading a store record\n\nRead it.\n\n## Parameters\n\nNone.\n")
        readme.write_text(shared)
        body = self.body + b"Edit it as [the README states](README.md#editing-the-directory-file).\n"
        (self.root / RUNBOOK).write_bytes(body)
        section = b"### Editing the directory file\n\nStep one.\n\n"
        verified = {**rehearsed(body), "verified_sha256": rested(body, section)}
        # The rehearsal exercised the runbook and the shared step it links, so the digest covers both.
        self.assertEqual(self.check(entry(**verified))["runbooks"], {SLUG: "VERIFIED"})
        self.assertEqual(self.check(entry(**rehearsed(body)))["runbooks"], {SLUG: "STALE"})
        readme.write_text(shared.replace("Read it.", "Read it twice."))
        self.assertEqual(self.check(entry(**verified))["runbooks"], {SLUG: "VERIFIED"})
        readme.write_text(shared.replace("Step one.", "Step one, then step two."))
        report = self.check(entry(**verified))
        self.assertEqual(report["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: {RUNBOOK} or the {rd.RUNBOOKS}README.md sections it links "
                      "['editing-the-directory-file'] changed after its verified_sha256 was recorded",
                      report["open"]["runbooks"])
        readme.write_text(shared.replace("### Editing the directory file", "### Editing the directory"))
        self.assertIn(f"runbook {SLUG} is STALE: it links {rd.RUNBOOKS}README.md sections "
                      "['editing-the-directory-file'], which the README no longer holds",
                      self.check(entry(**verified))["open"]["runbooks"])
        # A DRAFT entry records no digest, so an edit of the README changes nothing it reads.
        self.assertEqual(self.check(entry())["runbooks"], {SLUG: "DRAFT"})

    def test_a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        form = "resolve only while the README keeps the form its rules for changing a runbook state"

        def unresolved(shared, link, anchor, why, refusal=None, text="Edit it as [the README]({}) states.\n"):
            """Assert that the entry of a runbook linking `link`, in the sentence `text`, reads STALE for `anchor`
            with the reason `why` over the README text `shared`, under the digest over the whole README, and that
            `digest` refuses it in the words `refusal`, or `why`."""
            body = self.body + text.format(link).encode()
            (self.root / RUNBOOK).write_bytes(body)
            readme.write_text(shared)
            report = self.check(entry(**{**rehearsed(body), "verified_sha256": rested(body, shared.encode())}))
            self.assertEqual(report["runbooks"], {SLUG: "STALE"})
            self.assertIn(f"runbook {SLUG} is STALE: it links {rd.RUNBOOKS}README.md sections ['{anchor}'], which "
                          f"{why}", report["open"]["runbooks"])
            with mock.patch.object(rd, "ROOT", self.root), redirect_stderr(io.StringIO()) as err:
                self.assertEqual(rd.main(["digest", RUNBOOK]), 2)
            self.assertIn(f"['{anchor}'], which {refusal or why}", err.getvalue())

        plain = ("# Runbooks\n\n### Editing the directory file\n\nStep one.\n{}Step two.\n\n"
                 "### Reading a store record\n\nRead it.\n")
        # The page shows the line `### Hidden` of each block as text or code, or shows a heading the scan hides: a
        # raw HTML block runs to its closing tag or to the next empty line, at the head of a line or behind a list
        # marker (a lone tag opens one after an empty line); a list item's fence opens on its marker line and
        # closes where the item ends; a comment that opens after text hides what follows it from the scan alone.
        # The page also shows what stands behind the `-->` that ends a comment block as raw HTML, on a line the
        # scan leaves out, so a tag there carries an anchor the scan does not count.
        # The scan's headings and anchors are then not the page's, so no anchor of the README resolves.
        for block in ("<pre>\n### Hidden\n</pre>\n", "<div>\n### Hidden\n</div>\n", "</div>\n### Hidden\n\n",
                      '\n<a id="note">\n### Hidden\n</a>\n', '\n<a id="note" title="a>b">\n### Hidden\n</a>\n',
                      "\n<A id='note'>\n### Hidden\n</A>\n", "<details open>\n### Hidden\n</details>\n",
                      "  <script>\n### Hidden\n</script>\n", "<?php\n### Hidden\n?>\n",
                      "<!DOCTYPE html\n### Hidden\n>\n", "- <pre>\n  ### Hidden\n  </pre>\n",
                      "1. <div>\n   ### Hidden\n\n", "- ```\n  ### Hidden\n  ```\n", "- ~~~\n  ### Hidden\n  ~~~\n",
                      "- Step:\n  ```\n  code\n\nA paragraph.\n\n```\n### Hidden\n```\n",
                      "A note. <!--\n### Hidden\n-->\n", "A note, written `<!--`.\n### Hidden\n-->\n",
                      '<!--\nnote\n--> <a id="note"></a>\n', '<!--\nnote\n--> <h2 id="note">Spoof</h2>\n',
                      # A comment opener or a run of three backticks or tildes off the first column is outside
                      # the form inside a fenced block and a code span too.
                      "```\necho '<!--'\n```\n", "~~~\necho '```'\n~~~\n", "Write `` ``` `` to open one.\n",
                      "Write ``~~~`` to open one.\n"):
            with self.subTest(block):
                self.assertFalse(rd.sectioned(plain.format(block)))
                unresolved(plain.format(block), "README.md#editing-the-directory-file",
                           "editing-the-directory-file", form)
        # A fence and a comment at the first column are blocks the scan reads as the page does, whatever they
        # hold, a tag ahead of a comment's `-->` and `-->` with a tag behind it on a fenced line included; text
        # without `<` behind the `-->` that ends a comment block shows no anchor; a closed anchor that leads its
        # line opens no block; and a code span shows a tag as text. The digest then covers the linked section
        # alone.
        body = self.body + b"Edit it as [the README](README.md#editing-the-directory-file) states.\n"
        (self.root / RUNBOOK).write_bytes(body)
        for block in ("```sh\n### Hidden\n<shard> # x\n```\n", "~~~~\n### Hidden\n~~~~\n",
                      "<!--\n### Hidden\n<b>\n-->\n", '\n<a id="more"></a>\n#### More\n\n',
                      '\n- <a name="more" ></a> A note.\n\n',
                      "Read `shard#<shard>` and ``a ` <b>`` of it.\n", "<!-- a note -->\n",
                      "<!--\nnote <b>\n<i> --> the end\n", "```\na --> <b>\n```\n",
                      # A line the scan pairs no span on is outside the form for a `<` alone, and a run of
                      # such lines ends at a blank line, at a fenced block and at a comment block.
                      "A span `that\nwraps` holds no tag.\n", "A span `that\nwraps.\n\nRead `shard#<shard>` of it.\n",
                      "A span `that\n```\nls\n```\nRead `shard#<shard>` of it.\n",
                      "A span `that\n<!--\nnote\n-->\nRead `shard#<shard>` of it.\n",
                      # Behind the last span of a line no span opens, so a link of another form there
                      # leaves the line read.
                      "Read `shard#<shard>` of it, as [the note][note] states.\n",
                      # A link of another form stands ahead of no span behind the blank line that ends its
                      # run of lines.
                      "See [the note][note].\n\nRead `shard#<shard>` of it.\n"):
            with self.subTest(block):
                shared = plain.format(block)
                readme.write_text(shared)
                section = shared[shared.index("### Editing"):shared.index("### Reading")].encode()
                verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, section)})
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"})
                readme.write_text(shared.replace("Read it.", "Read it. Again."))
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"})
                readme.write_text(shared.replace("Step two.", "Step two. Again."))
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "STALE"})
        # A heading whose anchor the page forms another way, or an anchor the scan does not count, can give a
        # linked anchor to another place than the scan's: markup in a heading, a heading underlined with `=` or
        # `-`, a heading behind a quote or list marker, a tag with an `id` in the middle of a line, an anchor
        # written another way than the one the scan records.
        for first in ("## <em>Tar</em>get", "## _Target_", "## Target &amp;", "## ![Target](mark.png)",
                      "## [Target][t]", "## Target\\!", "## Tar`g`et", "## :dart: Target", "## Target  twice",
                      "## Target\ttwice", "Target\n======", "Target\n---", "> ## Target", "- ## Target", "1. # Target",
                      "> Target\n> ======", "> Target\n> ---", ">Target\n>=", "10. Target\n    ======",
                      "- Target\n  -", "10. Step\n\n    ## Target", "\t## Target", "Some <h2>Target</h2> text.",
                      'Some <span id="target">text</span>.', 'Some <a name="target"></a> text.',
                      'A \\`<b id="target">x</b>\\` b.', '`a` <i id="target">x</i> `b`',
                      '<a id="x"></a> Some <i id="target">text</i>.', "x < y", "## T\u0130rget", "## Target\u00a0x",
                      '<a class="x" id="target"></a>\n## One', "<a id='target'></a>\n## One",
                      '<a id="one" name="target"></a>\n## One', '<a id="one"></a><a id="target"></a>\n## One',
                      '<a id=target></a>\n## One', '<a id="target"></a\n>\n## One',
                      '<a id="one" title=\'a note\'></a>\n## One',
                      "- Note:\n  <!--\n\n## Target\n\nStep zero.\n\n-->", "  <!-- a note -->"):
            with self.subTest(first):
                shared = f"# Runbooks\n\n{first}\n\nStep one.\n\n## Target\n\nStep two.\n\n## Other\n\nRead it.\n"
                self.assertFalse(rd.sectioned(shared))
                unresolved(shared, "README.md#target", "target", form)
        # A code span is one the scan pairs on one line (`rd.unspanned`). The page pairs a backtick with one on a
        # later line of its paragraph, and opens a span behind a backslash that another backslash escapes. So
        # where a line keeps a backtick outside the spans of its line, the page can show a tag with an `id` that
        # the scan reads as code between two backticks, on that line or on a later one of its run of lines, and
        # can show as code the anchor that leads such a line, which the scan counts.
        for first in ('See `foo\nbar` <i id="target">x</i> `baz`',
                      'See `foo\nbar\nbaz` <i id="target">x</i> `qux` and `quux',
                      'See \\\\`a` <i id="target">x</i> `b`', 'See \\``a` <i id="target">x</i> `b`',
                      'See `foo\n<a id="target"></a> bar` baz',
                      # A backtick inside markup the page has begun to read opens no span there: a link's
                      # destination, its title, the label of a reference link, the tag of the anchor that
                      # leads the line, and a web address.
                      'See [a](x`y) <i id="target">x</i> [b](z`w)', 'See [a](x "t`") <i id="target">x</i> `z',
                      'See [a][x`y] <i id="target">x</i> [b][x`y]\n\n[x`y]: other.md',
                      '<a id="a`b"></a> <i id="target">x</i> `c"></a>',
                      'See https://a.example/`b <i id="target">x</i> `c',
                      # The page reads a link's destination and its title on the line after the one that opens
                      # the link too.
                      'See [a](\nx`y) <i id="target">x</i> [b](z`w)', 'See [a](x\n"t`") <i id="target">x</i> `z'):
            with self.subTest(first):
                shared = f"# Runbooks\n\n{first}\n\nStep one.\n\n## Target\n\nStep two.\n\n## Other\n\nRead it.\n"
                self.assertFalse(rd.sectioned(shared))
                unresolved(shared, "README.md#target", "target", form)
        # A heading of letters, digits, spaces and plain punctuation forms the page's anchor, also a second time.
        body = self.body + b"Edit it as [the README](README.md#target) states.\n"
        (self.root / RUNBOOK).write_bytes(body)
        for first in ("## Step 2: read (again), please?", "## Target", "## Target ##", "##  Target: ", "## C# and F#",
                      "Some text.\n\n---"):
            with self.subTest(first):
                shared = f"# Runbooks\n\n{first}\n\nStep one.\n\n## Target\n\nStep two.\n\n## Other\n\nRead it.\n"
                readme.write_text(shared)
                self.assertTrue(rd.sectioned(shared))
                readme.write_text(shared.replace("Read it.", "Read it. Again."))
                unlinked = rd.entry_digest(RUNBOOK, self.root)
                readme.write_text(shared)
                self.assertEqual(rd.entry_digest(RUNBOOK, self.root), unlinked)
        # Outside the form the scan's own anchors are not the page's either: a heading the scan counts inside a
        # raw HTML block is text on the page, and a link to it resolves no more than any other.
        unresolved("# Runbooks\n\n## One\n\n<pre>\n### Ghost\n</pre>\n", "README.md#ghost", "ghost", form)
        # In the form, a link to an anchor the README does not hold reads STALE and has no digest: beside a link
        # to the whole README, and spelled with an escape, which cites the whole README and the anchor it names.
        shared = "# Runbooks\n\n## One\n\nStep one.\n"
        for link in ("README.md#no-such-anchor) and [it](README.md", "README.md#no%2Dsuch%2Danchor",
                     "README.md#no&#45;such-anchor", "README.md#no\\-such-anchor", "README.md?plain=1#no-such-anchor",
                     "./README.md?a=b&c=d#no-such-anchor"):
            with self.subTest(link):
                unresolved(shared, link, "no-such-anchor", "the README no longer holds", "the README does not hold")
        # A fragment written after the name README.md in any other place is looked up too: in a reference
        # definition whose destination stands on the line after its label, and in a sentence.
        for text in ("Edit it as [the README][edit] states.\n\n[edit]:\n  {}\n", "See {} for the rules.\n",
                     "Edit it as [the README][edit] states.\n\n[edit]:\n  <{}> 'The rules'\n"):
            with self.subTest(text):
                unresolved(shared, "README.md#no-such-anchor", "no-such-anchor", "the README no longer holds",
                           "the README does not hold", text)
        # A fragment the scan may read short, as one with a parenthesis, never resolves: only an anchor of letters,
        # digits, `-` and `_` does, whatever explicit anchor the README holds.
        shared = '# Runbooks\n\n<a id="no(such"></a>\n## One\n\n<a id="a.b"></a>\nStep one.\n'
        self.assertTrue(rd.sectioned(shared))
        for link, anchor in (("README.md#no(such)anchor", "no(such"), ("README.md#a.b", "a.b"),
                             ("README.md#no%28such", "no(such")):
            with self.subTest(link):
                unresolved(shared, link, anchor, "the README no longer holds", "the README does not hold")
        # Outside an inline link the fragment runs to the next space, so one that goes on behind a parenthesis, a
        # bracket or a quote is looked up whole and resolves to no anchor the README holds for its first part.
        shared = "# Runbooks\n\n## Does\n\nStep one.\n"
        self.assertIn("does", rd.section_spans(shared)[0])
        for link in ("README.md#does(foo)exist", "README.md#does[x", 'README.md#does"x', "README.md?a(b)#does(x"):
            for text in ("Edit it as [the README][edit] states.\n\n[edit]:\n  {}\n", "See {} for the rules.\n"):
                with self.subTest(link=link, text=text):
                    unresolved(shared, link, link.partition("#")[2], "the README no longer holds",
                               "the README does not hold", text)
        # Each form of destination ends its fragment where the page does. A bare one runs to a blank or to the
        # parenthesis that closes its inline link, so `>` is a character of it; one in angle brackets runs to
        # `>`, so a parenthesis and a blank are characters of it; and a backslash keeps the parenthesis or the
        # `>` behind it in the fragment. The fragment is looked up whole, in an inline link, in a definition and
        # in a mention the scan reads as no link (a destination behind a blank, a definition's destination on
        # the line below).
        inline, spaced = "Edit it as [the README]({}) states.\n", "Edit it as [the README]( {} ) states.\n"
        defined = "Edit it as [the README][edit] states.\n\n[edit]: {}\n"
        below = "Edit it as [the README][edit] states.\n\n[edit]:\n  {}\n"
        for link, anchor, texts in (("README.md#does>x", "does>x", (inline, defined, spaced, below)),
                                    ("<README.md#does)x>", "does)x", (inline, defined, below)),
                                    ("<README.md#does x>", "does x", (inline, defined, below)),
                                    ("README.md#does\\)x", "does)x", (inline, defined, spaced, below)),
                                    ("<README.md#does\\>x>", "does>x", (inline, defined, below))):
            for text in texts:
                with self.subTest(link=link, text=text):
                    unresolved(shared, link, anchor, "the README no longer holds", "the README does not hold", text)
        # The same forms around the anchor alone resolve to its section, so each closer still ends a fragment. A
        # mention the scan reads as no link cites the whole README beside the anchor, and so does a destination
        # in angle brackets that no `>` closes on its line, which is no link on the page.
        section, whole = b"## Does\n\nStep one.\n", shared.encode()
        for link, text, cited in (("README.md#does", inline, section), ("README.md#does", defined, section),
                                  ("README.md#does", spaced, whole), ("README.md#does", below, whole),
                                  ("<README.md#does>", inline, section), ("<README.md#does>", defined, section),
                                  ("<README.md#does>", below, whole),
                                  ("<README.md#does> 'The rules'", defined, section),
                                  ("<README.md#does> 'The rules'", below, whole),
                                  ("README.md#does 'The rules'", inline, section),
                                  ("README.md#does 'The rules'", defined, section),
                                  ("<README.md#does\n>", inline, whole)):
            with self.subTest(link=link, text=text):
                body = self.body + text.format(link).encode()
                (self.root / RUNBOOK).write_bytes(body)
                readme.write_text(shared)
                verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, cited)})
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"})
                self.assertEqual(rd.entry_digest(RUNBOOK, self.root), rested(body, cited))
        # The committed README stays in that form, so each committed runbook is bound to the sections it links.
        committed = (ROOT / rd.RUNBOOKS / "README.md").read_text(encoding="utf-8")
        section = rd.cited_sections({"editing-the-directory-file"}, committed)[0][0]
        self.assertTrue(section.startswith(b"## Editing the directory file\n"))
        self.assertLess(len(section), len(committed.encode()))

    def test_the_digest_command_prints_the_digest_check_accepts_for_a_runbook(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        readme.write_text('# Runbooks\n\n<a id="edit-file"></a>\n### Editing the directory file\n\nStep one.\n\n'
                          "### Reading a store record\n\nRead it.\n")

        def digest(path):
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.object(rd, "ROOT", self.root), redirect_stdout(out), redirect_stderr(err):
                status = rd.main(["digest", path])
            return status, out.getvalue(), err.getvalue()

        for link in (b"", b"Edit it as [the README](README.md#edit-file) states.\n",
                     b"Edit it as [the README](README.md#edit-file) states, and read as\n"
                     b"[the README](README.md#reading-a-store-record) states.\n",
                     b"See [the README](README.md).\n"):
            with self.subTest(link):
                body = self.body + link
                (self.root / RUNBOOK).write_bytes(body)
                status, printed, _ = digest(RUNBOOK)
                self.assertEqual((status, len(printed), printed[-1:]), (0, 65, "\n"))
                recorded = entry(**{**rehearsed(body), "verified_sha256": printed.strip()})
                self.assertEqual(self.check(recorded)["runbooks"], {SLUG: "VERIFIED"})
        self.assertEqual(digest(RUNBOOK)[1].strip(), rested(body, readme.read_bytes()))
        (self.root / RUNBOOK).write_bytes(self.body)
        self.assertEqual(digest(RUNBOOK)[1].strip(), sha(self.body))
        # A runbook that links an anchor the README lacks has no digest to record, and neither has a path outside
        # the runbook directory or one that names no file.
        (self.root / RUNBOOK).write_bytes(self.body + b"See [the README](README.md#no-such-section).\n")
        status, printed, refusal = digest(RUNBOOK)
        self.assertEqual((status, printed), (2, ""))
        self.assertIn("links docs/runbooks/failover/README.md sections ['no-such-section'], which the README does not "
                      "hold", refusal)
        for path in ("docs/x.md", "docs/runbooks/failover/absent.md", "docs/runbooks/failover/../failover/other.md"):
            self.assertEqual(digest(path)[:2], (2, ""), path)

    def test_the_digest_command_reads_every_committed_runbook(self):
        for path in sorted({e["file"] for e in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}):
            out = io.StringIO()
            with redirect_stdout(out):
                self.assertEqual(rd.main(["digest", path]), 0, path)
            self.assertRegex(out.getvalue(), r"\A[0-9a-f]{64}\n\Z")

    def test_bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        lead, anchor = "# Runbooks\n\n", '<a id="edit-file"></a>\n### Editing the directory file\n\nStep one.\n'
        body = self.body + b"Edit it as [the README](README.md#edit-file) states.\n"

        def status(data, section, recorded):
            (self.root / RUNBOOK).write_bytes(data)
            readme.write_text(lead + section)
            return self.check(entry(**{**rehearsed(data), "verified_sha256": recorded}))["runbooks"][SLUG]

        # The rehearsal ran the runbook with a trailing space and the section as the README holds it.
        recorded = rd.rested_digest(body + b" ", [anchor.encode()])
        self.assertEqual(status(body + b" ", anchor, recorded), "VERIFIED")
        # The space leaves the runbook's end and leads the section's first line, where the anchor still counts:
        # both files changed, and the bytes of the runbook followed by the section's are the same as before.
        self.assertEqual(rd.cited_sections({"edit-file"}, lead + " " + anchor)[0], [(" " + anchor).encode()])
        self.assertEqual(status(body, " " + anchor, recorded), "STALE")
        # A runbook that links no README section records the SHA-256 of its own bytes, and one that links some
        # the SHA-256 of each part's digest in turn.
        self.assertEqual(rd.rested_digest(self.body, []), sha(self.body))
        self.assertEqual(recorded, rested(body + b" ", anchor.encode()))

    def test_a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry(self):
        readme, dynamo = self.root / rd.RUNBOOKS / "README.md", "crates/kestrike/src/storage/store/dynamo.rs"
        text = ("# Runbooks\n\nThe check is `scripts/hit-gate.py`.\n\n## Reading a store record\n\n"
                "The key is built in `storage/store/dynamo.rs`, `fn text`.\n\n## Parameters\n\nNone.\n")
        readme.write_text(text)
        self.assertTrue(rd.sectioned(text))
        top = {"anchor": "runbooks", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def read_open"}]}
        store = {"anchor": "reading-a-store-record", "sources": [{"path": dynamo, "symbol": "pub fn text"}]}
        both = {"anchor": "", "sources": [*top["sources"], *store["sources"]]}
        # The list anchors each production source the README cites, under a section that holds the citing line:
        # the section's own heading, one above it, or the whole README.
        for sections in ([top, store], [{**both, "anchor": "runbooks"}], [both]):
            with self.subTest(sections):
                self.assertEqual(self.check(entry(), sections=sections)["runbooks"], {SLUG: "DRAFT"})
        cites = f"{rd.README} cites the production sources "
        self.refuse(cites + f"['{dynamo} (line 7)', 'scripts/hit-gate.py (line 3)'], which the sections list", entry())
        self.refuse(cites + f"['{dynamo} (line 7)'], which the sections list", entry(), sections=[top])
        self.refuse(cites + "['scripts/hit-gate.py (line 3)'], which the sections list", sections=[store])
        # A listed source is one its section cites, by a declaration that resolves as production code, and a
        # listed section is one the README holds, once.
        for message, sections in (
                (f"the sections list anchors {dynamo} for section 'parameters' of {rd.README}, which cites no such "
                 "source", [top, {**store, "anchor": "parameters"}]),
                (f"{rd.README} section 'reading-a-store-record' is STALE: its source anchor {dynamo} 'pub fn gone' "
                 "does not resolve as production code", [top, {**store, "sources": [{"path": dynamo,
                                                                                    "symbol": "pub fn gone"}]}]),
                (f"the sections list names sections ['gone'], which {rd.README} does not hold",
                 [top, {**store, "anchor": "gone"}]),
                (f"a section of {rd.README} repeats in the sections list", [top, store, store]),
                ("the sections are no list of", [top, {"anchor": "parameters"}]),
                ("the sections are no list of", [top, {"anchor": "parameters", "sources": []}]),
                ("the sections are no list of", [top, {**store, "extra": 1}]),
                ("the sections are no list of", [top, {**store, "sources": [{"path": dynamo}]}])):
            with self.subTest(message):
                self.refuse(message, entry(), sections=sections)
        # In a README with no heading and no anchor, a section named in the list is one the README lacks.
        readme.write_text("The check is `scripts/hit-gate.py`.\n")
        self.refuse(f"the sections list names sections ['ghost'], which {rd.README} does not hold", entry(),
                    sections=[{**top, "anchor": "ghost"}])
        self.assertEqual(self.check(entry(), sections=[{**top, "anchor": ""}])["runbooks"], {SLUG: "DRAFT"})
        readme.write_text(text)
        # A line of the README that names a source file keeps to plain text, as a runbook's does.
        readme.write_text(text.replace("`scripts/hit-gate.py`", "scripts/<b>hit</b>-gate.py"))
        self.refuse(f"{rd.README} names a source file on a line this check does not read in full (line 3)",
                    entry(), sections=[store])
        readme.write_text(text)
        # A link of the README to a source file names a file git tracks, as a runbook's does.
        for link, missing in (("../../../scripts/hit-gates.py", "scripts/hit-gates.py"),
                              ("../../../scripts/hit-gates.py#L10:20", "scripts/hit-gates.py"),
                              ("hit-gate.py", rd.RUNBOOKS + "hit-gate.py")):
            with self.subTest(link):
                readme.write_text(text + f"\nSee [the reader]({link}).\n")
                self.refuse(f"{rd.README} links the source files ['{missing}'], which git does not track",
                            entry(), sections=[top, store])
        readme.write_text(text + "\nWrite a link as `[the reader](../../../scripts/hit-gates.py)`.\n")
        self.assertEqual(self.check(entry(), sections=[top, store])["runbooks"], {SLUG: "DRAFT"})
        readme.write_text(text)

        def digest(body, sections, *sources, edit=b"", readme=text):
            """The digest over `body`, the anchors `sections` of the text `readme` and the `sources`, each a path
            with the section anchor and the symbol of each declaration the sections list anchors in it for a
            cited line the entry links, as the files stand followed by the bytes `edit`."""
            parts = rd.cited_sections(set(sections), readme)[0]
            return sha(bytes.fromhex(rested(body, *parts)) + b"".join(
                bytes(1).join(part.encode() for part in (path, *bound)) + bytes(1)
                + hashlib.sha256((ROOT / path).read_bytes() + edit).digest() for path, *bound in sources))

        def linking(fragment):
            body = self.body + b"Read it as [the README](README.md%s) states.\n" % fragment
            (self.root / RUNBOOK).write_bytes(body)
            return body

        # A rehearsed entry records, inside its digest, the file of each source that a section it links cites:
        # the `digest` command prints that digest from the committed index, and `check` compares it.
        (self.root / rd.RUNBOOKS / "index.json").write_bytes(indexed([], [top, store]))
        body = linking(b"#reading-a-store-record")
        recorded = digest(body, ["reading-a-store-record"], (dynamo, "reading-a-store-record", "pub fn text"))
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), recorded)
        self.assertNotEqual(recorded, rested(body, *rd.cited_sections({"reading-a-store-record"}, text)[0]))
        verified = entry(**{**rehearsed(body), "verified_sha256": recorded})
        self.assertEqual(self.check(verified, sections=[top, store])["runbooks"], {SLUG: "VERIFIED"})
        # The source changed after the rehearsal: the entry recorded another file than the one that stands.
        earlier = digest(body, ["reading-a-store-record"], (dynamo, "reading-a-store-record", "pub fn text"),
                         edit=b"\n")
        result = self.check({**verified, "verified_sha256": earlier}, sections=[top, store])
        self.assertEqual(result["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: {RUNBOOK} or the {rd.README} sections it links "
                      f"['reading-a-store-record'] or a source those sections cite ['{dynamo}'] changed after its "
                      "verified_sha256 was recorded", result["open"]["runbooks"])
        # The declaration the list anchors is part of what the entry recorded: the list naming another
        # declaration of the unchanged file reads the entry STALE.
        moved = {**store, "sources": [{"path": dynamo, "symbol": "pub fn classify"}]}
        self.assertEqual(self.check(verified, sections=[top, moved])["runbooks"], {SLUG: "STALE"})
        both_symbols = {**store, "sources": [*store["sources"], *moved["sources"]]}
        self.assertEqual(self.check(verified, sections=[top, both_symbols])["runbooks"], {SLUG: "STALE"})
        self.assertEqual(self.check({**verified, "verified_sha256": digest(
            body, ["reading-a-store-record"], (dynamo, "reading-a-store-record", "pub fn classify",
                                               "reading-a-store-record", "pub fn text"))},
            sections=[top, both_symbols])["runbooks"], {SLUG: "VERIFIED"})
        # A section that cites no source binds none, and a link to the whole README binds every source it cites.
        body = linking(b"#parameters")
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), rested(body, b"## Parameters\n\nNone.\n"))
        body = linking(b"")
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), digest(
            body, [""], (dynamo, "reading-a-store-record", "pub fn text"),
            ("scripts/hit-gate.py", "runbooks", "def read_open")))
        # Two sections that cite one file anchor a declaration each, and an entry records the declaration of the
        # section it links: the list with the two declarations exchanged, which anchors the same declarations of
        # the unchanged file, reads the entry STALE. A section above the linked one that anchors the file is
        # recorded with it.
        twice = ("# Runbooks\n\n## First\n\nThe check is `scripts/hit-gate.py`.\n\n## Second\n\n"
                 "The reader is `scripts/hit-gate.py` too.\n")
        first = {"anchor": "first", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def read_open"}]}
        second = {"anchor": "second", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def read_file"}]}
        swapped = [{**first, "sources": second["sources"]}, {**second, "sources": first["sources"]}]
        readme.write_text(twice)
        (self.root / rd.RUNBOOKS / "index.json").write_bytes(indexed([], [first, second]))
        body = linking(b"#first")
        recorded = digest(body, ["first"], ("scripts/hit-gate.py", "first", "def read_open"), readme=twice)
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), recorded)
        verified = entry(**{**rehearsed(body), "verified_sha256": recorded})
        self.assertEqual(self.check(verified, sections=[first, second])["runbooks"], {SLUG: "VERIFIED"})
        self.assertEqual(self.check(verified, sections=swapped)["runbooks"], {SLUG: "STALE"})
        above = {"anchor": "runbooks", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def parse"}]}
        self.assertEqual(self.check(verified, sections=[above, first, second])["runbooks"], {SLUG: "STALE"})
        self.assertEqual(self.check({**verified, "verified_sha256": digest(
            body, ["first"], ("scripts/hit-gate.py", "first", "def read_open", "runbooks", "def parse"),
            readme=twice)}, sections=[above, first, second])["runbooks"], {SLUG: "VERIFIED"})
        readme.write_text(text)
        body = linking(b"")
        # The digest is read from an index `check` admits.
        (self.root / rd.RUNBOOKS / "index.json").write_bytes(indexed([], [top]))
        with self.assertRaises(rd.Refusal) as caught:
            rd.entry_digest(RUNBOOK, self.root)
        self.assertIn(cites + f"['{dynamo} (line 7)']", str(caught.exception))
        # An index that is no regular file at its path is refused as `check` refuses it, whatever the README
        # cites: a link to an index `check` would admit, a link to nothing and a directory are no empty index.
        # Only an index that nothing stands at reads as empty, and then the README's citations lack their anchors.
        index, unlinked = self.root / rd.RUNBOOKS / "index.json", "# Runbooks\n\n## Parameters\n\nNone.\n"
        (self.root / "elsewhere.json").write_bytes(indexed([], [top, store]))

        def planted(plant):
            """Put what `plant` makes in place of whatever stands at the index's path."""
            if index.is_symlink() or index.is_file():
                index.unlink()
            elif index.is_dir():
                index.rmdir()
            plant()

        for label, plant in (("a link to an index", lambda: index.symlink_to(self.root / "elsewhere.json")),
                             ("a link to nothing", lambda: index.symlink_to(self.root / "gone.json")),
                             ("a directory", index.mkdir)):
            for cited in (text, unlinked):
                with self.subTest(label, cited=cited):
                    planted(plant)
                    readme.write_text(cited)
                    with self.assertRaises(rd.Refusal) as caught:
                        rd.entry_digest(RUNBOOK, self.root)
                    self.assertIn(f"optional pinned file {rd.RUNBOOKS}index.json is no regular file in its own "
                                  "spelling", str(caught.exception))
        planted(lambda: None)
        readme.write_text(unlinked)
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), rested(body, unlinked.encode()))
        readme.write_text(text)
        with self.assertRaises(rd.Refusal) as caught:
            rd.entry_digest(RUNBOOK, self.root)
        self.assertIn(cites + f"['{dynamo} (line 7)', 'scripts/hit-gate.py (line 3)']", str(caught.exception))

    def test_an_explicit_anchor_behind_a_marker_labels_the_heading_below_it(self):
        # An anchor directly above a heading names that heading's section, at the head of its line or behind a
        # list or quote marker, so an edit under the heading stales an entry that links the anchor.
        anchor = '<a id="foo"></a>'
        for lead in (anchor, f"- {anchor}", f"> {anchor}", f"1. {anchor}", f"   {anchor}", f"> - {anchor}"):
            with self.subTest(lead):
                shared = f"# Runbooks\n\n{lead}\n## Instructions\n\nStep one.\n\n## Other\n\nRead it.\n"
                self.assertTrue(rd.sectioned(shared))
                self.assertEqual(rd.section_spans(shared)[0]["foo"], (2, 7))
                self.assertEqual(rd.cited_sections({"foo"}, shared)[0],
                                 [f"{lead}\n## Instructions\n\nStep one.\n\n".encode()])
        # An anchor with text behind it on its line labels no heading: its section ends before the next one.
        shared = f"# Runbooks\n\n- {anchor} step\n## Instructions\n\nStep one.\n"
        self.assertEqual(rd.section_spans(shared)[0]["foo"], (2, 3))

    def test_a_readme_link_in_any_spelling_cites_what_its_destination_names(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        shared = ("# Runbooks\n\n## Shared observations\n\n### Editing the directory file\n\nStep one.\n\n"
                  "### Reading a store record\n\nRead it.\n\n## Parameters\n\nNone.\n")
        section, named = b"### Editing the directory file\n\nStep one.\n\n", "README.md#editing-the-directory-file"

        def statuses(link, cited, edit):
            """The entry's status with the README as `shared` and after `edit` replaces text of it, for a runbook
            holding `link` whose digest covers its bytes and the README bytes `cited`."""
            body = self.body + f"Edit it as {link} states.\n".encode()
            (self.root / RUNBOOK).write_bytes(body)
            verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, cited)})
            readme.write_text(shared)
            before = self.check(verified)["runbooks"][SLUG]
            readme.write_text(shared.replace(*edit))
            return before, self.check(verified)["runbooks"][SLUG]

        for link in (f"[the README]({named})", f"[the README](./{named})", f'[the README]({named} "The edit rules")',
                     f"[the README](<{named}>)", f"[the README][edit]\n\n[edit]: {named}\n\nIt",
                     f"[the README]({named}) and again [the README]({named})"):
            with self.subTest(link):
                self.assertEqual(statuses(link, section, ("Step one.", "Step one, then step two.")),
                                 ("VERIFIED", "STALE"))
                self.assertEqual(statuses(link, section, ("Read it.", "Read it twice.")), ("VERIFIED", "VERIFIED"))
        # A link naming README.md cites the whole file by default. A recognized section link cites only that section.
        for link in ("[the README](../failover/README.md#editing-the-directory-file)", "[the README](README.md)",
                     "[the README](https://example.com/tree/README.md#editing-the-directory-file)"):
            with self.subTest(link):
                self.assertEqual(statuses(link, shared.encode(), ("Read it.", "Read it twice.")), ("VERIFIED", "STALE"))
        # The scan reads a link by its shape. Link-shaped text that the page shows as code, or that closes no
        # link text, cites what its destination names, which binds more than the page links.
        for link in (f"this example:\n\n```\n[the README]({named})\n```\n\nIt", f"the token ]({named}), which"):
            with self.subTest(link):
                self.assertEqual(statuses(link, section, ("Step one.", "Step one, then step two.")),
                                 ("VERIFIED", "STALE"))
                self.assertEqual(statuses(link, section, ("Read it.", "Read it twice.")), ("VERIFIED", "VERIFIED"))
        # A mention of README.md that is the destination of no recognized link cites the whole file too: a reference
        # definition whose destination stands on the next line, and a recognized link beside such a mention.
        for link in (f"[the README][edit]\n\n[edit]:\n  {named}\n\nIt",
                     "[the README](READ&#77;E.md#editing-the-directory-file)",
                     "[the README](README\\.md#editing-the-directory-file)",
                     "[the README](READ%4DE.md#editing-the-directory-file)",
                     "[the README](READ&#x4d;E&period;md#editing-the-directory-file)",
                     "[the README](README.md#editing%2Dthe%2Ddirectory%2Dfile)",
                     "[the README](README.md#editing&#45;the-directory-file)",
                     "[the README](README.md#editing\\-the-directory-file)",
                     f"[the README][edit]\n\n[edit]:\n  <{named}>\n  'The edit rules'\n\nIt",
                     f"[the README]({named}) and [its rules][edit]\n\n[edit]:\n  {named}\n\nIt",
                     f"```\n[the README]({named})\n```\n\n[Its rules][edit]\n\n[edit]:\n  {named}\n\nIt"):
            with self.subTest(link):
                self.assertEqual(statuses(link, shared.encode(), ("Step one.", "Step one, then step two.")),
                                 ("VERIFIED", "STALE"))
                self.assertEqual(statuses(link, shared.encode(), ("Read it.", "Read it twice.")), ("VERIFIED", "STALE"))

    def test_an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        note = '<a id="note"></a> A note on reads.\n\nIts text.\n\n'
        for gap in ("", "\n", '\n<a id="older-name"></a>\n\n'):
            with self.subTest(gap):
                labeled = (f'<a id="edit-file"></a>\n{gap}### Editing the directory file\n\nStep one.\n\n'
                           f"#### A detail\n\nMore.\n\n{note}")
                shared = f"# Runbooks\n\n{labeled}### Reading a store record\n\nRead it.\n"
                for anchor, section, edit, other in (("edit-file", labeled, "More.", "Read it."),
                                                     ("note", note, "Its text.", "Step one.")):
                    readme.write_text(shared)
                    body = self.body + f"Edit it as [the README](README.md#{anchor}) states.\n".encode()
                    (self.root / RUNBOOK).write_bytes(body)
                    verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, section.encode())})
                    self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"}, anchor)
                    readme.write_text(shared.replace(other, other + " Again."))
                    self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"}, anchor)
                    readme.write_text(shared.replace(edit, edit + " Again."))
                    self.assertEqual(self.check(verified)["runbooks"], {SLUG: "STALE"}, anchor)

    def test_an_action_source_changed_after_its_digest_reads_stale(self):
        slug = SLUG
        moved = {**rehearsed(self.body), "actions": [{**ACTION, "sha256": "0" * 64}]}
        report = self.check(entry(**moved))
        self.assertEqual(report["runbooks"], {slug: "STALE"})
        self.assertEqual(report["open"]["runbooks"][0], f"runbook {slug} is STALE: its action source "
                         "scripts/readiness.py changed after its sha256 was recorded")
        limited = {**moved, "status": "VERIFIED WITH LIMITATIONS", "limitations": ["no release"]}
        (self.root / RUNBOOK).write_bytes(self.body + b"An edited step.\n")
        self.assertEqual(self.check(entry(**limited))["open"]["runbooks"], [
            f"runbook {slug} is STALE: {RUNBOOK} changed after its verified_sha256 was recorded; runbook {slug} is "
            "STALE: its action source scripts/readiness.py changed after its sha256 was recorded",
            "the alarm catalog is absent, so no runbook slug is checked", STANDING])
        (self.root / RUNBOOK).write_bytes(self.body)
        self.assertEqual(self.check(entry(**rehearsed(self.body)))["runbooks"], {slug: "VERIFIED"})
        unbound = {**rehearsed(self.body), "actions": [{**ACTION, "sha256": None}]}
        self.refuse(f"runbook {slug} is verified without the sha256 of its action source scripts/readiness.py",
                    entry(**unbound))
        self.refuse("sha256 is neither null nor a SHA-256", entry(actions=[{**ANCHOR, "sha256": "x"}]))

    def test_an_action_source_decodes_as_its_language_reads_it(self):
        self.assertTrue(rd.source_text("a.rs", b"fn a() {}\n"))
        self.assertFalse(rd.source_text("a.rs", b"fn a() {}\n// \xff\n"))
        self.assertFalse(rd.source_text("a.py", b"def a():\n    pass\n# \xff\n"))
        self.assertTrue(rd.source_text("a.py", b"# -*- coding: latin-1 -*-\ndef a():\n    pass\n# \xff\n"))
        self.assertFalse(rd.source_text("a.py", b"# -*- coding: no-such-codec -*-\n"))
        with mock.patch.object(rd, "source_text", return_value=False):
            self.refuse(f"runbook {SLUG} is STALE: its action source scripts/readiness.py does not "
                        "decode as its language reads it", entry())

    def test_a_runbook_or_optional_file_over_the_input_limit_is_refused_before_its_read(self):
        with mock.patch.object(rd, "INPUT_LIMIT", len(self.body)):
            self.assertIn(SLUG, self.check(entry(actions=[]))["runbooks"])
        record, ctx = self.pair(entry())
        stat = Path.stat

        def empty(path, *args, **kwargs):
            """`path`'s status with a size of zero, as a path check reads a file that grows before it is opened."""
            info = stat(path, *args, **kwargs)
            return os.stat_result((*info[:6], 0, *info[7:10]))

        # The limit is judged on the open file: a size the path reported earlier admits no read.
        with mock.patch.object(rd, "INPUT_LIMIT", len(self.body) - 1), mock.patch.object(Path, "stat", empty), \
                mock.patch.object(gate.os, "fdopen", side_effect=AssertionError("the file was read")):
            self.refused(record, f"runbook {SLUG} {self.root / RUNBOOK!r} exceeds {len(self.body) - 1} bytes", ctx)
        with mock.patch.object(rd, "INPUT_LIMIT", 10), \
                mock.patch.object(rd, "PINS", {"runbooks_sha256": rd.PINS["runbooks_sha256"]}), \
                mock.patch.object(gate.os, "fdopen", side_effect=AssertionError("the file was read")), \
                self.assertRaises(rd.Refusal) as caught:
            rd.pinned_files()
        self.assertIn("docs/runbooks/failover/index.json", str(caught.exception))
        self.assertIn("exceeds 10 bytes", str(caught.exception))
        fstat = os.fstat

        def shrunk(descriptor):
            """The open file's status with one byte fewer, as the size reads before the file grows during its read."""
            info = fstat(descriptor)
            return os.stat_result((*info[:6], info.st_size - 1, *info[7:10]))

        with mock.patch.object(gate.os, "fstat", shrunk):
            self.refused(record, f"runbook {SLUG} {self.root / RUNBOOK!r} grew while it was read", ctx)
        with self.assertRaises(rd.Refusal) as caught:
            gate.read_file(self.root / "docs/runbooks/failover/absent.md", "runbook absent", rd.INPUT_LIMIT)
        self.assertIn("is unreadable", str(caught.exception))

    def test_an_optional_pinned_file_reads_absent_only_when_no_entry_stands_at_its_path(self):
        path = rd.PINS["alarms_sha256"][0]
        pins = {"alarms_sha256": rd.PINS["alarms_sha256"]}
        with mock.patch.object(rd, "ROOT", self.root), mock.patch.object(rd, "PINS", pins):
            self.assertEqual(rd.pinned_files(), {"alarms_sha256": None})
            catalog = self.root / path
            catalog.parent.mkdir(parents=True)
            catalog.write_bytes(b'{"rows": []}')
            self.assertEqual(rd.pinned_files(), {"alarms_sha256": b'{"rows": []}'})
            catalog.unlink()
            # A link whose target is gone is a malformed entry, not an absent catalog: it is refused, so the
            # cross-checks that a present catalog runs are never skipped on it.
            catalog.symlink_to(self.root / "gone.json")
            with self.assertRaises(rd.Refusal) as caught:
                rd.pinned_files()
            self.assertIn(path, str(caught.exception))
            catalog.unlink()
            # A link in a parent component refuses the read as well, whether its target is gone or present.
            parent, moved = catalog.parent, self.root / "moved"
            parent.rename(moved)
            parent.symlink_to(self.root / "gone")
            with self.assertRaises(rd.Refusal):
                rd.pinned_files()
            parent.unlink()
            (moved / catalog.name).write_bytes(b'{"rows": []}')
            parent.symlink_to(moved)
            with self.assertRaises(rd.Refusal):
                rd.pinned_files()

    def test_a_runbook_whose_directory_becomes_a_link_as_it_is_opened_is_refused(self):
        record, ctx = self.pair(entry())
        self.assertEqual(rd.check(record, ctx)["runbooks"], {SLUG: "DRAFT"})
        folder = self.root / RUNBOOK
        folder = folder.parent
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir()
        (elsewhere / Path(RUNBOOK).name).write_bytes(b"# Another file's bytes\n")
        real_open, swapped = os.open, []

        def swapping(path, *args, **kwargs):
            """Open `path`, first putting a link to another directory in place of the runbook directory, as a writer
            who swaps a path component while the check opens the runbook does. The swap precedes the first open
            that names the directory or the runbook."""
            if not swapped and Path(os.fsdecode(path)).name in (folder.name, Path(RUNBOOK).name):
                swapped.append(path)
                folder.rename(self.root / "original")
                folder.symlink_to(elsewhere)
            return real_open(path, *args, **kwargs)

        with mock.patch.object(os, "open", swapping):
            self.refused(record, f"runbook {SLUG} names {RUNBOOK}, which is no file under {rd.RUNBOOKS} in its own "
                         "spelling", ctx)
        self.assertTrue(swapped)

    def test_a_runbook_directory_that_is_a_link_at_every_read_but_the_path_resolution_is_refused(self):
        record, ctx = self.pair(entry())
        folder, original, elsewhere = (self.root / RUNBOOK).parent, self.root / "original", self.root / "elsewhere"
        elsewhere.mkdir()
        (elsewhere / Path(RUNBOOK).name).write_bytes(b"# Another file's bytes\n")
        real_open, real_stat, real_resolve, linked = os.open, os.stat, Path.resolve, []

        def link(put):
            """Put a link to `elsewhere` in place of the runbook directory, or put the directory back."""
            if put and not os.path.islink(folder):
                os.rename(folder, original)
                os.symlink(elsewhere, folder)
                linked.append(put)
            elif not put and os.path.islink(folder):
                os.unlink(folder)
                os.rename(original, folder)

        def named(path):
            return not isinstance(path, int) and Path(os.fsdecode(path)).name in (folder.name, Path(RUNBOOK).name)

        def opening(path, *args, **kwargs):
            link(named(path))
            return real_open(path, *args, **kwargs)

        def reading_status(path, *args, **kwargs):
            link(named(path))
            return real_stat(path, *args, **kwargs)

        def resolving(path, *args, **kwargs):
            link(False)
            return real_resolve(path, *args, **kwargs)

        # Path resolution sees the original directory. The patched `open` and `stat` calls see the same outside
        # file, so their metadata can agree even when the resolved path is inside the repository.
        with mock.patch.object(os, "open", opening), mock.patch.object(os, "stat", reading_status), \
                mock.patch.object(Path, "resolve", resolving):
            self.refused(record, f"runbook {SLUG} names {RUNBOOK}, which is no file under {rd.RUNBOOKS} in its own "
                         "spelling", ctx)
        self.assertTrue(linked)

    def test_an_action_source_over_the_input_limit_is_refused_before_its_read(self):
        source = ROOT / ANCHOR["path"]
        size, fdopen = source.stat().st_size, os.fdopen
        record, ctx = self.pair(entry())

        def unread(descriptor, *args, **kwargs):
            self.assertFalse(os.path.samestat(os.fstat(descriptor), source.stat()), "the action source was read")
            return fdopen(descriptor, *args, **kwargs)

        with mock.patch.object(rd, "INPUT_LIMIT", size):
            self.assertEqual(rd.check(record, ctx)["runbooks"], {SLUG: "DRAFT"})
        with mock.patch.object(rd, "INPUT_LIMIT", size - 1), mock.patch.object(gate.os, "fdopen", unread):
            self.refused(record, f"runbook {SLUG} action source {source!r} exceeds {size - 1} bytes", ctx)

    def test_an_action_names_its_source_by_its_repository_relative_path(self):
        # Another spelling of the same file resolves on one checkout and names nothing on the next.
        for spelling in (str(ROOT / ANCHOR["path"]), "./" + ANCHOR["path"], "scripts/../" + ANCHOR["path"]):
            self.refuse(f"runbook {SLUG} action {spelling} is not its source's repository-relative path",
                        entry(actions=[{**ANCHOR, "path": spelling, "sha256": None}]))

    def test_the_anchor_and_the_digest_judge_the_one_read_of_the_action_source(self):
        source = ROOT / ANCHOR["path"]
        renamed = source.read_bytes().replace(b"\ndef check(", b"\ndef checked(")
        read_open, reads = gate.read_open, []

        def rewritten(versions):
            """`gate.read_open`, returning for the action source the next of `versions` on each read and the file's
            own bytes once they run out, as a file rewritten while the check reads it. Every read of a file passes
            through `gate.read_open`, a read by path included, so `reads` counts each read of the source once."""
            def reader(descriptor, path, *args):
                data = read_open(descriptor, path, *args)
                if Path(path) != source:
                    return data
                reads.append(path)
                return versions[len(reads) - 1] if len(reads) <= len(versions) else data
            return reader

        # The check resolves the anchor against the bytes it hashes. The first read lacks the anchor's symbol and
        # the file on disk declares it, so resolving the anchor from a second read would succeed.
        with mock.patch.object(gate, "read_open", rewritten([renamed])):
            self.refuse(f"runbook {SLUG} is STALE: its action anchor {ANCHOR['path']} {ANCHOR['symbol']!r} does not "
                        "resolve as production code", entry())
        self.assertEqual(len(reads), 1)
        # The entry records the on-disk digest. A STALE result distinguishes hashing the modified read from
        # rereading the file.
        del reads[:]
        with mock.patch.object(gate, "read_open", rewritten([source.read_bytes() + b"# A later line.\n"])):
            report = self.check(entry(**rehearsed(self.body)))
        self.assertEqual(report["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: its action source {ANCHOR['path']} changed after its sha256 was "
                      "recorded", "; ".join(report["open"]["runbooks"]))
        self.assertEqual(len(reads), 1)
        self.assertEqual(self.check(entry())["runbooks"], {SLUG: "DRAFT"})
        # Two anchors in one source judge one read of it. A second read here would lack the second anchor's
        # symbol, as a file rewritten between the two anchors does.
        del reads[:]
        second = {**ANCHOR, "symbol": "def judge", "sha256": None}
        later = source.read_bytes().replace(b"\ndef judge(", b"\ndef judged(")
        self.assertNotEqual(later, source.read_bytes())
        with mock.patch.object(gate, "read_open", rewritten([source.read_bytes(), later])):
            report = self.check(entry(actions=[{**ANCHOR, "sha256": None}, second]))
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT"})
        self.assertEqual(len(reads), 1)

    def test_an_action_source_the_first_look_missed_is_never_read_for_its_anchor(self):
        # The path names nothing when the check first looks and a source declaring the symbol when the anchor is
        # resolved. The check opened no source, so the anchor is judged in the empty bytes the digest covers, and an
        # entry recording the digest of no bytes stays refused.
        repository_path, looks = mf.repository_path, []

        def appearing(path):
            looks.append(path)
            return (f"path {path} does not resolve", None) if len(looks) == 1 else repository_path(path)

        empty = {**ANCHOR, "sha256": sha(b"")}
        with mock.patch.object(mf, "repository_path", appearing):
            self.refuse(f"runbook {SLUG} is STALE: its action anchor {ANCHOR['path']} {ANCHOR['symbol']!r} does not "
                        "resolve as production code", entry(**{**rehearsed(self.body), "actions": [empty]}))
        self.assertGreater(len(looks), 1)
        # The path names test code when the check opens it and a production file when the anchor is resolved, as a
        # link put in its place afterwards would. The anchor is judged at the place of the file the check opened.
        test_code = {"path": "scripts/test-readiness.py", "symbol": "def state", "sha256": None}
        del looks[:]

        def moved(path):
            looks.append(path)
            return repository_path(path if len(looks) == 1 else ANCHOR["path"])

        with mock.patch.object(mf, "repository_path", moved):
            self.refuse(f"runbook {SLUG} is STALE: its action anchor {test_code['path']} {test_code['symbol']!r} does "
                        "not resolve as production code: producer scripts/test-readiness.py is test code",
                        entry(actions=[test_code]))
        # A directory at the path is no source to open, whatever stands there when the anchor is resolved.
        self.refuse(f"runbook {SLUG} action source scripts is no file in its own spelling",
                    entry(actions=[{"path": "scripts", "symbol": "def check", "sha256": None}]))

    def test_a_draft_entry_holds_no_action_digest(self):
        for digest in (ACTION["sha256"], "0" * 64):
            self.refuse(f"runbook {SLUG} is DRAFT with the sha256 of its action source {ANCHOR['path']}",
                        entry(actions=[{**ANCHOR, "sha256": digest}]))
        self.refuse(f"runbook {SLUG} is verified without the sha256 of its action source {ANCHOR['path']}",
                    entry(**{**rehearsed(self.body), "actions": [{**ANCHOR, "sha256": None}]}))

    def test_a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations(self):
        slug = SLUG
        limited = {**rehearsed(self.body), "status": "VERIFIED WITH LIMITATIONS",
                   "limitations": ["the release path is unrehearsed"]}
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        record, ctx = self.pair(entry(alarms=["hold-device"], **limited),
                                alarms=alarm_catalog(("hold-device", "page", slug)), record=lifted)
        self.refused(record, f"gate runbooks is lifted while runbook {slug} reads VERIFIED WITH LIMITATIONS, so it "
                     "holds the gate until a later rehearsal lets it read VERIFIED: the release path is unrehearsed",
                     ctx)
        unlifted = self.check(entry(alarms=["hold-device"], **limited),
                              alarms=alarm_catalog(("hold-device", "page", slug)))
        self.assertEqual(unlifted["runbooks"], {slug: "VERIFIED WITH LIMITATIONS"})

    def test_a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate(self):
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        tabletop = entry(alarms=["hold-device"], **rehearsed(self.body))
        live = entry(alarms=["hold-device"], **{**rehearsed(self.body), "rungs": ["tabletop", "isolated-live"]})
        why = (f"runbook {SLUG} reads VERIFIED without the isolated-live or game-day rung, which paging alarm "
               "hold-device asks of it before the first writable wave")
        paging = alarm_catalog(("hold-device", "page", SLUG))
        self.assertIn(why, self.check(tabletop, alarms=paging)["open"]["runbooks"])
        self.refuse(f"gate runbooks is lifted while {why}", tabletop, alarms=paging, record=lifted)
        self.assertNotIn("runbooks", self.check(live, alarms=paging, record=lifted)["open"])
        game_day = {**rehearsed(self.body), "rungs": ["tabletop", "game-day"]}
        self.assertNotIn("runbooks", self.check(entry(alarms=["hold-device"], **game_day), alarms=paging,
                                                record=lifted)["open"])
        # A runbook that only ticket rows link keeps the non-author tabletop as its minimum rung.
        ticket = alarm_catalog(("hold-device", "ticket", SLUG))
        self.assertNotIn("runbooks", self.check(tabletop, alarms=ticket, record=lifted)["open"])
        # A DRAFT entry keeps the gate open regardless of its rungs.
        draft = self.check(entry(alarms=["hold-device"]), alarms=paging)["open"]["runbooks"]
        self.assertIn(f"runbook {SLUG} is DRAFT", draft)
        self.assertFalse([reason for reason in draft if "without the isolated-live or game-day rung" in reason])

    def test_a_runbook_with_an_irreversible_or_high_blast_radius_step_needs_a_live_rung(self):
        for effect in ("IRREVERSIBLE, TWO-PERSON-REQUIRED", "REVERSIBLE, HIGH-BLAST-RADIUS"):
            with self.subTest(effect):
                body = self.body + f"\n| Highest effect and overlays | {effect} |\n".encode()
                (self.root / RUNBOOK).write_bytes(body)
                report = self.check(entry(**rehearsed(body)), alarms=alarm_catalog())
                self.assertIn(f"runbook {SLUG} reads VERIFIED without the isolated-live or game-day rung, which its "
                              "IRREVERSIBLE or HIGH-BLAST-RADIUS step asks of it before the first writable wave",
                              report["open"]["runbooks"])
                live = {**rehearsed(body), "rungs": ["tabletop", "isolated-live"]}
                self.assertFalse([why for why in self.check(entry(**live), alarms=alarm_catalog())["open"]["runbooks"]
                                  if "rung" in why])
        body = self.body + b"\n| Highest effect and overlays | REVERSIBLE |\n"
        (self.root / RUNBOOK).write_bytes(body)
        report = self.check(entry(**rehearsed(body)), alarms=alarm_catalog())
        self.assertFalse([why for why in report["open"]["runbooks"] if "rung" in why])

    def test_a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line(self):
        title, rest = b"# Hold on one impaired volume\n\n", b'\n<a id="rb-hold-device"></a>\n\n## RB hold store\n'
        lead = f"runbook {SLUG} reads VERIFIED without the isolated-live or game-day rung, which "
        risky = lead + "its IRREVERSIBLE or HIGH-BLAST-RADIUS step asks of it before the first writable wave"
        unstated = lead + ("its header, stating no READ-ONLY or REVERSIBLE effect in the row `Highest effect and "
                           "overlays` of the table under its title, asks of it before the first writable wave")
        mild, row = b"| Highest effect and overlays | REVERSIBLE |\n", b"| Highest effect and overlays | IRREVERSIBLE |"
        others = [name for name in rd.HEADER_ROWS if name != rd.EFFECT]

        def rung_reasons(body, **changes):
            (self.root / RUNBOOK).write_bytes(body)
            reasons = self.check(entry(**{**rehearsed(body), **changes}), alarms=alarm_catalog())["open"]["runbooks"]
            return [why for why in reasons if "rung" in why]

        def valued(value):
            return header(b"| Highest effect and overlays | " + value + b" |\n")

        # The header table stands under the title with the README's rows, and its effect row states one of the two
        # mild classes in plain text.
        for value in (b"REVERSIBLE", b"READ-ONLY", b"REVERSIBLE, TWO-PERSON-REQUIRED (step 3)",
                      b"REVERSIBLE (a restart of the service); step F2 REVERSIBLE, TWO-PERSON-REQUIRED (a key change)"):
            for ending in (b"\n", b"\r\n"):
                with self.subTest(value=value, ending=ending):
                    self.assertEqual(rung_reasons((title + valued(value) + rest).replace(b"\n", ending)), [])
        # An IRREVERSIBLE effect or a HIGH-BLAST-RADIUS overlay on any line that names the row needs a live rung:
        # in the header table or outside it, shown or hidden, in any spelling of the row, the name or the class,
        # beside a mild header too.
        for rows in (row + b"\n", row.replace(b"overlays |", b"overlays  |") + b"\n",
                     b"|Highest effect and overlays|IRREVERSIBLE|\n", row + b"\r\n", b"  " + row + b"  \n",
                     b"| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS |\n",
                     b"Highest effect and overlays | IRREVERSIBLE\n",
                     b"| Highest  effect and overlays | IRREVERSIBLE |\n",
                     b"| highest effect and overlays | IRREVERSIBLE |\n",
                     b"| Highest effect and overlays | REVERSIBLE, then irreversible |\n",
                     b"| Highest effect and overlays | REVERSIBLE; HIGH BLAST RADIUS |\n",
                     b"- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED (the release)\n",
                     b"- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS\n", b"- **Effect:** I&#82;REVERSIBLE\n",
                     b"- **Effect:** IRREV**ERS**IBLE\n", b"- **Effect:** HIGH\\-BLAST\\-RADIUS\n",
                     b"- **Effect:** IRRE[VERS](https://example.com)IBLE\n",
                     b"- **Effect:** HIGH-[BLAST](https://example.com)-RADIUS\n",
                     b"- **Effect:** IRRE[VERS]IBLE\n", b"- **Effect:** IRRE[**VERS**](https://example.com)IBLE\n",
                     b"- **Effect:** IRRE[VERS][]IBLE\n",
                     b"- **Effect:** IRRE[](https://example.com/" + b"a" * 320 + b")VERSIBLE\n",
                     b"- **Effect:** IRRE[](a)[](b)[](c)[](d)[](e)[](f)VERS**`~_[]_~`**IBLE\n",
                     b"Step 4 of RB-retirement is IRREVERSIBLE.\n"):
            with self.subTest(rows):
                for body in (title + header(rows) + rest, title + header(mild + rows) + rest,
                             title + header() + rest + b"\n" + rows,
                             title + header() + rest + b"\n```\n" + rows + b"```\n",
                             title + header() + rest + b"\n<!--\n" + rows + b"-->\n"):
                    self.assertEqual(rung_reasons(body), [risky])
                    self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        # A paragraph runs on behind a quote marker and behind a closed anchor that leads its line, so the page
        # shows the words of the class side by side, and a mild header over them is held by the step.
        for text in (b"> Step 1: Effect is HIGH\n> BLAST RADIUS.\n",
                     b'Step 1: Effect is HIGH\n<a id="step-1"></a>BLAST RADIUS.\n',
                     b'> Step 1: Effect is HIGH\n> <a id="step-1"></a>BLAST\n>RADIUS.\n',
                     # The markers of a nested quote, and those of a quote inside a list item behind its blanks.
                     b"> > Step 1: Effect is HIGH\n> > BLAST\n>> RADIUS.\n",
                     b"- > Step 1: Effect is HIGH\n  > BLAST\n\t>RADIUS.\n"):
            with self.subTest(text):
                body = title + header() + rest + b"\n" + text
                self.assertEqual(rung_reasons(body), [risky])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        # A file whose header table states no mild effect in that form reads as the riskiest: a file with no row;
        # a row outside the table under the title; a row the page hides, shows as code or quotes; a table that is
        # not the README's; a value that is no plain mild class; a row whose name the page shows as the effect's.
        bare = title + header(b"") + rest
        hidden = (b"```\n" + mild + b"```\n", b"~~~~ text\n" + mild + b"~~~~\n", b"<!--\n" + mild + b"-->\n",
                  b"<!-- " + mild.rstrip() + b" -->\n", b"Some text <!--\n" + mild + b"-->\n", b"    " + mild,
                  b"\t" + mild, b"The header row reads `" + mild.rstrip() + b"`.\n", mild,
                  b"Highest effect and overlays: REVERSIBLE\n", b"[x]: other.md \"\n" + mild + b"\"\n",
                  b"| Row | Content |\n| --- | --- |\n" + mild)
        table = b"| Row | Content |\n| --- | --- |\n"
        for body in (bare, title + rest, *(bare + b"\n" + text for text in hidden),
                     title + mild + rest, title + table + mild + rest,
                     title + header().replace(b"| --- | --- |\n", b"") + rest,
                     title + header().replace(table, b"| Row |\n| --- |\n") + rest,
                     title + header().replace(table, b"| Row | Content | Note |\n| --- | --- | --- |\n") + rest,
                     title + header().replace(table, b"|Row|Content|\n|---|---|\n") + rest,
                     title + b"Some text.\n\n" + header() + rest, b"\n" + title + header() + rest,
                     title.rstrip(b"\n") + b"\n" + header() + rest, b"## Hold\n\n" + header() + rest,
                     b"# Hold <details>\n\n" + header() + rest,
                     title + b"Some text <!--\n" + header() + b"-->\n" + rest,
                     title + header().replace(b"| Owner | x |\n", b"| Owner | x |\n\n") + rest,
                     title + header().replace(b"| Owner | x |\n", b"| Owner | </td></tr></table><details> |\n") + rest,
                     title + header().replace(b"| Owner | x |\n", b"") + rest,
                     title + header(names=[*others, "Note"]) + rest,
                     title + header(names=[others[1], others[0], *others[2:]]) + rest,
                     title + valued(b"<!-- REVERSIBLE -->") + rest, title + valued(b"`REVERSIBLE`") + rest,
                     title + valued(b"REVERSIBLE | a third cell") + rest, title + valued(b"NONE") + rest,
                     title + valued(b"REVERSIBLEX") + rest, title + valued(b"REVERSIBLE [1](#note)") + rest,
                     title + header(b"|Highest effect and overlays|REVERSIBLE|\n") + rest,
                     title + header(b"| Highest effect and overlays  | READ-ONLY |\n") + rest,
                     title + header(b"| Highest  effect and overlays | READ-ONLY |\n") + rest,
                     title + header(b"| highest effect and overlays | READ-ONLY |\n") + rest,
                     title + header(mild + b"| Highest effect and overlays  | everything it touches |\n") + rest,
                     title + header(mild + b"| Highest  effect and overlays | everything it touches |\n") + rest,
                     title + header(mild + b"| Highest effect and overlay&#115; | everything |\n") + rest,
                     title + header(mild + b"Highest effect and overlay&#115; | everything\n") + rest,
                     title + header(mild + mild) + rest,
                     title + header(mild + b"| Highest effect and overlays | &#74;RREVERSIBLE |\n") + rest):
            with self.subTest(body):
                self.assertEqual(rung_reasons(body), [unstated])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "isolated-live"]), [])
        for value in (b"REVERSIBLE, HIGH\\-BLAST\\-RADIUS", b"REVERSIBLE, &#73;RREVERSIBLE"):
            with self.subTest(value):
                self.assertEqual(rung_reasons(title + valued(value) + rest), [risky])
        # A mild effect also asks that the page show the file's text as the scan reads it: outside code spans and
        # fenced blocks, no tag but an anchor that leads its line, and no link but `[text](destination)` with a
        # destination free of spaces, quotes, parentheses, angle brackets and backslashes; and on every line,
        # inside a code span or a fenced block too, no comment opener and no run of three backticks or tildes
        # off the first column. Under other markup the page can show a class that the text spells another way.
        marked = lead + ("its text, holding what this check does not read in full (an HTML tag outside a code "
                         "span, a comment opener anywhere, a run of three backticks or tildes off the first column "
                         "of a line, a link other than `[text](destination)` with a plain destination, a `<` or "
                         "such a link on a line that keeps a backtick outside its code spans or opens one inside "
                         "a link, a tag, a web address or a footnote's label, or after such a line, up to the next "
                         "blank line or fenced block, or a character outside ASCII), asks of it before the first "
                         "writable wave")
        for text in (b"- **Effect:** IRRE[](https://x/foo(and(bar)))VERSIBLE\n", b"Read <b>this</b> first.\n",
                     b'- **Effect:** IRRE[VERS](https://example.com "a title")IBLE\n',
                     b"- **Effect:** IRRE[VERS](https://example.com/a_(b))IBLE\n",
                     b"- **Effect:** IRRE[VERS](<https://example.com/a b>)IBLE\n",
                     b"- **Effect:** IRRE[VERS](a\\)b)IBLE\n", b"- **Effect:** IRRE[VERS][note]IBLE\n",
                     b"- **Effect:** IRRE[VERS][" + b"a" * 320 + b"]IBLE\n",
                     b"- **Effect:** IRRE<b\n>VERS</b>IBLE\n", b"- **Effect:** IRRE<!-- a > b\nc -->VERSIBLE\n",
                     b'- **Effect:** IRRE<span title=">">VERS</span>IBLE\n',
                     b"- **Effect:** IRRE<span title='a>b' lang=\"<en>\">VERS</span>IBLE\n",
                     b'- **Effect:** HIGH<wbr title="a\n>">-BLAST-RADIUS\n',
                     b"- **Effect:** IRRE![](mark.png)VERSIBLE\n", b"- **Effect:** IRRE[](a%29b)VERSIBLE\n",
                     b"- **Effect:** I&#82;RE[](a&rpar;b)VERSIBLE\n",
                     "- **Effect:** IRREVERS\u0406BLE\n".encode(), "- **Effect:** IRRE\u034fVERSIBLE\n".encode(),
                     b"- **Effect:** IRREVERS&#1030;BLE\n", b"- **Effect:** &#8238;ELBISREVERRI\n",
                     "Wait \u2014 then go.\n".encode(), b"Wait &mdash; then go.\n",
                     b"Read this <!-- or that --> first.\n", b"<!-- a note -->\n", b"<!--\na note\n-->\n",
                     b"IRRE<script>x</script>VERSIBLE\n", b"<details>\nMore.\n</details>\n", b"x < y\n",
                     b"See <https://example.com>.\n", b"- ```\n  ls\n  ```\n", b"   ```\nls\n   ```\n",
                     b"See [the note][note].\n\n[note]: other.md\n", b"See [the note][].\n", b"![a mark](mark.png)\n",
                     b'See [the note](other.md "The note").\n', b"See [the note](<other file.md>).\n",
                     b"See [the note](other\\).md).\n", b"See [the note](other(1).md).\n",
                     b"See [the note](\nother.md).\n",
                     b"Run `ls\n<b>` now.\n", b"Run \\`<b>\\` now.\n", b'<a id="x" class="y"></a>\n',
                     b'Read <a id="x"></a> this.\n', b"~~~\n<!--\n~~~\n",
                     b"Then [the site](https://example.com/a?b=c&d=e) opens.\n",
                     b"Then [the site](https://example.com/a%20b) opens.\n",
                     # An angle bracket is no character of a plain destination.
                     b"See [the note](a>b.md).\n", b"See [the note](a<b.md).\n",
                     # A comment opener is held inside a code span, as inside the fenced block above, and a run
                     # of three backticks or tildes off the first column inside either and in a sentence.
                     b"Write `<!--` first.\n", b"Run ```ls``` now.\n", b"Strike ~~~this~~~ out.\n",
                     b"~~~\nprintf '```'\n~~~\n",
                     # A code span is one the scan pairs on one line. The page pairs a backtick with one on a
                     # later line of its paragraph, and opens a span behind a backslash that another backslash
                     # escapes, so it can show as a tag what the scan reads as code between two backticks of a
                     # line: here the tag that splits a class name. A line that keeps a backtick outside the
                     # spans of its line is held with every `<` on it, a `<` ahead of that backtick too, and so
                     # is each line after it in its run of lines: a span that wraps over one line end, one that
                     # wraps over two and leaves the last line's backticks in pairs, and a span behind an
                     # escaped backslash or an escaped backtick. A line that holds a form feed alone is no
                     # blank line on the page and ends no run.
                     b"See `foo\nbar` I<span></span>RREVERSIBLE `baz`\n",
                     b"See `foo\nbar\nbaz` I<span></span>RREVERSIBLE `qux` and `quux\n",
                     b"See \\\\`a` I<span></span>RREVERSIBLE `b`\n", b"See \\``a` I<span></span>RREVERSIBLE `b`\n",
                     b"See `foo\n\x0c\nbar `<dir>` baz\n", b"Run `ls <dir>` now and `ls\n-l` then.\n",
                     # The page takes a backtick into the markup it has begun to read, and pairs the others
                     # without it: a link's destination, with a title behind it too, the tag of the anchor
                     # that leads a line, and a web address, which runs to the next blank. The scan pairs
                     # that backtick with the next one and reads as code the tag between them.
                     b"See [a](x`y) I<span></span>RREVERSIBLE [b](z`w).\n",
                     b'See [a](x`y "t") I<span></span>RREVERSIBLE `z).\n',
                     b'<a id="a`b"></a> I<span></span>RREVERSIBLE `c"></a>\n',
                     b"See https://a.example/`b I<span></span>RREVERSIBLE https://a.example/`c.\n",
                     b"See www.a.example/`b I<span></span>RREVERSIBLE `c.\n",
                     # The page reads the label of a footnote's definition ahead of the line's text, a
                     # backtick in it too, and shows the text behind the label with the footnotes.
                     b"See [^a`b].\n\n[^a`b]: `c` I<span></span>RREVERSIBLE `d\n"):
            with self.subTest(text):
                body = title + header() + rest + b"\n" + text
                self.assertEqual(rung_reasons(body), [marked])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        for text in (b"Run `ls <dir>` and ``a ` <b>`` now.\n", b"```sh\nls <dir> > out\n<b>\n```\n",
                     b"~~~\n[a][b] ![c](d)\n~~~\n", b'<a id="more"></a>\n### More\n', b'-  <a name="more"></a> More.\n',
                     b"See [the note](other.md#part) and [RB-x](./RB-x.md).\n",
                     b"Then [the site](https://example.com/a/b?c=d#e) and a &amp; b &lt; c.\n",
                     b"- [ ] A box, a note[^1] and a ] bracket [here].\n", b"Wait! Then go.\n",
                     # A quote marker joins words and no two letters of one.
                     b"IRRE>VERSIBLE and HIGH-BLA>ST-RADIUS name no class.\n",
                     # A `>` inside a line is text the page shows, alone or as the head of an arrow.
                     b"HIGH > BLAST RADIUS and high -> blast > radius name no class.\n",
                     # A line the scan pairs no span on is held for a `<` or a link of another form alone, and
                     # a run of such lines ends at a blank line, of spaces and tabs too, and at a fenced block,
                     # where the page's paragraph has ended.
                     b"Run `ls\n-l` now, then [the note](other.md).\n", b"See `foo\nbar\n\nRun `ls <dir>` now.\n",
                     b"See `foo\nbar\n \t\nRun `ls <dir>` now.\n", b"See `foo\n```\nls\n```\nRun `ls <dir>` now.\n",
                     # A span opens behind a link its line has closed and behind an address a blank has
                     # ended, and a span that holds the opening of a link is code on the page too.
                     b"See [the note](other.md) and run `ls <dir>` now.\n",
                     b"See https://example.com/a and run `ls <dir>` now.\n",
                     b"Write `[a](b` and `c) <dir>` so.\n",
                     # A span opens behind a footnote's label that its bracket has closed.
                     b"A note[^1] and run `ls <dir>` now.\n",
                     # The scan models no table: the page ends a cell at a pipe inside a span, so the tag of
                     # this row is live there, and the scan reads the span whole.
                     b"| a | b |\n| --- | --- |\n| x ` y | <b>z</b> | v ` w |\n"):
            with self.subTest(text):
                self.assertEqual(rung_reasons(title + header() + rest + b"\n" + text), [])
        # Each character begins at most one form of markup, so a long run of it after the letters of a class name
        # has one reading, and the scan ends where the run ends.
        for run, effect in (("[]" * 2000, "marked"), ("<!--><x-->" * 2000, "marked"), ("](a)" * 2000, "mild"),
                            ("*" * 4000, "mild"), ("<!--" * 2000, "marked")):
            with self.subTest(run[:12]):
                self.assertEqual(rd.stated_effect((title + header() + rest).decode() + f"hi{run}x and i{run}x\n"),
                                 effect)
        # Between two words a line's quote markers and a closed anchor begin no other form either, and a `>`
        # inside a line ends the scan.
        for run, effect in (("> " * 4000, "mild"), ('<a id="a"></a>' * 2000, "marked"), ("<a " * 2000, "marked"),
                            ("\n> " * 4000, "mild"), ("\n" + " >" * 4000, "mild"), ("\n" + " " * 8000, "mild")):
            with self.subTest(run[:12]):
                self.assertEqual(rd.stated_effect((title + header() + rest).decode() + f"high{run}x\n"), effect)
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        (self.root / RUNBOOK).write_bytes(bare)
        ticket = alarm_catalog(("hold-device", "ticket", SLUG))
        self.refuse(f"gate runbooks is lifted while {unstated}", entry(alarms=["hold-device"], **rehearsed(bare)),
                    alarms=ticket, record=lifted)

    def test_the_header_rows_the_check_reads_are_the_rows_of_the_readmes_header_contract(self):
        readme = committed(f"{rd.RUNBOOKS}README.md")
        table = readme[readme.index("| Row | Content |"):].split("\n\n")[0].splitlines()
        self.assertEqual(tuple(table[:2]), rd.HEADER)
        self.assertEqual(tuple(line.split("|")[1].strip() for line in table[2:]), rd.HEADER_ROWS)

    def test_every_committed_runbook_states_its_effect_in_the_header_table_under_its_title(self):
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        stated = {e["file"]: rd.stated_effect(committed(e["file"])) for e in entries}
        self.assertEqual({path for path, effect in stated.items() if effect is None}, set())
        counts = {effect: sorted(stated.values()).count(effect) for effect in ("mild", "risky")}
        self.assertEqual(counts, {"mild": 12, "risky": 16})

    def test_a_procedure_a_paging_row_reaches_through_its_guide_needs_a_live_rung(self):
        guide, name, alarm = "docs/runbooks/failover/RB-route-device.md", Path(RUNBOOK).name, "volume-impaired"
        head = "# Device\n\n| Alarm | Severity | Means | Read first | Procedure |\n| --- | --- | --- | --- | --- |\n"
        line = f"| `{alarm}` | page | x | y | [{SLUG}]({name}#rb-hold-device) |\n"
        guide_entry = entry("RB-route-device", file=guide, kind="investigation", alarms=[alarm])
        paging = alarm_catalog((alarm, "page", "RB-route-device"))
        tabletop = entry(**rehearsed(self.body))
        live = entry(**{**rehearsed(self.body), "rungs": ["tabletop", "game-day"]})
        other = entry("RB-other", file="docs/runbooks/failover/other.md", **rehearsed(self.body))

        def through(text, procedure=tabletop, alarms=paging):
            """The ids the check holds to a live rung through the guide whose text is `text`, with the fixture
            procedure as `procedure` and RB-other, in another file, verified at the tabletop alone."""
            (self.root / guide).write_bytes(text.encode())
            reasons = self.check(guide_entry, other, procedure, alarms=alarms)["open"]["runbooks"]
            lead = f"reads VERIFIED without the isolated-live or game-day rung, which paging alarm {alarm} asks "
            return sorted(why.split()[1] for why in reasons if lead + "of it through RB-route-device before" in why)

        self.assertEqual(through(head + line), [SLUG])
        self.assertEqual(through(head + line, live), [])
        # In a guide in plain text, the line that names the alarm holds the procedure's file in a plain link or
        # bare, in a row of any shape, and each name may be split by emphasis marks or a plain link.
        for cell in (f"[{SLUG}](./{name}#rb-hold-device)", f"[RB-third](missing.md), then [{SLUG}](./{name})", name,
                     "**hold**-device.md", "[hold](notes.md)-device.md"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [SLUG])
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n", live), [])
        # The file's name counts as a whole name: behind a directory, before an anchor or a sentence's end, and
        # inside no longer name.
        for cell in (f"see {rd.RUNBOOKS}{name}.", f"../failover/{name}#rb-hold-device", f"({name}), then"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [SLUG])
        self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | Open {name}... |\n"), [SLUG])
        # The closed anchor that may lead a line shows nothing, so a file's name or an alarm's id in its `id` is
        # none on the page.
        self.assertEqual(through(f'{head}<a id="{name}"></a> `{alarm}` pages.\n'), [])
        self.assertEqual(through(f'{head}<a id="{alarm}"></a> Open {name}.\n'), [])
        self.assertEqual(through(f'{head}<a id="x"></a> `{alarm}`: open {name}.\n'), [SLUG])
        # An id the line-by-line scan cannot find, as one that holds a line end, reaches every procedure.
        for odd in ("volume\nimpaired", "volume\rimpaired", "volume impaired", "volume.impaired"):
            with self.subTest(odd):
                broken = alarm_catalog((odd, "page", "RB-route-device"))
                (self.root / guide).write_bytes((head + line).encode())
                reasons = self.check(entry("RB-route-device", file=guide, kind="investigation", alarms=[odd]), other,
                                     tabletop, alarms=broken)["open"]["runbooks"]
                self.assertEqual(sorted(why.split()[1] for why in reasons if "through RB-route-device before" in why),
                                 [SLUG, "RB-other"])
        for cell in (f"old-{name}", f"old.{name}", f"{name}.bak", f"x{name}", f"{name}x", f"{name}..bak",
                     f"{name}.-bak", f"{name}/x",
                     f"[the copy](old-{name}.bak)"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [])
        for row in (f"|`{alarm}`|page|x|y|[{SLUG}]({name})|\n", f"   {line}", f"1. Rows:\n\n    {line}",
                    f"`{alarm}` | page | x | y | [{SLUG}]({name})\n",
                    f"| `{alarm}` | page | x | y | [{SLUG}]({name}) | a sixth cell |\n",
                    f"| `{alarm}` | page | a \\| b | y | [{SLUG}]({name}) |\n",
                    f"| volume&#45;impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| volume\\-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| _{alarm}_ | page | x | y | [{SLUG}]({name}) |\n",
                    f"| __{alarm}__ | page | x | y | [{SLUG}]({name}) |\n",
                    f"| volume-**impaired** | page | x | y | [{SLUG}]({name}) |\n",
                    f"| `volume`-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| [volume](https://example.com)-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| [volume](notes.md)-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| [volume](https://example.com/{'a' * 320})-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| `{alarm}` | ticket | x | y | [{SLUG}]({name}) |\n"):
            with self.subTest(row):
                self.assertEqual(through(head + row), [SLUG])
        # No fenced block at the first column hides a line from the scan, whatever fences stand around or above it.
        for text in (f"# Device\n\n```\n{line}```\n", f"# Device\n\n````md\n```\n````\n\n{head[10:]}{line}",
                     f"# Device\n\n~~~md\n```\n~~~\n\n{head[10:]}{line}"):
            with self.subTest(text):
                self.assertEqual(through(text), [SLUG])
        # A line that names the alarm and holds a bracket outside a plain inline link can reach a procedure the
        # line does not spell out, so every procedure the guide names anywhere is held for the alarm.
        for text in (f"{head}| `{alarm}` | page | x | y | [repair] |\n\n[repair]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [repair] |\n\n[repair]: hold&#45;device.md\n",
                     f"{head}| `{alarm}` | page | x | y | [re`pair](x.md) `] |\n\n[re`pair](x.md) `]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [Open [the] procedure]({name}) |\n",
                     f"{head}| `{alarm}` | page | x | y | [Open] the procedure |\n\nElsewhere: [{SLUG}]({name}).\n"):
            with self.subTest(text):
                self.assertEqual(through(text), [SLUG])
        # A guide outside plain text reaches every procedure of the index for every paging alarm it answers: under
        # a tag, a comment, an image, a reference link, a link with a title, an angle destination or an escape, an
        # indented fence or a character outside ASCII, the page can show an id or a file name that no reading of
        # the text holds, on the alarm's line or on another.
        for cell in (f"[{SLUG}](<{name}#rb-hold-device>)", f'[{SLUG}]({name}#rb-hold-device "The hold")',
                     f"[{SLUG}]({name} 'The hold')", f"[{SLUG}](<./{name}>)", f"[{SLUG}](hold&#45;device.md)",
                     f"[{SLUG}](hold%2Ddevice.md)", f"[{SLUG}](hold\\-device.md)", f'<a href="{name}">{SLUG}</a>',
                     f"<https://example.com/tree/{rd.RUNBOOKS}{name}>", 'hold-<span title=">">device.md',
                     "hold-<!-- -->device.md", '<a href="hold-&#9;device.md">open</a>', "hold-<b\n>device.md"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [SLUG, "RB-other"])
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n", live), ["RB-other"])
        for text in (f"{head}| volume<!-- -->-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| volume<wbr>-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| volume&shy;-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| volume&#8203;-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f'{head}| volume-[impaired](notes.md "a (short) note") | page | x | y | [{SLUG}]({name}) |\n',
                     f"{head}| volume-[**impaired**](a\\)b) | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume][note]-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume][]-[impaired] | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume][{'a' * 320}]-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume](https://example.com/a(b(c)))-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f'{head}| volume-[impaired](notes.md "a) note") | page | x | y | [{SLUG}]({name}) |\n',
                     f"{head}| volume![](mark.png)-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f'<table>\n<tr><td>{alarm}</td><td><a href="{name}">open</a></td></tr>\n</table>\n',
                     f'<table>\n<tr><td>{alarm}</td><td>page</td>\n<td><a href="{name}">open</a></td></tr>\n</table>\n',
                     f"# Device\n\n<!--\n{line}-->\n", f"# Device\n\n- ```\n  {line}  ```\n",
                     f"# Device\n\n```{alarm}``` is the id the pager shows.\n\n{head[10:]}{line}",
                     f"{head}| `{alarm}` | page | x | y | [Open the procedure][repair] |\n\n[repair]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [Open the procedure][repair] |\n\n[repair]:\n  {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [Check](missing.md), then [Open][repair] |\n\n"
                     f"[repair]: <./{name}> 'The hold'\n",
                     f"{head}| `{alarm}` | page | x | y | [repair](<x) |\n\n[repair]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [repair](x\\) |\n\n[repair]: {name}\n",
                     f'{head}| `{alarm}` | page | x | y | [repair](x "t\\") |\n\n[repair]: {name}\n',
                     f"The alarm `{alarm}` opens [the procedure](\n{name}).\n",
                     f"{head}{line}\nSee the caf\u00e9 note.\n", f"{head}{line}\nSee <b>this</b> first.\n",
                     # A tag the scan reads as code between two backticks of a line is live on the page where
                     # a span wraps onto that line, or onto an earlier line of its run of lines.
                     f"{head}{line}\nSee `foo\nbar` <b>this</b> `baz`.\n",
                     f"{head}{line}\nSee `foo\nbar\nbaz` <b>this</b> `qux` and `quux\n"):
            with self.subTest(text):
                self.assertEqual(through(text), [SLUG, "RB-other"])
        both = f"| `{alarm}` | page | x | y | [Open][repair] |\n\n[repair]: {name}\n\nSee also [RB-other](other.md).\n"
        self.assertEqual(through(head + both), [SLUG, "RB-other"])
        # A line read in full holds what it names and no more: another procedure, a file outside the index, a
        # longer id, another alarm's row, and a file the guide names on a line without the alarm.
        self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | [RB-other](other.md) |\n"), ["RB-other"])
        for text in (f"{head}| `{alarm}` | page | x | y | [RB-third](missing.md) |\n",
                     f"{head}| `{alarm}s` | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| `a-{alarm}` | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| `{alarm}_2` | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| `{alarm}` | page | x | y | Observation |\n\nElsewhere: [{SLUG}]({name}).\n",
                     f"{head}| `other-alarm` | page | x | y | [{SLUG}]({name}) |\n", "# Device\n",
                     f"{head}| `{alarm}` | page | `volume#<volume id>` | y | [RB-third](missing.md) |\n"
                     f"| `other-alarm` | ticket | x | y | [{SLUG}]({name}) |\n"):
            with self.subTest(text):
                self.assertEqual(through(text), [])
        # The catalog's row states the severity: a ticket alarm holds nothing through its guide.
        ticket = alarm_catalog((alarm, "ticket", "RB-route-device"))
        self.assertEqual(through(head + line, alarms=ticket), [])
        (self.root / guide).write_bytes((head + line).encode())
        reasons = self.check(guide_entry, tabletop, alarms=ticket)["open"]["runbooks"]
        self.assertFalse([why for why in reasons if "rung" in why])
        # A file named for an alarm's id names that alarm on every line that holds the file.
        named = alarm_catalog(("hold-device", "page", "RB-route-device"))
        (self.root / guide).write_bytes(f"{head}| `other-alarm` | ticket | x | y | [{SLUG}]({name}) |\n".encode())
        held = self.check(entry("RB-route-device", file=guide, kind="investigation", alarms=["hold-device"]), tabletop,
                          alarms=named)["open"]["runbooks"]
        self.assertTrue([why for why in held if "paging alarm hold-device asks of it through RB-route-device" in why])

    def test_the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        by_id = {e["id"]: e for e in entries}
        files = {e["file"] for e in entries if e["kind"] == "procedure"}
        pairs = set()
        for row in catalog["rows"]:
            guide = by_id[row["runbook"]]
            if row["severity"] != "page" or guide["kind"] != "investigation":
                continue
            text = committed(guide["file"])
            line = next(line for alarm, line in table_lines(text) if alarm == row["id"])
            linked = linked_files(cells_of(line)[4], guide["file"]) & files
            # The check reaches exactly the procedures the row's procedure cell links, with no line unread.
            self.assertEqual(rd.routed(text, row["id"], files), linked, row["id"])
            pairs |= {(row["id"], file) for file in linked}
        self.assertEqual((len({alarm for alarm, _ in pairs}), len(pairs)), (12, 16))

    def test_an_unresolved_action_anchor_reads_stale_with_the_anchor_named(self):
        anchor = {"path": "scripts/readiness.py", "symbol": "def release_hold", "sha256": None}
        self.refuse(f"runbook {SLUG} is STALE: its action anchor scripts/readiness.py "
                    "'def release_hold' does not resolve", entry(actions=[anchor]))

    def test_an_action_anchor_in_test_code_reads_stale(self):
        anchor = {"path": "scripts/test-readiness.py", "symbol": "def state", "sha256": None}
        self.refuse(f"runbook {SLUG} is STALE: its action anchor scripts/test-readiness.py 'def "
                    "state' does not resolve as production code: producer scripts/test-readiness.py is test code",
                    entry(actions=[anchor]))

    def test_a_rehearsal_names_its_executor_and_author(self):
        for blank in ({"executor": "  "}, {"author": "\t"}):
            self.refuse("rehearsal names no executor and author", entry(**rehearsed(self.body, **blank)))

    def test_a_rehearsal_executed_by_its_author_is_refused(self):
        for executor in ("operator-a", " Operator-A"):
            self.refuse(f"runbook {SLUG} was rehearsed by its author: a rehearsal counts only "
                        "when someone other than the author executes it",
                        entry(**rehearsed(self.body, executor=executor)))

    def test_entries_sharing_a_file_agree_on_verification_and_rehearsal(self):
        one = entry(**rehearsed(self.body))
        two = entry("RB-hold-store", **rehearsed(self.body))
        self.assertEqual(len(self.check(one, two)["runbooks"]), 2)
        differ = f"runbook entries {SLUG} and RB-hold-store of {RUNBOOK} differ"
        self.refuse(differ, one, entry("RB-hold-store"))
        other = entry("RB-hold-store", **rehearsed(self.body, record_sha256="e" * 64))
        self.refuse(differ, one, other)
        limited = {**rehearsed(self.body), "status": "VERIFIED WITH LIMITATIONS", "limitations": ["no release"]}
        self.refuse(differ, entry(**limited), entry("RB-hold-store", **{**limited, "limitations": ["no hold"]}))
        draft = {**rehearsed(self.body), "status": "DRAFT", "actions": [{**ANCHOR, "sha256": None}]}
        self.refuse(differ, one, entry("RB-hold-store", **draft))
        for field, value in (("verified_sha256", sha(self.body)), ("verified_revision", "c" * 40),
                             ("rungs", ["tabletop"]), ("paths", ["rb-hold-device"])):
            with self.subTest(field):
                self.assertEqual(len(self.check(entry(**{field: value}))["runbooks"]), 1)
                self.refuse(differ, entry(), entry("RB-hold-store", **{field: value}))

    def test_an_entry_takes_each_kind_rung_and_rehearsal_result_the_index_names(self):
        guide = "docs/runbooks/failover/RB-route-device.md"
        (self.root / guide).write_bytes(self.body)
        report = self.check(entry(file=guide, kind="investigation", rungs=["tabletop", "isolated-live", "game-day"]))
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT"})
        # The kind is the one the file's name states, as the README names a route guide `RB-route-<route>.md`: the
        # rung rule routes a paging alarm through a guide to the procedures, so a kind that does not fit the file
        # would take an entry out of that reading.
        self.refuse(f"runbook {SLUG} kind is investigation, but its file {RUNBOOK} is no route guide",
                    entry(kind="investigation"))
        self.refuse(f"runbook {SLUG} kind is procedure, but its file {guide} is a route guide", entry(file=guide))
        for odd in ("RB-route-device.md.bak", "RB-route-device", "RB-route-.md", "RB-route-a b.md"):
            with self.subTest(odd):
                (self.root / rd.RUNBOOKS / odd).write_bytes(self.body)
                self.refuse(f"runbook {SLUG} kind is investigation, but its file {rd.RUNBOOKS}{odd} is no route guide",
                            entry(file=rd.RUNBOOKS + odd, kind="investigation"))
                self.assertEqual(self.check(entry(file=rd.RUNBOOKS + odd))["runbooks"], {SLUG: "DRAFT"})
        for result in ("PARTIAL", "NOT_MET", "INVALID"):
            draft = {**rehearsed(self.body, result=result), "status": "DRAFT", "actions": [{**ANCHOR, "sha256": None}]}
            self.assertEqual(self.check(entry(**draft))["runbooks"], {SLUG: "DRAFT"}, result)

    def test_a_verified_entry_names_a_rehearsed_path_and_each_path_is_an_anchor_of_its_file(self):
        covered = {**rehearsed(self.body), "paths": ["rb-hold-device"]}
        self.assertEqual(self.check(entry(**covered), entry("RB-hold-store", **covered))["runbooks"],
                         {SLUG: "VERIFIED", "RB-hold-store": "VERIFIED"})
        self.refuse(f"runbook {SLUG} reads VERIFIED, but its rehearsal names no path of {RUNBOOK}",
                    entry(**{**rehearsed(self.body), "paths": []}))
        self.refuse(f"runbook {SLUG} paths ['release'] are no anchors of {RUNBOOK}",
                    entry(**{**rehearsed(self.body), "paths": ["rb-hold-device", "release"]}))

    def test_an_entry_shape_outside_the_index_contract_is_refused(self):
        for changes, message in (({"id": f"{RUNBOOK}#rb-hold-device"}, "is no slug"),
                                 ({"id": "RB hold"}, "is no slug"), ({"id": "-RB"}, "is no slug"),
                                 ({"id": ""}, "is no slug"), ({"id": None}, "is no slug"),
                                 ({"file": ""}, "names no file"), ({"file": None}, "names no file"),
                                 ({"file": "docs/x.md"}, "which is no file under docs/runbooks/failover/"),
                                 ({"file": "docs/runbooks/x.md"}, "which is no file under docs/runbooks/failover/"),
                                 ({"file": "docs/runbooks/failover/../../x.md"},
                                  "which is no file under docs/runbooks/failover/ in its own spelling"),
                                 ({"file": "docs/runbooks/failover/absent.md"},
                                  "which is no file under docs/runbooks/failover/ in its own spelling"),
                                 ({"file": "docs/runbooks/failover/../../../.."},
                                  "which is no file under docs/runbooks/failover/ in its own spelling"),
                                 ({"status": "VERIFIED", "actions": [dict(ACTION)]},
                                  "reads VERIFIED without a MET rehearsal"),
                                 ({"status": "DONE"}, "status is none of"),
                                 ({"rungs": ["live"]}, "rungs are no distinct list of"),
                                 ({"rungs": [["tabletop"]]}, "rungs are no distinct list of"),
                                 ({"rungs": ["tabletop", "tabletop"]}, "rungs are no distinct list of"),
                                 ({"rungs": {"tabletop": 1}}, "rungs are no distinct list of"),
                                 ({"limitations": "none"}, "paths and limitations are no lists of text"),
                                 ({"paths": "rb-hold-device"}, "paths and limitations are no lists of text"),
                                 ({"kind": "guide"}, "kind is neither procedure nor investigation"),
                                 ({"actions": {"path": "x"}}, "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"actions": {}}, "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"actions": [dict(ANCHOR)]}, "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"actions": [{**ANCHOR, "sha256": None}, {**ANCHOR, "sha256": None, "note": "x"}]},
                                  "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"extra": 1}, "an entry is not"),
                                 ({"limitations": [" "]}, "paths and limitations are no lists of text"),
                                 ({"alarms": "a1"}, "alarms are no list of alarm ids"),
                                 ({"alarms": [" "]}, "alarms are no list of alarm ids"),
                                 ({"paths": [" "]}, "paths and limitations are no lists of text"),
                                 ({"verified_sha256": "f" * 63}, "verified_sha256 is neither null nor a SHA-256"),
                                 ({"verified_revision": "abc"}, "verified_revision is neither null nor a commit")):
            self.refuse(message, entry(**changes))
        self.refuse("a runbook id repeats", entry(), entry())
        for changes, message in (({"rehearsal": ["record_sha256", "executor", "author", "date", "result"]},
                                  "rehearsal is neither null nor"),
                                 ({"actions": [["path", "symbol", "sha256"]]}, "actions are no"),
                                 ({"verified_revision": 5}, "verified_revision is neither null nor a commit")):
            self.refuse(message, entry(**changes))
        self.refuse("malformed runbook index: an entry is not", list(entry()))
        self.refuse("malformed runbook index: the index is not", index=b'["index", "version", "entries"]')
        self.refuse("malformed alarm catalog: it holds no rows list", alarms=b'{"rows": ["a1"]}')
        (self.root / "docs/runbooks/failover/folder").mkdir()
        self.refuse("which is no file under docs/runbooks/failover/ in its own spelling",
                    entry(file="docs/runbooks/failover/folder"))
        self.refuse("it holds no rows list of {id, severity page or ticket",
                    alarms=alarm_catalog(("hold-device", "sev1", SLUG)))
        self.refuse("it holds no rows list", alarms=b"{}")
        self.refuse("malformed alarm catalog: it holds no rows list", alarms=alarm_catalog((" ", "page", SLUG)))
        for slug in (f"{RUNBOOK}#rb-hold-device", "#rb-a", "RB#x", RUNBOOK, "RB hold", " RB", "-RB", "", None):
            self.refuse("malformed alarm catalog: it holds no rows list", alarms=alarm_catalog(("a1", "page", slug)))
        self.refuse("malformed alarm catalog: an alarm id repeats",
                    alarms=alarm_catalog(("a1", "page", "RB-m"),
                                         ("a1", "page", SLUG)))
        self.refuse("alarm catalog repeats an object key", alarms=b'{"rows": [], "rows": []}')
        for index in (EMPTY_INDEX.replace(b"failover-runbooks", b"other"),
                      EMPTY_INDEX.replace(b'"entries": []', b'"entries": [], "extra": 1'),
                      EMPTY_INDEX.replace(b'"entries": []', b'"entries": {}'),
                      EMPTY_INDEX.replace(b'"sections": []', b'"sections": {}'),
                      EMPTY_INDEX.replace(b'"sections": [], ', b''), b'[]'):
            self.refuse("malformed runbook index: the index is not", index=index)

    def test_a_runbook_file_is_named_in_its_own_spelling_inside_the_runbook_directory(self):
        for path in ("docs/runbooks/failover/./hold-device.md", "docs/runbooks/failover//hold-device.md"):
            self.refuse("in its own spelling", entry(file=path))
        (self.root / "docs/runbooks/failover/link.md").symlink_to(self.root / "docs/x.md")
        self.refuse("which is no file under docs/runbooks/failover/ in its own spelling",
                    entry(file="docs/runbooks/failover/link.md"))
        (self.root / "docs/runbooks/failover/loop.md").symlink_to(self.root / "docs/runbooks/failover/loop.md")
        self.refuse("in its own spelling", entry(file="docs/runbooks/failover/loop.md"))
        (self.root / "docs/runbooks/failover/bytes.md").write_bytes(b'<a id="rb-x"></a>\n\xff\n')
        self.refuse("which is no UTF-8 text", entry(file="docs/runbooks/failover/bytes.md"))

    def test_a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors(self):
        slug = SLUG
        rows = [{"id": "a1", "severity": "ticket", "runbook": slug, "basis": {"condition.value": "assumed"}},
                {"id": "a2", "severity": "page", "runbook": slug, "basis": {"window.reports": "derived"}},
                {"id": "a3", "severity": "page", "runbook": slug},
                {"id": "a4", "severity": "page", "runbook": slug, "basis": None},
                {"id": "a5", "severity": "page", "runbook": slug, "basis": {}},
                {"id": "a6", "severity": "ticket", "runbook": slug,
                 "basis": {"window.reports": "derived", "condition.value": " Assumed"}}]
        report = self.check(entry(alarms=[r["id"] for r in rows]), alarms=json.dumps({"rows": rows}).encode())
        self.assertEqual(report["open"]["monitors"], [
            "alarm rows ['a1', 'a6'] carry basis assumed", "alarm rows ['a3', 'a4', 'a5'] state no basis",
            rd.STANDING["monitors"]])
        for basis in ("assumed", ["assumed"], {"condition.value": 3}, {"condition.value": " "}):
            row = {"id": "a1", "severity": "ticket", "runbook": slug, "basis": basis}
            self.refuse("malformed alarm catalog: a row's basis is neither null nor an object of labels",
                        alarms=json.dumps({"rows": [row]}).encode())

    def test_a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open(self):
        slug = SLUG
        record, ctx = self.pair(entry(alarms=["hold-device"]), alarms=alarm_catalog(("hold-device", "page", slug)))
        self.assertEqual(rd.check(record, ctx)["open"]["runbooks"], [f"runbook {slug} is DRAFT", STANDING])
        record["gates"]["runbooks"]["lifted"] = True
        self.refused(record, "gate runbooks is lifted", ctx)
        empty = self.check(entry(**rehearsed(self.body)), alarms=alarm_catalog())
        self.assertEqual(empty["open"]["runbooks"], ["the alarm catalog holds no row", STANDING])

    def test_every_ticket_row_without_an_entry_is_listed(self):
        alarms = alarm_catalog(("s", "ticket", "RB-s"),
                               ("t", "ticket", "RB-t"))
        report = self.check(entry(**rehearsed(self.body)), alarms=alarms)
        self.assertEqual(report["open"]["runbooks"], [
            "ticket alarm s names runbook RB-s, which has no index entry",
            "ticket alarm t names runbook RB-t, which has no index entry", STANDING])

    def test_an_entry_and_the_catalog_rows_that_link_it_name_each_other(self):
        slug = SLUG
        alarms = alarm_catalog(("a1", "page", slug), ("a2", "page", "RB-other"))
        self.refuse("names alarms ['a1', 'a2'], but the alarm catalog rows that link it are ['a1']",
                    entry(alarms=["a1", "a2"]), alarms=alarms)
        self.refuse("names alarms [], but the alarm catalog rows that link it are ['a1']", entry(), alarms=alarms)
        # An entry no row names holds no alarms, of either kind: a procedure and an investigation guide are each
        # admitted with none and refused with the alarm of a row that names another runbook.
        guide, other = "docs/runbooks/failover/RB-route-device.md", alarm_catalog(("a1", "ticket", "RB-other"))
        (self.root / guide).write_bytes(self.body)
        for unlinked in (entry(), entry(file=guide, kind="investigation")):
            with self.subTest(unlinked["kind"]):
                unnamed = self.check(unlinked, alarms=other)
                self.assertEqual(unnamed["runbooks"], {SLUG: "DRAFT"})
                self.assertEqual(unnamed["alarm_cross_check"], "checked: 1 alarm rows against 1 index entries")
                self.refuse("names alarms ['a1'], but the alarm catalog rows that link it are []",
                            {**unlinked, "alarms": ["a1"]}, alarms=other)

    def test_a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths(self):
        for changes, rehearsal, message in (
                ({}, {"result": "NOT_MET"}, "reads VERIFIED without a MET rehearsal"),
                ({}, {"result": "PARTIAL"}, "reads VERIFIED without a MET rehearsal"),
                ({"rehearsal": None}, {}, "reads VERIFIED without a MET rehearsal"),
                ({"rungs": ["isolated-live"]}, {}, "reads VERIFIED without the tabletop rung"),
                ({"paths": []}, {}, f"reads VERIFIED, but its rehearsal names no path of {RUNBOOK}"),
                ({"limitations": ["no release"]}, {}, "reads VERIFIED with limitations"),
                ({"verified_sha256": None}, {}, "reads VERIFIED without a verified digest and revision"),
                ({"verified_revision": None}, {}, "reads VERIFIED without a verified digest and revision"),
                ({"status": "VERIFIED WITH LIMITATIONS"}, {}, "reads VERIFIED WITH LIMITATIONS without limitations"),
                ({"status": "VERIFIED WITH LIMITATIONS", "limitations": ["no release"]}, {"result": "PARTIAL"},
                 "reads VERIFIED WITH LIMITATIONS without a MET rehearsal")):
            self.refuse(f"runbook {SLUG} {message}",
                        entry(**{**rehearsed(self.body, **rehearsal), **changes}))
        limited = {**rehearsed(self.body), "status": "VERIFIED WITH LIMITATIONS",
                   "limitations": ["the release path is unrehearsed"]}
        self.assertEqual(self.check(entry(**limited))["runbooks"],
                         {SLUG: "VERIFIED WITH LIMITATIONS"})
        partial = {**rehearsed(self.body, result="PARTIAL"), "status": "DRAFT", "actions": [{**ANCHOR, "sha256": None}]}
        self.assertEqual(self.check(entry(**partial))["runbooks"], {SLUG: "DRAFT"})
        for rehearsal, message in (({"date": "2099-13-45"}, "rehearsal date is no YYYY-MM-DD calendar date"),
                                   ({"date": "20261121"}, "rehearsal date is no YYYY-MM-DD calendar date"),
                                   ({"result": "PASSED"}, "rehearsal result is none of"),
                                   ({"record_sha256": "d" * 63}, "rehearsal record_sha256 is no SHA-256"),
                                   ({"executor": " "}, "rehearsal names no executor and author handle"),
                                   ({"author": ""}, "rehearsal names no executor and author handle"),
                                   ({"extra": 1}, "rehearsal is neither null nor")):
            self.refuse(message, entry(**rehearsed(self.body, **rehearsal)))

    def test_heading_anchors_follow_the_rendered_slugs(self):
        content = "## Steps\n## Steps\n## Title ##\n```\n# fenced\n```\n## [Link](http://x) text\n## C#\n"
        self.assertEqual(rd.anchors(content), {"steps", "steps-1", "title", "link-text", "c"})
        links = "## [Restore](manual_(ops))\n## [Release](manual_(staging).md) now\n## [Open](x(y) end\n"
        self.assertEqual(rd.anchors(links), {"restore", "release-now", "openxy-end"})
        collisions = "# Foo\n\n# Foo\n\n# Foo-1\n\n# Bar-1\n\n# Bar\n\n# Bar\n\n# Foo\n"
        self.assertEqual(rd.anchors(collisions), {"foo", "foo-1", "foo-1-1", "bar-1", "bar", "bar-2", "foo-2"})
        hidden = ('````\n<a id="in-fence"></a>\n```\n# still fenced\n````\n'
                  '`<a id="in-code">` <!-- <a id="in-note"> -->\n## Real {#custom}\n<a name="live"></a>\n')
        self.assertEqual(rd.anchors(hidden), {"real-custom", "live"})
        self.assertEqual(rd.anchors("##" + " " * 20000 + "Wide   gap" + " " * 20000 + "#\n"), {"wide---gap"})
        comment = ('<!--\n# Hidden\n<a id="hidden"></a>\n```\n-->\n# Shown\n  <!-- note -->\n# After\n'
                   'text <!--\n# Still shown\n')
        self.assertEqual(rd.anchors(comment), {"shown", "after", "still-shown"})
        spans = '```span``` text\n# Visible\n```\n# fenced\n```\n~~~ `info`\n# tilde fenced\n~~~\n# Last\n'
        self.assertEqual(rd.anchors(spans), {"visible", "last"})

    def test_an_anchor_after_a_comment_or_code_span_on_its_line_counts_nothing(self):
        for line, shown in (('<!----> <a id="v"> <!-- <a id="h"> -->', set()),
                            ('--> <!-- <a id="h"> --> <a id="v">', set()),
                            ('text <!--<a id="v">', set()),
                            ('text <!-- note --><a id="v">', set()),
                            ("# Use `code`", {"use-code"}),
                            ('text `<a id="h">` <a id="v">', set()),
                            ('`` open ` <a id="v">', set()),
                            ('` <a id="v"> `` <a id="w">', set()),
                            ('`a` <a id="v"> `b`', set()),
                            ('text ` open\n`<a id="h">` <a id="v">', set()),
                            ('text <a id="v"> `', set()),
                            ('x <!--<a id="v">', set()),
                            ('<!-- <!---> <a id="v"> <!-- note -->', set()),
                            ('`` <a id="h"> ```a`` <a id="v">', set()),
                            ("# Matrix x", {"matrix-x"})):
            self.assertEqual(rd.anchors(line + "\n"), shown, line)
        self.assertIn("out", rd.anchors("## ##\n# Out\n"))

    def test_a_fence_or_comment_block_hides_its_opening_line_and_closes_only_on_its_own_mark(self):
        for content in ("~~~\n# fenced\n```\n# still fenced\n~~~\n# Out\n",
                        "```\n# fenced\n``` info\n# still fenced\n```\n# Out\n",
                        "````\n# fenced\n ```\n# still fenced\n````\n# Out\n",
                        "```\n# fenced\n ```\n# Out\n",
                        '~~~ <a id="in-info">\n# fenced\n~~~\n# Out\n',
                        '<!-- <a id="in-opener">\n# Hidden\n-->\n# Out\n',
                        " ``` `code` text\n# Out\n"):
            self.assertEqual(rd.anchors(content), {"out"}, content)

    def test_an_explicit_anchor_counts_on_a_line_indented_under_four_columns_past_its_markers(self):
        anchor = '<a id="release"></a>'
        # Each line renders as an indented code block, alone or inside the list item or quote its marker opens.
        for code in (f"    {anchor}", f"\t{anchor}", f"  \t{anchor}", f"-     {anchor}", f">     {anchor}",
                     "> " * 40 + f"    {anchor}", f"    printed\u2028{anchor}"):
            self.assertEqual(rd.anchors(f"# Shown\n\n{code}\n"), {"shown"}, code)
        for shown in (f"   {anchor}", f"- {anchor} step", f"-    {anchor} step", f"1. {anchor} step",
                      f"> {anchor} quoted", f">    {anchor}", "> " * 40 + anchor):
            self.assertEqual(rd.anchors(f"# Shown\n\n{shown}\n"), {"shown", "release"}, shown)
        # The rule reads the line alone, so a continuation line and list content indented four columns, which
        # render the anchor, define none; the anchor on the item's marker line counts.
        self.assertEqual(rd.anchors(f"Text.\n    {anchor}\n"), set())
        self.assertEqual(rd.anchors(f"1. Step one.\n\n    {anchor}\n"), set())
        self.assertEqual(rd.anchors(f"# A\r\n{anchor}\r# B\n"), {"a", "release", "b"})

    def test_an_explicit_anchor_counts_only_where_its_whole_open_tag_leads_the_line(self):
        # Nothing earlier on its line can own a tag that leads it. The page shows each tag below as code or as part
        # of a link, an image or another tag, and each follows other content on its line.
        for owned in ('<a href="`"></a> `<a id="y"></a>`', '<a title="<!--"></a> `--> <a id="y"></a>`',
                      '<http://a/`b> `<a id="y"></a>`', "<img alt='<a id=\"y\">'>", '[t](u "`") `<a id="y"></a>`',
                      '[t](<a id="y">)', "[t](u '<a id=\"y\">')", '![<a id="y"></a>](u)', '[foo]: <a id="y">',
                      'see \\` then `use <a id="y"></a> here`', '\\<a id="y"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{owned}\n"), {"shown"}, owned)
        # The page shows each anchor below. It follows other content on its line, and counts once it leads one.
        for later in ('step <a id="y"></a>', '`c` <a id="y"></a>', '<!-- c --><a id="y"></a>',
                      '\\\\<a id="y"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{later}\n"), {"shown"}, later)
        self.assertEqual(rd.anchors('<a id="y"></a><a id="x"></a>\n'), {"y"})
        self.assertNotIn("y", rd.anchors('## <a id="y"></a>Title\n'))
        for leading in ('<a id="y"></a> step', '1. <a id="y"></a> Run `fleetctl drain`', '<a\tid="y"></a>',
                        '<a\x0cid="y"></a>', '<a id="y"\t>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{leading}\n"), {"shown", "y"}, leading)
        self.assertEqual(rd.anchors('<a id="x`y`"></a>\n<a id="id-\u00e9"></a>\n'), {"x`y`", "id-\u00e9"})

    def test_a_comment_closes_on_the_dashes_of_its_own_opener(self):
        anchor = '<a id="release"></a>'
        # `<!-->` and `<!--->` are whole comments and open no block: the line after one stays visible.
        for whole in ("<!-->", "<!--->", "   <!--->"):
            self.assertEqual(rd.anchors(f"{whole}\n{anchor}\n"), {"release"}, whole)
        for opened in ("<!--", "<!---", "<!-- note"):
            self.assertEqual(rd.anchors(f"{opened}\n{anchor}\n-->\n# Shown\n"), {"shown"}, opened)

    def test_a_fence_closes_on_a_run_at_the_start_of_a_line(self):
        # The run at column 0 ends the list item and opens a fence of its own, which holds the tag.
        self.assertEqual(rd.anchors('- ```sh\n  cmd\n```\n<a id="fake"></a>\n```\n'), set())
        # A fence run stands behind at most three spaces, and only spaces and tabs follow a closing one: a run
        # behind a tab, or before a no-break space or a form feed, is a line of the block it stands in.
        anchor = '<a id="release"></a>'
        for inside in ("\t```", "```\u00a0", "```\x0c", "    ```"):
            self.assertEqual(rd.anchors(f"```\n{inside}\n{anchor}\n```\n"), set(), inside)
        self.assertEqual(rd.anchors(f"```\nx\n``` \t\n{anchor}\n"), {"release"})
        self.assertEqual(rd.anchors(f"\t```\n{anchor}\n"), {"release"})

    def test_the_scan_reads_each_line_alone_and_keeps_no_quote_list_or_paragraph_structure(self):
        anchor = '<a id="release"></a>'
        # The page shows each tag below as code or hides it in a comment. The scan counts it: the fence, comment
        # block, code span or comment opens behind a marker or on an earlier line, out of the line's sight.
        for unseen in (f"> ```\n> {anchor}\n> ```\n", f"> <!--\n> {anchor}\n> -->\n",
                       f"A <!-- note\n{anchor}\n-->\n", f"Run `the\n{anchor}\n` step\n"):
            self.assertEqual(rd.anchors(unseen), {"release"}, unseen)
        # The run that closes a fence opened on a marker line opens one in the scan, which hides the heading after.
        self.assertEqual(rd.anchors(f"- ```\n  {anchor}\n  ```\n\n# Steps\n"), {"release"})
        # A fence run behind a tab or four spaces opens a fence inside a list item and none at the top level. The
        # scan reads it as none in both, so it counts the lines of the item's fence that stand under four columns.
        self.assertEqual(rd.anchors(f"- Release the hold:\n\t```sh\n  {anchor}\n  # release the hold\n\t```\n"),
                         {"release", "release-the-hold"})
        self.assertEqual(rd.anchors(f"- Step\n    ```\n  {anchor}\n    ```\n"), {"release"})
        self.assertEqual(rd.anchors(f"- Step\n\n    ```sh\n    {anchor}\n    # comment\n    ```\n"), set())
        # The page closes an item's fence on a run behind a tab or four spaces, and where the item ends. The scan
        # closes it on the next run at the start of a line, and from there reads the fenced block after it as text.
        for closed in ("\t```\n", "    ```\n", "\nAfter the list.\n\n"):
            self.assertEqual(rd.anchors(f"- Step\n  ```\n  cmd\n{closed}```\n{anchor}\n```\n"), {"release"}, closed)
        self.assertEqual(rd.anchors("- Hold:\n  ```\n  fleetctl hold\n\t```\n```\n# drain the host\n```\n"),
                         {"drain-the-host"})
        self.assertEqual(rd.anchors(f"- Step\n  ```\n  cmd\n  ```\n\n```\n{anchor}\n```\n<a id=\"real\"></a>\n"),
                         {"real"})
        # A raw HTML block holds its lines up to the next blank line, or up to its closing tag when `<pre>` opens
        # it. The page shows an ATX line inside it as text and opens no fence on a run inside it. The scan reads the
        # ATX line as a heading and opens a fence on the run, which the next run then closes.
        self.assertEqual(rd.anchors(f"<details>\n```\n</details>\n\n```\n{anchor}\n```\n"), {"release"})
        self.assertEqual(rd.anchors("<pre>\n\n## Release the hold\n</pre>\n"), {"release-the-hold"})
        self.assertEqual(rd.anchors("<details>\n<summary>Release</summary>\n## Release the hold\n</details>\n"),
                         {"release-the-hold"})
        self.assertEqual(rd.anchors('# Steps\n\n<a id="hold"/>\n## Hold the device\n'),
                         {"steps", "hold", "hold-the-device"})
        self.assertEqual(rd.anchors("<details>\n<summary>Release</summary>\n\n## Release the hold\n</details>\n"),
                         {"release-the-hold"})
        # A lone complete tag opens such a block on a line that continues no paragraph: after a heading and on the
        # file's first line, as after a blank line. Continuing a paragraph, it opens none, and both read the heading.
        for led in ("# Steps\n", "", "Text\n"):
            self.assertLessEqual({"hold", "hold-the-device"}, rd.anchors(f'{led}<a id="hold"/>\n## Hold the device\n'))
        # A comment block closes on the line holding `-->`, wherever on the line it stands.
        self.assertEqual(rd.anchors(f"<!--\ntext -->\n{anchor}\n"), {"release"})
        # A quote changes no state of the scan: after a quoted fence, closed or left open, and after an item's
        # fence that opens and closes behind four columns, a top-level fence hides its lines in both.
        for before in ("> ```\n> x\n> ```\n\n", "> ```\n> x\n\n", "- Step\n\n    ```\n    x\n    ```\n\n"):
            self.assertEqual(rd.anchors(f"{before}```\n{anchor}\n```\n"), set(), before)
        # The page slugs a heading's rendered text, and the scan its source text, which keeps a tag, emphasis
        # markers and an entity.
        self.assertEqual(rd.anchors("## <em>Restore</em>\n## _Restore_ now\n## A &amp; B\n"),
                         {"emrestoreem", "_restore_-now", "a-amp-b"})
        # The page shows each anchor below, and the scan reads its line as comment or as a marker's content.
        self.assertEqual(rd.anchors(f"\\<!-- {anchor} -->\n"), set())
        self.assertEqual(rd.anchors("> # Quoted\n- # Listed\n"), set())

    def test_a_tag_counts_only_when_the_rest_of_it_is_a_whole_open_tag(self):
        # The page shows each line below as text: the tag is never closed, or what follows its id is no attribute.
        for broken in ('<a id="x"', '<a id="x"--> text', '<a id="x" =1>', '<a id="x" <b>', '<a `c` id="x"></a>',
                       '<a <!-- c --> id="x"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{broken}\n"), {"shown"}, broken)
        # A no-break space, a vertical tab and a non-ASCII attribute name stand outside the tag grammar.
        for foreign in ('<a\u00a0id="x"></a>', '<a id="x"\u00a0>', '<a id="x" d\u00e9>', '<a\x0bid="x"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{foreign}\n"), {"shown"}, foreign)
        # The page's id is `q&x`, so the source's spelling names no anchor.
        self.assertEqual(rd.anchors('# Shown\n\n<a id="q&amp;x"></a>\n'), {"shown"})
        for whole in ('<a id="x" href="#u">link</a>', '<a id="x"/>', '<a id="x" hidden></a>',
                      "<a id=\"x\" title='t' data-n=1 ></a>", '<a  id="x">'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{whole}\n"), {"shown", "x"}, whole)
        self.assertEqual(rd.anchors('<a id="y" ' + "a=1 " * 100000 + ">\n"), {"y"})
        self.assertEqual(rd.anchors('<a id="x"' + " a" * 300000 + "\n"), set())
        self.assertEqual(rd.anchors("> " * 100000 + '    <a id="x"></a>\n'), set())

    def test_heading_anchors_scan_long_unclosed_delimiters_in_linear_time(self):
        line = "text " + "<!--" * 100000 + '<a id="after-comments">' + "`" * 3 + " `` " * 50000 + "\n"
        heading = "# " + "[" * 100000 + "[a](" * 50000 + " Tail\n"
        self.assertEqual(rd.anchors(line + heading + '<a name="end"></a>\n'),
                         {"a" * 50000 + "-tail", "end"})

    def test_a_rehearsal_path_names_an_anchor_the_index_sees_rendered(self):
        (self.root / RUNBOOK).write_bytes(b'<!--\n<a id="rb-hold-device"></a>\n-->\n# Shown\n')
        self.refuse(f"runbook {SLUG} paths ['rb-hold-device'] are no anchors of {RUNBOOK}",
                    entry(paths=["rb-hold-device"]))
        self.assertEqual(self.check(entry(paths=["shown"]))["runbooks"], {SLUG: "DRAFT"})
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\n    <a id="rb-hold-device"></a>\n')
        self.refuse(f"runbook {SLUG} paths ['rb-hold-device'] are no anchors of {RUNBOOK}",
                    entry(paths=["rb-hold-device"]))
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\n   <a id="rb-hold-device"></a>\n')
        self.assertEqual(self.check(entry(paths=["rb-hold-device"]))["runbooks"], {SLUG: "DRAFT"})
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\nStep <a id="rb-hold-device"></a>\n')
        self.refuse(f"runbook {SLUG} paths ['rb-hold-device'] are no anchors of {RUNBOOK}",
                    entry(paths=["rb-hold-device"]))
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\n<a id="rb-hold-device"></a> Step\n')
        self.assertEqual(self.check(entry(paths=["rb-hold-device"]))["runbooks"], {SLUG: "DRAFT"})

    def test_a_rehearsal_path_the_file_lacks_is_refused(self):
        self.refuse(f"runbook {SLUG} paths ['rb-gone'] are no anchors of {RUNBOOK}", entry(paths=["rb-gone"]))
        self.assertEqual(self.check(entry(paths=["rb-hold-store"]))["runbooks"], {SLUG: "DRAFT"})
        (self.root / RUNBOOK).write_bytes(b"# Steps\n\n# Steps\n\n# Steps-1\n")
        self.assertEqual(self.check(entry(paths=["steps-1-1"]))["runbooks"], {SLUG: "DRAFT"})

    def test_one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id(self):
        alarms = alarm_catalog(("a1", "page", SLUG), ("a2", "ticket", "RB-hold-store"), ("a3", "page", "rb_9"))
        report = self.check(entry(alarms=["a1"]), entry("RB-hold-store", alarms=["a2"]), entry("rb_9", alarms=["a3"]),
                            alarms=alarms)
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT", "RB-hold-store": "DRAFT", "rb_9": "DRAFT"})
        self.assertEqual(report["alarm_cross_check"], "checked: 3 alarm rows against 3 index entries")

    def test_entries_sharing_a_file_name_the_same_actions(self):
        one, other = {**ANCHOR, "sha256": None}, {"path": "scripts/readiness.py", "symbol": "def judge", "sha256": None}
        report = self.check(entry(actions=[one, other]), entry("RB-hold-store", actions=[one, other]))
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT", "RB-hold-store": "DRAFT"})
        # One file is one text, so each of its entries anchors the same sources, in one order.
        for actions in ([other], [one, other], [other, one], []):
            with self.subTest(actions):
                self.refuse(f"runbook entries {SLUG} and rb_9 of {RUNBOOK} differ in {list(rd.SHARED)}",
                            entry(actions=[one]), entry("RB-hold-store", actions=[one]), entry("rb_9", actions=actions))

    def test_a_production_source_a_runbook_cites_by_path_is_anchored_by_its_entry(self):
        one = {**ANCHOR, "sha256": None}
        reader = {"path": "scripts/hit-gate.py", "symbol": "def read_open", "sha256": None}
        store = {"path": "crates/kestrike/src/storage/store/dynamo.rs", "symbol": "pub fn text", "sha256": None}

        def cited(text, *actions):
            (self.root / RUNBOOK).write_bytes(self.body + text)
            return entry(actions=list(actions or [one]))

        def loose(*cites):
            return f"runbook {SLUG} cites the production sources {sorted(cites)}, which no action of its entry anchors"

        # A production source cited by its path from the repository's root or by the tail of that path, in a code
        # span, a link, a fenced command or bare, asks for an anchor in that file; an anchor in another file does
        # not answer for it.
        gate_py, url_py = "scripts/hit-gate.py", "example.com/tree/scripts/hit-gate.py"
        for text, cite, anchor in ((b"The reader is `scripts/hit-gate.py`, `def read_open`.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.py.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.py... and the rest.\n", gate_py, reader),
                                   (b"It is in scripts/hit-gate.py", gate_py, reader),
                                   (b"See [the reader](../../../scripts/hit-gate.py).\n", gate_py, reader),
                                   (b"```\nsed -n 1,5p ./scripts/hit-gate.py:12\n```\n", gate_py, reader),
                                   (b"See scripts/hit&#45;gate.py and scripts%2Fhit-gate.py.\n", gate_py, reader),
                                   (b"See scripts/hit\\-gate.py.\n", gate_py, reader),
                                   (b"See scripts/hit-\x01gate.py.\n", gate_py, reader),
                                   (b"See `scripts/hit-\x7fgate.py`.\n", gate_py, reader),
                                   (b"```\ncat scripts/hit-gate\x1f.py\n```\n", gate_py, reader),
                                   (b"See scripts/hit-*gate*.py and `x`.\n", gate_py, reader),
                                   (b"See scripts/hit-[gate](https://example.com).py.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.*py*.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.`py`.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.[py](x).\n", gate_py, reader),
                                   (b"See scripts/hit-gate.p**y**.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.[p]y.\n", gate_py, reader),
                                   (b"See [the reader](https://example.com/blob/main/scripts/hit-gate.py).\n",
                                    "example.com/blob/main/scripts/hit-gate.py", reader),
                                   (b"See https://example.com/tree/scripts/hit-gate.py#L10 for it.\n", url_py, reader),
                                   (b"See https://example.com/tree/scripts/hit-gate.py.\n", url_py, reader),
                                   (b"See `https://example.com/tree/scripts/hit-gate.py`, then go on.\n", url_py,
                                    reader),
                                   (b"See .../scripts/hit-gate.py.\n", ".../scripts/hit-gate.py", reader),
                                   (b"See `.../store/dynamo.rs`.\n", ".../store/dynamo.rs", store),
                                   (b"See `crates/kestrike/.../store/dynamo.rs`.\n",
                                    "crates/kestrike/.../store/dynamo.rs", store),
                                   (b"See `kestrike/.../store/dynamo.rs`.\n", "kestrike/.../store/dynamo.rs",
                                    store),
                                   (b"It is installed at /opt/kestrike/scripts/hit-gate.py.\n",
                                    "opt/kestrike/scripts/hit-gate.py", reader),
                                   (b"See `no/scripts/hit-gate.py`.\n", "no/scripts/hit-gate.py", reader),
                                   (b"```\ncurl https://example.com/raw/scripts/hit-gate.py?plain=1\n```\n",
                                    "example.com/raw/scripts/hit-gate.py", reader),
                                   (b"```\ncurl https://example.com/blob/main/scripts/hit%2Dgate.py\n```\n",
                                    "example.com/blob/main/scripts/hit-gate.py", reader),
                                   (b"```\ncat scripts/hit&#45;gate.py scripts\\/hit-gate.py\n```\n", gate_py,
                                    reader),
                                   (b"The key is built in `storage/store/dynamo.rs`, `fn text`.\n",
                                    "storage/store/dynamo.rs", store),
                                   (b"See `store/dynamo.rs`.\n", "store/dynamo.rs", store),
                                   (b"See `kestrike/src/storage/store/dynamo.rs`.\n",
                                    "kestrike/src/storage/store/dynamo.rs", store)):
            with self.subTest(text):
                self.refuse(loose(cite), cited(text))
                self.assertEqual(self.check(cited(text, one, anchor))["runbooks"], {SLUG: "DRAFT"})
        # A tab and a form feed show as white space on the page, so each ends a name as a blank does, also on a line
        # that is read as `decoded` for another character of it.
        for text in (b"See scripts/hit-\tgate.py.\n", b"See scripts/\x0chit-gate.py.\n",
                     b"```\ncat scripts/\thit-gate.py\n```\n", b"See 50% of scripts/hit-\tgate.py.\n",
                     b"See scripts/\x01hit-\tgate.py.\n",
                     # A character reference for either reads as the white space it decodes to.
                     b"See scripts/hit-&#9;gate.py.\n", b"See scripts/hit-&Tab;gate.py.\n",
                     b"See scripts/&#12;hit-gate.py.\n",
                     # The text on both sides of a tag that runs over a line end is read with the same blanks.
                     b"See scripts/hit-gate.\t<span\n></span>py.\n", b"See scripts/hit-gate.&#9;<span\n></span>py.\n",
                     b"See scripts/hit-gate.\x0c<!--\n-->py.\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})
        # A percent escape is no white space: `%09` spells a byte of a path, which the page shows as written in
        # text and a destination resolves, so it is dropped with the other unseen characters and the name reads
        # through it.
        for text, cite in ((b"See scripts/hit-%09gate.py.\n", gate_py),
                           (b"See https://example.com/scripts/hit-%0Cgate.py.\n", "example.com/scripts/hit-gate.py")):
            with self.subTest(text):
                self.refuse(loose(cite), cited(text))
        self.refuse(loose("scripts/acceptance.py", "scripts/hit-gate.py"),
                    cited(b"Both `scripts/hit-gate.py` and `scripts/acceptance.py` judge it.\n"))
        # The one closed anchor that may lead a line in plain text shows nothing, so a path in its `id` is no
        # citation, and a path behind it is one.
        self.assertEqual(self.check(cited(b'<a id="scripts/hit-gate.py"></a>\n'))["runbooks"], {SLUG: "DRAFT"})
        self.assertEqual(self.check(cited(b'- <a name="scripts/hit-gate.py"></a> Step one.\n'))["runbooks"],
                         {SLUG: "DRAFT"})
        self.refuse(loose(gate_py), cited(b'<a id="reader"></a> See scripts/hit-gate.py.\n'))
        # A line that names a source file keeps to plain text, so that the page shows no path the line spells
        # another way: under a tag, a comment, a link with an escape or a title, or a character outside ASCII the
        # entry is refused, whatever it anchors. A line inside a fenced block is code and is read as written.
        for text in (b"See [the reader](../../../scripts/hit%2Dgate.py).\n",
                     b"See [the reader](scripts/hit&#45;gate.py).\n", b"See [the reader](scripts/hit\\-gate.py).\n",
                     b"See scripts/<b>hit</b>-gate<!-- -->.py.\n", b'See scripts/hit-<span title=">">gate</span>.py.\n',
                     b"See scripts/hit-gate.<b>py</b>.\n", b'See scripts/hit-gate.<span title="a>b">py</span>.\n',
                     b"See scripts/hit-gate.<!-- a > b -->py.\n",
                     b"See scripts/hit-gate.[p][ref]y.\n\n[ref]: https://example.com\n",
                     b"See scripts/hit-gate.[p][]y.\n", b'See scripts/hit-gate.[p](x "The title")y.\n',
                     b"See scripts/hit-gate.[p](x(a)b)y.\n", b"See scripts/hit-gate.[p](<x y>)y.\n",
                     b"See scripts/hit-gate.p<!--\n-->y.\n", b"See scripts/hit-gate<!--\nnote\n-->.py.\n",
                     b"See scripts/hit-gate.p<!--\n--><!--\n-->y.\n", b"See scripts/hit-gate.p<!--\n--><b></b>y.\n",
                     # A comment or a tag over a line end carries its line on through the text behind it and
                     # through every comment and tag that opens there, each tag read to its first `>` or with
                     # its quoted values whole, whichever reads it.
                     b"See scripts/hit-gate.<!--\n-->p<!--\n-->y.\n",
                     b'See scripts/hit-gate.<span\n title="x">p</span><span\n title="y">y</span>.\n',
                     b"See scripts/hit-gate.<!--\n-->p<b></b><!--\n-->y.\n",
                     b'See scripts/hit-gate.p<!--\n--><b title="a>b"></b>y.\n',
                     b"See scripts/hit-gate.p<!--\n--><b title=don't></b>y. It's > 5.\n",
                     b'See scripts/hit-gate.<!--\n-->p<b title="a<b"></b><!--\n-->y.\n',
                     b'See scripts/hit-gate.p<span title=">\n"></span>y.\n',
                     b"See scripts/hit-gate.p<span title=don't\n></span>y.\n",
                     b"See scripts/hit-gate.<span\n>py</span>.\n", b"See scripts/hit-<b\n>gate</b>.py.\n",
                     b"See scripts/hit-gate.[p](a(b(c)))y.\n", b'See scripts/hit-gate.[p](x ")")y.\n',
                     b"See scripts/hit-gate.[p](\nx)y.\n", b"See scripts/hit-gate.p[y][\nref].\n",
                     b'See [the reader](scripts/hit-gate.py "The reader").\n',
                     b"See ![x](a.png) and scripts/hit-gate.py.\n",
                     "See scripts/hit-gate.py \u2014 the reader.\n".encode(), b"<!-- scripts/hit-gate.py -->\n",
                     # A link's destination resolves without the tab and the line feed inside it, so a name
                     # that one of them splits, or a form feed, as written or as a character reference, is a
                     # name on its line, in a tag's `href` and in an inline link.
                     b'See <a href="../../../scripts/hit-gate.p&#9;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&Tab;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p\ty">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&#10;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&NewLine;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&#12;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p\x0cy">the reader</a>.\n',
                     b"See [the reader](../../../scripts/hit-gate.p&#9;y).\n",
                     b"See [the reader](../../../scripts/hit-gate.&#10;rs).\n",
                     # The reading that keeps a line feed still counts: with the line feed dropped the quoted
                     # value closes, and the tag takes the name out with it.
                     b'See <a title="&#10;scripts/hit-gate.p<i>y">the reader</a>.\n'):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + 1}", cited(text, *actions))
        # A link whose destination is a local path that ends in `.rs` or `.py`, before any query or fragment, names
        # a file git tracks at that path from the runbook's directory: the destination is resolved, never matched
        # by its tail, so a misspelled name, a file name alone and a path through a directory that does not exist
        # are each refused, whatever the entry anchors. A destination with a scheme or a host, a link spelled
        # inside a code span and a path in ordinary text keep the rule that a path naming no file asks for nothing.
        here = "docs/runbooks/failover/"
        for text, missing in ((b"See [the reader](../../../scripts/hit-gates.py).\n", "scripts/hit-gates.py"),
                              (b"See [the reader](scripts/hit-gates.py#L10) and `x`.\n", here + "scripts/hit-gates.py"),
                              (b"See [it](../../../crates/kestrike/src/storage/store/dynamos.rs).\n",
                               "crates/kestrike/src/storage/store/dynamos.rs"),
                              (b"See [the reader][r].\n\n[r]: ../../../scripts/hit-gates.py\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n   [r]: scripts/hit-gates.py#L10\n", here + "scripts/hit-gates.py"),
                              (b"See [the reader](../../../scripts/hit-gates.py#L10:20).\n", "scripts/hit-gates.py"),
                              (b"See [the reader](../../../scripts/hit-gates.py?plain=1#L10).\n",
                               "scripts/hit-gates.py"),
                              (b"See [the reader](hit-gate.py).\n", here + "hit-gate.py"),
                              (b"See [the reader](../../../missing/scripts/hit-gate.py).\n",
                               "missing/scripts/hit-gate.py"),
                              (b"See [the reader](../../scripts/hit-gate.py).\n", "docs/scripts/hit-gate.py"),
                              (b"See [the reader](/scripts/hit-gate.py).\n", "/scripts/hit-gate.py"),
                              (b"See `x` and [the reader](../../../scripts/hit-gates.py).\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n[r]: ../../../scripts/hit-gates.py 'The reader'\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n> [r]: ../../../scripts/hit-gates.py\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n- [r]: hit-gate.py\n", here + "hit-gate.py"),
                              (b"See [the\nreader](hit-gate.py).\n", here + "hit-gate.py"),
                              # A code span in the label leaves the head of the definition as written.
                              (b"See [`r`].\n\n[`r`]: ../../../scripts/hit-gates.py\n", "scripts/hit-gates.py"),
                              # A definition's destination is every character up to the first blank, and its
                              # path is decoded: an escape, a query and a tail that names a real file hide nothing.
                              (b"Read [r] and then [r].\n\n[r]: missing%2Ers\n", here + "missing.rs"),
                              (b"Read [r].\n\n[r]: missing.py?x=1&y=2\n", here + "missing.py"),
                              (b"Read [r].\n\n[r]: ../../../missing/scripts/hit%2Dgate.py\n",
                               "missing/scripts/hit-gate.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit%2Dgates.py#L1&2 'The reader'\n",
                               "scripts/hit-gates.py"),
                              # The page decodes a character reference and drops a backslash ahead of a
                              # punctuation mark before it resolves the destination, so neither hides the
                              # path, its query or its fragment.
                              (b"Read [r].\n\n[r]: ../../../scripts/hit&#45;gates.py\n", "scripts/hit-gates.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit&#x2D;gates.py\n", "scripts/hit-gates.py"),
                              (b"Read [r].\n\n[r]: missing.py&#63;x=1\n", here + "missing.py"),
                              (b"Read [r].\n\n[r]: missing&period;py\n", here + "missing.py"),
                              (b"Read [r].\n\n[r]: ../../../missing/scripts/hit&#45;gate.py\n",
                               "missing/scripts/hit-gate.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gates.py\\#L10\n", "scripts/hit-gates.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit\\-gates\\.py\n", "scripts/hit-gates.py"),
                              # The backslash a character reference spells escapes nothing and stays in the path.
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gate&#92;.py\n", "scripts/hit-gate\\\\.py")):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} links the source files ['{missing}'], which git does not track",
                                cited(text, *actions))
        for text in (b"See [the reader](https://example.com/blob/main/scripts/hit-gates.py).\n",
                     b"See [the reader](//example.com/scripts/hit-gates.py) and [it](mailto:x.py).\n",
                     b"```\necho '[the reader](../../../scripts/hit-gates.py)'\n```\n",
                     b"Write a link as `[the reader](../../../scripts/hit-gates.py)`.\n",
                     b"Write `[r]: ../../../scripts/hit-gates.py` and ``[the reader](hit-gates.py)``.\n",
                     b"See [the cases](../../../scripts/test-readiness.py) and [the guide](../../agents/ci.md).\n",
                     b"See [the reader][r].\n\n[r]: https://example.com/blob/main/scripts/hit-gates.py\n",
                     b"See [the cases][r].\n\n[r]: ../../../scripts/test-readiness.py\n",
                     # Each mark of a destination is decoded once: an escaped `&` opens no character reference,
                     # so the `#` behind it starts the fragment and the path ends in no `.py`.
                     b"Read [r].\n\n[r]: ../../../scripts/hit\\&#45;gates.py\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})
        # A destination on the line after the one that opens its link is one this check does not read, whatever
        # stands ahead of the `]:` that ends the line above. Nor is a line that holds `]:` outside a code span
        # where no definition in the one form the check reads opens it (quote and list markers, at most one
        # ordinal, a label without `]`): the page can end a label there that opens on the line above, holds an
        # escaped bracket or stands behind a marker after an ordinal, and a dead link would then read as text,
        # the tail of its path as a citation of a tracked file or of none. The rule reads the line's form alone,
        # so it holds a sentence with `]:` too.
        for text in (b"See [the reader](\n../../../scripts/hit-gates.py).\n", b"See [r].\n\n[r]:\n  hit-gate.py\n",
                     b"See [r].\n\n\n[r]: <missing%2Ers>\n",
                     b"See [the\nreader].\n\n[the\nreader]: ../../../scripts/hit-gates.py\n",
                     b"See [a\\]b].\n\n[a\\]b]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. > [r]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. - [r]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. 1. [r]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. > [r]: ../../../missing/scripts/hit-gate.py\n",
                     b"Step [2]: run scripts/hit-gate.py.\n",
                     b"See [r].\n\n1. > [r]:\n  ../../../scripts/hit-gates.py\n",
                     b"See [the\nreader].\n\n[the\nreader]:\n  ../../../missing/scripts/hit-gate.py\n"):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + text.count(bytes([10]))})",
                                cited(text, *actions))
        # A link to a production source cites the file at its destination and asks for that file's anchor.
        for text in (b"See [the reader](../../../scripts/hit-gate.py#L10:20).\n",
                     b"See [the reader][r].\n\n[r]: ../../../scripts/hit-gate.py\n",
                     b"See [the reader][r].\n\n[r]: ../../../scripts/hit%2Dgate.py?x=1&y=2\n",
                     b"See [the reader][r].\n\n[r]: ../../../scripts/hit&#45;gate.py\\#L10\n"):
            with self.subTest(text):
                self.refuse(loose(gate_py), cited(text))
                self.assertEqual(self.check(cited(text, one, reader))["runbooks"], {SLUG: "DRAFT"})
        fenced = b"```\nsed -n 1,5p scripts/hit-gate.py > <out>\n```\n"
        self.refuse(loose(gate_py), cited(fenced))
        self.assertEqual(self.check(cited(fenced, one, reader))["runbooks"], {SLUG: "DRAFT"})
        # Only a fenced line is code. The page shows what follows the end of a comment block on its line, so in
        # a text that holds a comment every line keeps to plain text, the fenced ones too. So does every line
        # of a text that holds a run of three backticks or tildes off the first column, in a sentence or inside
        # a fenced block, where the scan's fenced blocks may not be the page's.
        self.refuse(loose(gate_py), cited(b"<pre>\n```\n</pre>\nSee scripts/hit-*gate*.py.\n"))
        for text, line in ((b"```\nls\n```\n<!--\nnote\n--> See scripts/hit-<b>gate</b>.py.\n", 6),
                           (b"<pre>\n```\n</pre>\nSee scripts/hit-<b>gate</b>.py.\n", 4),
                           (b"<!-- note -->\n" + fenced, 3), (b"Run ```ls``` now.\n" + fenced, 3),
                           (b"```\nprintf '~~~'; sed -n 1,5p scripts/hit-gate.py > <out>\n```\n", 2)):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + line})", cited(text, *actions))
        # A line that names a source file is read only where the scan pairs its code spans as the page does
        # (`rd.unspanned`). Where a line keeps a backtick outside the spans of its line (a span that wraps, a
        # span behind an escaped backslash or an escaped backtick), the page can show as text what the scan
        # reads as code between two backticks of that line or of a later one in its run of lines: a name that
        # a tag splits, and a link to a file git does not track. A `<` on such a line also leaves no line of
        # the text fenced, since the tag may be live on the page.
        for text, line in ((b"See `foo\nbar` scripts/hit-<b>gate</b>.py `baz`\n", 2),
                           (b"See `foo\nbar\nbaz` scripts/hit-<b>gate</b>.py `qux` and `quux\n", 3),
                           (b"See \\\\`a` scripts/hit-<b>gate</b>.py `b`\n", 1),
                           (b"See \\``a` scripts/hit-<b>gate</b>.py `b`\n", 1),
                           (b"See `foo\nbar` [the reader](../../../scripts/hit-gates.py) `baz`\n", 2),
                           (b"See `foo\nbar` <b>x</b> `baz`\n" + fenced, 4),
                           # A backtick inside a link's destination or a web address opens no span on the
                           # page, which shows the name and the link behind it.
                           (b"See [a](x`y) scripts/hit-<b>gate</b>.py [b](z`w)\n", 1),
                           (b"See [a](x`y) [the reader](../../../scripts/hit-gates.py) [b](z`w)\n", 1),
                           (b"See https://a.example/`b scripts/hit-<b>gate</b>.py `c\n", 1),
                           (b'See [a](x\n"t`") scripts/hit-<b>gate</b>.py `z\n', 2),
                           # A backtick inside the label of a footnote's definition opens no span either.
                           (b"See [^a`b].\n\n[^a`b]: `c` scripts/hit-<b>gate</b>.py `d\n", 3),
                           # The tag that opens a raw HTML block stands ahead of the spans of its run.
                           (b"<div>\nSee `scripts/hit-<b>gate</b>.py`.\n</div>\n", 2)):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + line})", cited(text, *actions))
        # A line that names no source file is not read, so a span that wraps asks for nothing, and a run of
        # lines the scan pairs no span on ends at a blank line and at a fenced block, whose lines stay code.
        self.assertEqual(self.check(cited(b"A span `that\nwraps` names no file.\n"))["runbooks"], {SLUG: "DRAFT"})
        for text in (b"A span `that\nwraps.\n\nSee scripts/hit-gate.py.\n", b"A span `that\n" + fenced):
            with self.subTest(text):
                self.refuse(loose(gate_py), cited(text))
                self.assertEqual(self.check(cited(text, one, reader))["runbooks"], {SLUG: "DRAFT"})
        # Where no line of a text counts as fenced, a line that a fence run leads ends a run of lines: three
        # backticks or tildes behind at most three spaces, the backticks with no backtick behind them on the
        # line. The page reads such a line as a fence or, inside a raw HTML block, as text, and pairs none of its
        # backticks with one of another line. A run with a backtick behind it, and a run behind four spaces
        # under a line of text, are text of that paragraph, and a span that wraps runs on through them.
        self.refuse(loose(gate_py), cited(b"<pre>\nA span `that\n~~~\n</pre>\nSee scripts/hit-*gate*.py.\n"))
        for text, line in ((b"```a` b\nc` scripts/hit-<b>gate</b>.py `d` e `f\n", 2),
                           (b"A span `that\n    ```\nwraps` scripts/hit-<b>gate</b>.py `x` y `z\n", 3)):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + line})", cited(text, *actions))
        # The scan models no raw HTML block and no table (`rd.unspanned`). Inside such a block the page pairs no
        # backticks, and it ends a table cell at a pipe inside a span: on these lines it shows whole a name that
        # the scan reads as code a tag splits, and the entry is asked for no anchor. A raw HTML block that a
        # blank line ends holds its tag ahead of each span in it, so only one that runs on over a blank line
        # is read so.
        for text in (b"<pre>\n\nSee `scripts/hit-<b>gate</b>.py`.\n</pre>\n",
                     b"| a | b |\n| --- | --- |\n| x ` y | scripts/hit-<b>gate</b>.py | v ` w |\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})
        # A cited Rust file that the module tree does not place in a build is refused with the reason, whatever
        # the entry anchors: the file may be in a build by a declaration this check does not read.
        for text in (b"See `crates/spdk-sys/native/metadata.rs`.\n", b"See `spdk-sys/native/metadata.rs`.\n"):
            with self.subTest(text):
                self.refuse(f"runbook {SLUG} cites a Rust source this check cannot place in a build: no file above "
                            "crates/spdk-sys/native/metadata.rs declares it, and it is no crate root", cited(text))
        with mock.patch.object(rd.mf, "rust_declarations", side_effect=rd.Refusal("the lister did not run")):
            self.refuse(f"runbook {SLUG} cites a Rust source this check cannot place in a build: its parent module "
                        "crates/kestrike/src/storage/store/mod.rs: the lister did not run",
                        cited(b"See `storage/store/dynamo.rs`.\n"))
        # A tail that more than one production source ends in names no one file, whatever the entry anchors.
        config = {"path": "crates/kestrike-reconciler/src/config.rs", "symbol": "pub fn load", "sha256": None}
        for actions in ((one,), (one, config)):
            self.refuse(f"runbook {SLUG} cites ['src/config.rs'], each of which names more than one production "
                        "source", cited(b"The service file is read in `src/config.rs`.\n", *actions))
        self.assertEqual(self.check(cited(b"The service file is read in `kestrike-reconciler/src/config.rs`.\n", one,
                                          config))["runbooks"], {SLUG: "DRAFT"})
        # Entries of one file hold one list of actions, and the first of them is refused by its name.
        (self.root / RUNBOOK).write_bytes(self.body + b"See scripts/hit-gate.py.\n")
        self.refuse(loose("scripts/hit-gate.py"), entry(), entry("RB-hold-store"))
        # A path the entry anchors, a test file, a file of another kind, a path that names no file, a file name
        # with no directory and a tail no source ends in ask for no anchor.
        for text in (b"The check is `scripts/readiness.py`.\n", b"The cases are in `scripts/test-readiness.py`.\n",
                     b"See `failover/admission_tests.rs` and `docs/agents/ci.md`.\n",
                     b"The fixture is `crates/kestrike/src/bind/fixture.rs`, which its parent gates to tests.\n",
                     b"See `scripts/no-such-file.py`, `hit-gate.py`, `dynamo.rs` and `xscripts/hit-gate.py`.\n",
                     b"See `scripts/hit-gate.pyc`, `scripts/hit-gate.py/x` and `no/xscripts/hit-gate.py`.\n",
                     b"See `scripts/hit-gate.py.bak`, `scripts/hit-gate.py.2` and scripts/hit-gate.py_old.\n",
                     b"See `scripts/hit-gate.py..bak`, `scripts/hit-gate.py.-bak` and scripts/hit-gate.py./x.\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})

    def test_the_source_inventory_holds_the_files_git_tracks(self):
        # A file outside the revision changes no citation's reading: an untracked source that ends in a cited
        # tail makes no citation ambiguous.
        for cached in (rd.source_files, rd.mf.tracked):
            cached.cache_clear()
            self.addCleanup(cached.cache_clear)
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for path in ("scripts/pkg/tool.py", "crates/x/src/pkg/tool.py", "crates/x/src/lib.rs", "docs/tool.py",
                         "scripts/notes.md"):
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text("")
            for args in (("init", "--quiet"), ("add", "scripts", "docs", "crates/x/src/lib.rs")):
                subprocess.run(["git", "-C", temp, *args], capture_output=True, check=True)
            with mock.patch.object(rd.mf, "ROOT", root):
                tracked = {"tool.py": ["docs/tool.py", "scripts/pkg/tool.py"], "lib.rs": ["crates/x/src/lib.rs"]}
                self.assertEqual(rd.source_files(), tracked)
                # The listing is the same under each pathspec mode the caller's environment can set.
                for mode in ("GIT_GLOB_PATHSPECS", "GIT_LITERAL_PATHSPECS", "GIT_ICASE_PATHSPECS"):
                    with self.subTest(mode), mock.patch.dict(os.environ, {mode: "1"}):
                        rd.source_files.cache_clear()
                        rd.mf.tracked.cache_clear()
                        self.assertEqual(rd.source_files(), tracked)
                # A citation names a tracked file by its path from the root, in any spelling of it, or by the
                # tail of a path under `crates/` or `scripts/`; a file git does not track is named by neither.
                self.assertEqual(rd.SOURCE.findall("See .crate/tool.py, ./.crate/tool.py and x.crate/tool.py."),
                                 [".crate/tool.py", ".crate/tool.py", "x.crate/tool.py"])
                self.assertEqual(rd.SOURCE.findall("See -crate/tool.py, ./-crate/tool.py and _crate/tool.py."),
                                 ["-crate/tool.py", "-crate/tool.py", "_crate/tool.py"])
                for cite, named in (("scripts/pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("docs/tool.py", ["docs/tool.py"]),
                                    ("docs/../scripts/./pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("x/src/lib.rs", ["crates/x/src/lib.rs"]),
                                    ("crates/x/src/pkg/tool.py", []), ("src/pkg/tool.py", []),
                                    ("../docs/tool.py", ["docs/tool.py"]), ("scripts/notes.py", []),
                                    ("/opt/checkout/scripts/pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    (".../scripts/pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("opt/x/src/lib.rs", []), (".../x/src/lib.rs", ["crates/x/src/lib.rs"]),
                                    (".../lib.rs", []), ("scripts/.../tool.py", ["scripts/pkg/tool.py"]),
                                    ("crates/.../lib.rs", ["crates/x/src/lib.rs"]),
                                    ("crates/.../src/lib.rs", ["crates/x/src/lib.rs"]),
                                    ("docs/.../lib.rs", []), ("crates/.../.../lib.rs", ["crates/x/src/lib.rs"]),
                                    (".../x/.../lib.rs", ["crates/x/src/lib.rs"]), ("crates/.../x/lib.rs", []),
                                    ("x/.../lib.rs", ["crates/x/src/lib.rs"]),
                                    ("opt/checkout/scripts/.../tool.py", ["scripts/pkg/tool.py"]),
                                    ("opt/.../lib.rs", [])):
                    with self.subTest(cite):
                        self.assertTrue((root / "crates/x/src/pkg/tool.py").is_file())
                        self.assertEqual(rd.named_sources(cite), named)
        # A leading `...` leaves out any number of directories, none included: it names the file at the rest of the
        # path from the root together with each file under `crates/` or `scripts/` that ends in it, so a citation
        # that fits two production sources is refused as one that names no one file. Behind it a file name alone
        # names no file, as a file name with no directory does.
        both = ["crates/demo/scripts/readiness.py", "scripts/readiness.py"]
        for listed, cite, named in ((both, ".../scripts/readiness.py", both),
                                    (both[1:], ".../scripts/readiness.py", both[1:]),
                                    (both[:1], ".../scripts/readiness.py", both[:1]),
                                    (both, "scripts/readiness.py", both[1:]),
                                    (both, ".../readiness.py", []), (["readiness.py"], ".../readiness.py", [])):
            with self.subTest(cite=cite, listed=listed), mock.patch.object(
                    rd, "source_files", return_value={"readiness.py": listed}):
                self.assertEqual(rd.named_sources(cite), named)

    def test_a_runbook_item_of_another_kind_and_a_junk_entry_are_refused(self):
        slug = SLUG
        record = edited(lambda r: item(r, "runbook-coverage").update(source=f"runbook:{slug}", kind="simulation"))
        self.refuse("a runbook item is a rehearsal of an index entry", entry(), record=record)
        self.refuse("malformed runbook index: an entry is not", "junk")

    def test_a_package_names_runbooks_the_index_holds(self):
        record, ctx = self.pair(entry())
        package(ctx["gamedays"], "GD-8")["runbooks"] = [SLUG]
        self.assertIn("GD-8", rd.check(record, ctx)["gamedays"])
        self.assertIn("it names no runbook to walk", rd.check(record, ctx)["gamedays"]["GD-11"]["blocked"])
        package(ctx["gamedays"], "GD-11")["runbooks"] = [SLUG]
        self.assertNotIn("it names no runbook to walk", rd.check(record, ctx)["gamedays"]["GD-11"]["blocked"])

    def test_a_committed_runbook_cites_a_source_by_its_symbol_and_never_by_a_line_number(self):
        # Edits above a cited symbol can shift its line number and leave the citation pointing to different code.
        cited = {path.name: re.findall(r"[\w/]+\.rs:\d+(?:-\d+)?", path.read_text(encoding="utf-8"))
                 for path in sorted((ROOT / rd.RUNBOOKS).glob("*.md"))}
        self.assertIn("RB-wave.md", cited)
        self.assertEqual({name: lines for name, lines in cited.items() if lines}, {})

    def test_a_committed_runbook_passes_its_read_profile_first_to_every_aws_command(self):
        profiles = {"ec2": "--profile {ec2_read_profile}", "dynamodb": "--profile {store_read_profile}"}

        def commands(text):
            # A command starts at the word `aws` that a blank, a tab or the end of its line follows, and runs to the
            # next such word, or to the end of its line or of its code span. A line that ends in a backslash is joined
            # to the next with nothing between them, as the shell joins it, and no other line continues. The word
            # starts a command wherever it stands, inside a quoted word and behind a path too: the rule cannot tell
            # `echo '...'` from `sh -c '...'`, and a command a runbook shows is held to its profile either way. So a
            # command in a comment or in a quoted text that no shell runs is judged as well. One place is left out:
            # directly behind `=` or `,` the word ends an argument's value, as in `Values=aws platform`, and starts
            # none. A code span that holds the word alone names the tool. The rule reads the letters `aws`: a name of
            # the tool that the shell puts together, as `'aws'`, `a''ws` or `$AWS`, is not seen.
            start = r"(?<![=,])\baws(?:[ \t]"
            return [found.split() for found in re.findall(
                start + r"+|$)((?:(?!" + start + r"|$))[^\n`])*)", text.replace("\\\n", ""), re.M)]

        def opens_with_its_profile(words):
            service, call = (words + ["", ""])[:2]
            return (service in profiles and re.fullmatch(r"[a-z][a-z0-9-]*", call) is not None
                    and words[2:4] == profiles[service].split())

        def unprofiled(text):
            # A command opens with four words: a service of `profiles`, a subcommand of lowercase letters, digits and
            # hyphens, and the two words of that service's profile. Every other form is returned: a flag ahead of the
            # service or of the subcommand, another service, and a profile that is absent, comes later or is written
            # another way, a separator or a closing quote joined to one of the four words included.
            return [" ".join(["aws", *words]) for words in commands(text) if not opens_with_its_profile(words)]

        texts = {path.name: path.read_text(encoding="utf-8") for path in sorted((ROOT / rd.RUNBOOKS).glob("*.md"))}
        self.assertEqual([words[1] for words in commands(texts["RB-orphan-cleanup.md"])], ["describe-volumes", "scan"])
        self.assertEqual({name: found for name, text in texts.items() if (found := unprofiled(text))}, {})
        for text, found in (
                ("(`crates/kestrike-aws/src/ec2/pages.rs`): `aws ec2 describe-volumes --profile {ec2_read_profile}"
                 " --region {region}`\n```\naws dynamodb scan \\\n  --profile {store_read_profile} \\\n"
                 "  --table-name {store_table}\n```\n", []),
                ("`aws  ec2\tdescribe-volumes  --profile\t{ec2_read_profile}`", []),
                ("run `aws ec2 describe-volumes` first", ["aws ec2 describe-volumes"]),
                ("`aws\tec2 describe-volumes`", ["aws ec2 describe-volumes"]),
                ("`aws --region {region} ec2 describe-volumes --profile {ec2_read_profile}`",
                 ["aws --region {region} ec2 describe-volumes --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile={ec2_read_profile}`",
                 ["aws ec2 describe-volumes --profile={ec2_read_profile}"]),
                ("`aws ec2 describe-volumes -r x`", ["aws ec2 describe-volumes -r x"]),
                ("aws ec2 describe-volumes \\\n  --region {region} --profile {ec2_read_profile}\n",
                 ["aws ec2 describe-volumes --region {region} --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-instance-status --include-all-instances`",
                 ["aws ec2 describe-instance-status --include-all-instances"]),
                ("`aws sts get-caller-identity`", ["aws sts get-caller-identity"]),
                ("`aws ec2 --no-verify-ssl --profile {ec2_read_profile} describe-volumes`",
                 ["aws ec2 --no-verify-ssl --profile {ec2_read_profile} describe-volumes"]),
                ("`aws dynamodb scan --profile {ec2_read_profile} --table-name {store_table}`",
                 ["aws dynamodb scan --profile {ec2_read_profile} --table-name {store_table}"]),
                ("`aws ec2 describe-instance-status --include-all-instances --profile {ec2_read_profile}`",
                 ["aws ec2 describe-instance-status --include-all-instances --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && aws dynamodb scan`", ["aws dynamodb scan"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} && aws dynamodb scan"
                 " --profile {store_read_profile} --table-name {store_table}`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} | aws dynamodb scan --profile"
                 " {ec2_read_profile}`", ["aws dynamodb scan --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes && aws dynamodb scan --profile {store_read_profile}`",
                 ["aws ec2 describe-volumes &&"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile}; aws dynamodb scan`",
                 ["aws ec2 describe-volumes --profile {ec2_read_profile};", "aws dynamodb scan"]),
                ("aws ec2 describe-volumes --profile {ec2_read_profile} && \\\n  aws dynamodb scan\n",
                 ["aws dynamodb scan"]),
                ("```\naws\nec2 describe-volumes --profile {ec2_read_profile}\n```\n", ["aws"]),
                ("aws \t\ndynamodb scan --profile {store_read_profile}\n", ["aws"]),
                ("aws ec2 describe-volumes --profile {ec2_read_profile} && aws", ["aws"]),
                ("the `aws` tool takes `--profile {ec2_read_profile}`", []),
                ("`aws dynamodb scan; --profile {store_read_profile}`",
                 ["aws dynamodb scan; --profile {store_read_profile}"]),
                ("`aws ec2 describe-volumes& --profile {ec2_read_profile}`",
                 ["aws ec2 describe-volumes& --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes| --profile {ec2_read_profile}`",
                 ["aws ec2 describe-volumes| --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes) --profile {ec2_read_profile}`",
                 ["aws ec2 describe-volumes) --profile {ec2_read_profile}"]),
                ("`aws ec2 Describe-Volumes --profile {ec2_read_profile}`",
                 ["aws ec2 Describe-Volumes --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-ipv6-pools --profile {ec2_read_profile}`", []),
                ("```\naw\\\ns ec2 describe-volumes\n```\n", ["aws ec2 describe-volumes"]),
                ("aws ec2 describe-volumes\\\n--profile {ec2_read_profile}\n",
                 ["aws ec2 describe-volumes--profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters"
                 " 'Name=tag:team,Values=aws platform'`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} | jq '.x | select(.y == \"aws z\")'`",
                 ["aws z\")'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} # then aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`aws ec2 describe-images --profile {ec2_read_profile} --owners aws`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} > out.json 2>&1 && aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`sudo aws ec2 describe-volumes`", ["aws ec2 describe-volumes"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters Name=a,Values=it's`", []),
                ("`aws dynamodb scan --profile {store_read_profile} --segment 0#1 && aws ec2 describe-volumes`",
                 ["aws ec2 describe-volumes"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters '' aws`", []),
                ("`aws ec2 describe_volumes --profile {ec2_read_profile}`",
                 ["aws ec2 describe_volumes --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && sudo aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --volume-ids $(aws dynamodb scan)`",
                 ["aws dynamodb scan)"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --volume-ids"
                 " \"$(aws dynamodb scan --table-name {store_table})\"`",
                 ["aws dynamodb scan --table-name {store_table})\""]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile}; sh -c 'aws dynamodb scan --table-name"
                 " {store_table}'`",
                 ["aws ec2 describe-volumes --profile {ec2_read_profile}; sh -c '",
                  "aws dynamodb scan --table-name {store_table}'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} | ssh {host} 'aws dynamodb scan'`",
                 ["aws dynamodb scan'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && eval \"aws dynamodb scan\"`",
                 ["aws dynamodb scan\""]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && /usr/local/bin/aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`ids=\"$(aws dynamodb scan --table-name {store_table})\"`",
                 ["aws dynamodb scan --table-name {store_table})\""]),
                ("`ids=\"$(aws ec2 describe-volumes --profile {ec2_read_profile} --region {region})\"`", []),
                ("`sh -c 'aws dynamodb scan --profile {store_read_profile} --table-name {store_table}'`", []),
                ("`echo 'aws ec2 describe-volumes'`", ["aws ec2 describe-volumes'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters"
                 " Name=owner-alias,Values=self,aws other`", []),
                ("`aws ec2 describe-images --profile {ec2_read_profile} --owner-alias=aws --region {region}`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters 'Name=description,Values=x'"
                 " --note 'aws platform team'`", ["aws platform team'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && 'aws' dynamodb scan`", []),
                ("`aws ec2 describe-volumes --filters Name=owner-alias,Values=aws self`",
                 ["aws ec2 describe-volumes --filters Name=owner-alias,Values=aws self"])):
            with self.subTest(text):
                self.assertEqual(unprofiled(text), found)

    def capacity(self):
        text = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        found = re.search(r"^## The capacity proof of step 4\n.*?(?=^## |\Z)", text, re.M | re.S)
        assert found is not None
        return " ".join(found.group().split())

    def step(self, name, number):
        text = (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8")
        found = re.search(rf"^### Step {number}: .*?(?=^#|\Z)", text, re.M | re.S)
        assert found is not None, (name, number)
        return " ".join(found.group().split())

    def test_a_committed_abandon_proof_names_the_operation_released_and_reads_a_hibernated_host_as_running(self):
        proof = self.step("RB-wave.md", 7).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        self.assertIn("`Command::Abandon { id }`", self.step("RB-wave.md", 7))
        for mark in ("the retry's operation id", "terminated, or stopped with hibernation ruled out",
                     "HibernationOptions.Configured", "read any other answer as a running host",
                     "another owner, generation or attempt counter"):
            self.assertIn(mark, proof)
        self.assertNotIn("stopped or terminated", proof)

    def test_a_committed_wave_runbook_states_which_restarts_halt_the_gate_and_what_an_abandon_releases(self):
        text = " ".join((ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8").split())
        code = text.partition("## What the code does")[2].partition("### Step 1:")[0]
        for mark in ("`Gate::watched`", "from its basic evidence to its full evidence", "`Gate::verified`",
                     "`Gate::color_done`", "An `Abandon` releases an unreleased action only"):
            self.assertIn(mark, code)
        resume = self.step("RB-wave.md", 6).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("an `Abandon` does not release it", resume)
        start = self.step("RB-wave.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("`halted`", start)

    def test_a_committed_attach_slot_runbook_covers_an_ended_registrant_whose_entry_was_shed(self):
        find = self.step("RB-attach-slots.md", "K1")
        self.assertIn("`registrant-ended`", find.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        shed = find.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("the record retains no entry", rd.TBD, "escalate to `{escalation_owner}`"):
            self.assertIn(mark, shed)

    def test_a_committed_blocker_runbook_blocks_the_read_of_a_suspecting_hosts_partition(self):
        # A host's partition is a field of the directory file alone, which the read role cannot read.
        escalate = self.step("RB-blocker.md", "N1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        proof = self.step("RB-blocker.md", "N2").partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark, text in ((rd.TBD, escalate.partition("partition")[2]), ("the partition was not read", escalate),
                           ("partition, whose read is blocked", proof)):
            with self.subTest(mark):
                self.assertIn(mark, text)

    def test_a_committed_retirement_of_a_refused_format_keeps_a_sealed_or_unread_root_version_retained(self):
        precondition = self.step("RB-blocker.md", "M3").partition("**Precondition:**")[2].partition(
            "- **Target proof:**")[0]
        exits = self.step("RB-retirement.md", 3).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        unread = self.step("RB-blocker.md", "M1").partition("whose version cannot be read")[2].partition(
            "A `slot-unreadable`")[0]
        for mark, text in (("it is not `0x8005`", precondition),
                           ("whose root version is unread takes no step M3", precondition),
                           ("read as `0x8005`, this build's sealed", exits),
                           ("or could not read takes no exit", exits), ("the volume is retained", exits),
                           ("Step M3 does not serve it", unread), ("the volume retained", unread)):
            with self.subTest(mark):
                self.assertIn(mark, text)
        held = "or could not read takes no exit, also where the loop reads its active volume lost"
        with self.subTest("the hold is step 3's first decision"):
            self.assertIn(held, exits)
            for later in ("exit A", "exit B", "the loop reads lost"):
                self.assertNotIn(later, exits.partition(held)[0])
        loss = exits.partition("A request whose active volume the loop reads lost")[2].partition(
            "For a fresh acquisition's request")[0]
        for mark in ("whatever cause step 2 read, unless the first decision holds it",
                     "Each exit B of this rule, on the list, on the provider's diagnosis and behind a released hold, "
                     "is the exit of a request the first decision does not hold"):
            with self.subTest("the rule for a lost active volume excepts a held request", mark=mark):
                self.assertIn(mark, loss)
        declared = self.step("RB-retirement.md", r"6 \(exit B\)").partition("**Precondition:**")[2].partition(
            "- **Target proof:**")[0]
        with self.subTest("step 6's precondition"):
            self.assertIn("a `foreign-format` request whose root version step M1 read as `0x8005` or could not read "
                          "has no exit B, also where its active volume reads lost", declared)
        newer = ("A `foreign-format` request whose root version step M1 read above this build's `VERSION` and not as "
                 "`0x8005`, a newer build's root, takes no exit while a rollback is open, also where the loop reads "
                 "its active volume lost")
        with self.subTest("a newer build's root during an open rollback is held ahead of every exit"):
            self.assertIn(newer, exits)
            for later in ("exit A", "exit B"):
                self.assertNotIn(later, exits.partition(newer)[0])
        for mark, text in (("the one gate of every `foreign-format` request", exits),
                           ("Once no rollback is open such a request leaves the hold", exits),
                           ("each leave a held request held", exits),
                           ("a newer build's root, above this build's `VERSION` and not `0x8005`, has no exit B "
                            "while a rollback is open", declared),
                           ("takes no step M3 while a rollback is open (step M1), also where the loop reads the "
                            "volume lost", precondition)):
            with self.subTest("the rollback hold", mark=mark):
                self.assertIn(mark, text)

    def test_a_committed_blocker_runbook_keeps_each_sentence_that_holds_a_sealed_or_unread_root_from_exit_b(self):
        find, recognise = self.step("RB-blocker.md", 1), self.step("RB-blocker.md", "M1")
        action = recognise.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        deviation = recognise.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        listed = self.step("RB-blocker.md", "M2").partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        precondition = self.step("RB-blocker.md", "M3").partition("**Precondition:**")[2].partition(
            "- **Target proof:**")[0]
        exits = self.step("RB-retirement.md", 3).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        marks = (
            ("step 1", find, "or cannot read is never served: step M1 holds it with the volume retained"),
            ("step M1, one slot named", action,
             "`ForeignFormat` names one slot, the first that holds a whole root of another version, slot A first, "
             "and that slot's version alone (`foreign` in `storage/recovery/root.rs`)"),
            ("step M1, slot B behind slot A", action,
             "where it names slot A, slot B's root version is a second reading, which no outcome carries"),
            ("step M1, a sealed root", deviation,
             "so step M3 and [RB-retirement](RB-retirement.md) exit B do not serve this entry, with a rollback open "
             "or without"),
            ("step M1, a sealed root holds here", deviation,
             "takes neither step M2 nor step M3: hold it here, with the request standing and the volume retained"),
            ("step M1, a sealed or unread slot B", deviation,
             "The same hold takes an entry whose outcome names slot A while slot B's root reads `0x8005` or is "
             "unread"),
            ("step M1, a newer build", deviation, "do not take step M3 while a rollback is open"),
            ("step M1, an unread version", deviation, "Step M3 does not serve it, with a rollback open or without"),
            ("step M1, an unread version holds", deviation,
             "Hold it with the request standing and the volume retained"),
            ("step M2", listed,
             "apart from them every `foreign-format` entry whose root version step M1 read as `0x8005` or could "
             "not read, which step M3 does not serve"),
            ("step M3, the named slot", precondition, "it is not `0x8005`, this build's sealed encoding"),
            ("step M3, slot B behind slot A", precondition,
             "with slot A named, slot B's version is read as well and is not `0x8005`"),
            ("step M3, slot B unread", precondition,
             "while it is unread the request stands with the volume retained"),
            ("step M3, a newer build", precondition,
             "A root version above this build's `VERSION` takes no step M3 while a rollback is open"),
            ("step M3, an unread version", precondition, "whose root version is unread takes no step M3"),
            ("step M3, the approver", precondition,
             "has checked the root version read for each slot against these rules"),
            ("RB-retirement step 3, both slots", exits,
             "The hold reads both root slots: a root of `0x8005` in slot B beside an admitted older root in slot A "
             "holds the request, and so does a slot B whose version is unread"),
        )
        for name, text, mark in marks:
            with self.subTest(name):
                self.assertIn(mark, text)

    def test_every_runbook_literal_of_a_root_version_above_this_builds_is_the_sealed_encodings(self):
        source = (ROOT / "crates/kestrike/src/storage/recovery/block.rs").read_text(encoding="utf-8")
        runbooks = indexed_runbooks()
        self.assertEqual(stray_root_versions(source, runbooks), [])
        sealed = root_version(source, "SECTORED")
        for name in ("RB-blocker.md", "RB-retirement.md"):
            with self.subTest(name):
                self.assertIn(f"`0x{sealed:04x}`", runbooks[f"{rd.RUNBOOKS}{name}"])
        moved = source.replace(f"const SECTORED: u16 = 0x{sealed:04x};", f"const SECTORED: u16 = 0x{sealed + 1:04x};")
        self.assertNotEqual(moved, source)
        with self.subTest("a constant that moved leaves the runbooks' literal stray"):
            self.assertIn((f"{rd.RUNBOOKS}RB-blocker.md", f"0x{sealed:04x}"), stray_root_versions(moved, runbooks))

    def row(self, name, row):
        text = (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8")
        found = re.search(rf"^\| {row} \| (.*) \|$", text, re.M)
        assert found is not None, (name, row)
        return found.group(1)

    def test_a_committed_control_plane_runbook_reads_an_accepted_report_where_the_loop_shows_it(self):
        compare, correct = self.step("RB-control-plane.md", "F1"), self.step("RB-control-plane.md", "F2")
        # The service prints a status line per tick and no line for a refused host report.
        with self.subTest("the journal line"):
            self.assertNotIn("the journal line", compare.partition("**Evidence:**")[2])
        invariant = correct.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        timeout = correct.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
        refused = self.row("RB-control-plane.md", "Verification").partition("A refused report (steps F1 and F2):")[2]
        # A key change drops the host's report state, so the host leaves the silent count and takes a live verdict
        # at its second accepted report. The plain status prints the verdict counts; the silent count and the
        # refused tag stand in the sealed status alone.
        for mark, text in (("two report periods", timeout), ("`zones.hosts.silent`", invariant), (rd.TBD, invariant),
                           ("`zones.hosts.silent`", refused), (rd.TBD, refused.partition("; or, where")[0]),
                           ("`complete.instances`", invariant), ("neither sealed field is read", invariant),
                           ("`complete.instances`", refused), ("neither sealed field was read", refused)):
            with self.subTest(mark=mark, text=text[:40]):
                self.assertIn(mark, text)
        # The counts name no host: the one reading that is this host's is every unretired host of the zone live,
        # on a tick that admitted the new directory version, and a delta of the counts proves nothing by itself.
        for mark, text in (("`live` under `verdicts` equals the number of", invariant),
                           ("`directory_version`", invariant), ("does not prove it", invariant),
                           ("states the acceptance as not read", invariant),
                           ("`live` under `verdicts` equals the number of", refused),
                           ("`directory_version`", refused), ("states the acceptance as not read", refused)):
            with self.subTest(mark=mark, text=text[:40]):
                self.assertIn(mark, text)

    def test_a_committed_control_plane_runbook_names_both_persons_of_each_two_person_step(self):
        # A step marked TWO-PERSON-REQUIRED names its requester and its approver in the evidence.
        name = "RB-control-plane.md"
        text = (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8")
        guarded = []
        for number in re.findall(r"^### Step ([^:\n]+): ", text, re.M):
            step = self.step(name, number)
            if "TWO-PERSON-REQUIRED" in step.partition("**Effect:**")[2].partition("- **Precondition:**")[0]:
                guarded.append(number)
                with self.subTest(step=number):
                    self.assertIn("both persons", step.partition("**Evidence:**")[2])
        self.assertIn("F2", guarded)
        with self.subTest("the header's Evidence row"):
            self.assertIn("both persons of step F2", self.row(name, "Evidence"))

    def test_a_committed_hold_runbook_verifies_a_lone_loss_by_the_states_the_plan_can_show(self):
        name = "RB-correlated-hold.md"
        lone = self.row(name, "Verification").partition("A volume lost alone:")[2].partition(
            "An exhausted generation:")[0]
        # `Initial` stands only at `E = 0`, and step A1's Deviation tells a created volume from a missing one.
        for mark in ("`Initial`, the temporary state", "`Protected`", "`Replacing` at `Created`",
                     "`ReplacementExhausted`, which opens step X1", "which of the three"):
            with self.subTest(mark):
                self.assertIn(mark, lone)
        # The header rows name who decides the read-only steps A1 and X1 and what those steps keep.
        for row, mark in (("Decision authority", "a volume lost alone and an exhausted generation"),
                          ("Evidence", "the shard rows, the record read and the escalation record")):
            with self.subTest(row):
                self.assertIn(mark, self.row(name, row))

    def test_a_committed_hold_runbook_gives_each_row_after_a_lone_loss_an_outcome(self):
        name = "RB-correlated-hold.md"
        lone = self.row(name, "Verification").partition("A volume lost alone:")[2].partition(
            "An exhausted generation:")[0]
        # `assess` returns an impaired active volume's row and a retirement request ahead of its `E = 0` test, and a
        # receipt at `Issued` records no outcome of its create, so a volume can stand under the attempt's token.
        for mark in ("`VolumeImpaired`", "(RB-hold-device.md#an-impaired-volume)", "`RetirementRequested`",
                     "(RB-retirement.md)", "records no outcome of its create", "under that token",
                     "outcome as unknown", "`Unobserved`"):
            with self.subTest(mark):
                self.assertIn(mark, lone)
        with self.subTest("no replacement"):
            self.assertNotIn("a confirmed loss with no replacement", lone)
        # Every state a shard row can print has its place in the clause: the variants of `ShardState`.
        for state in ("Protected", "Initial", "Enrolling", "NoCandidate", "Closed", "StandbyUnknown", "OwnerUnknown",
                      "VolumeImpaired", "LossUnconfirmed", "Replacing", "ReplacementHeld", "ReplacementExhausted",
                      "RetirementRequested", "Unobserved"):
            with self.subTest(state=state):
                self.assertIn(f"`{state}`", lone)
        watch = self.step(name, "A1").partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("step A1"):
            self.assertIn("`VolumeImpaired` on a row that left `Replacing`", watch)

    def test_a_committed_hold_runbook_releases_a_hold_beside_a_shard_record_of_shared_reach_alone(self):
        name = "RB-correlated-hold.md"
        read, release = self.step(name, 2), self.step(name, 4)
        invariant = read.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        deviation = read.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        proof = release.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        # Before the release, the operator rereads the shard record and confirms `Reach::Shared`.
        for part, mark in ((invariant, "and the shard record states shared reach (`Reach::Shared`)"),
                           (deviation, "The shard record states single reach (`Reach::Instance` or "
                                       "`Reach::Attached`): stop, release nothing and escalate to "
                                       "`{escalation_owner}`"),
                           (proof, "the shard record is one generation below the request and states shared "
                                   "reach, read again now")):
            with self.subTest(mark):
                self.assertIn(mark, part)

    def test_a_committed_hold_runbook_keeps_what_step_x1_reads_while_the_decoder_is_blocked(self):
        name = "RB-correlated-hold.md"
        kept = self.step(name, "X1").partition("**Evidence:**")[2]
        # Step X1 records the row and the item's `ver` while the decoder is blocked, and its Deviation the gauge.
        for mark in ("the record where the decoder read it", "the row and the item's `ver`", "the gauge"):
            with self.subTest(mark):
                self.assertIn(mark, kept)
        with self.subTest("the header's Evidence row"):
            self.assertIn("for step X1 the item's `ver`", self.row(name, "Evidence"))

    def test_a_committed_hold_runbook_marks_the_decision_of_step_x2_blocked(self):
        # Step X2's effect and action are blocked, and no ruling names who decides an exit at the last generation.
        authority = self.row("RB-correlated-hold.md", "Decision authority")
        blocked = authority.partition("step X2")[2].partition("For the release")[0]
        for mark in (rd.TBD, "`{escalation_owner}`"):
            with self.subTest(mark):
                self.assertIn(mark, blocked)

    def test_a_committed_hold_runbook_confirms_an_exhausted_generation_by_the_record_alone(self):
        confirm = self.step("RB-correlated-hold.md", "X1")
        action = confirm.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        # The gauge is the highest generation over the shards the tick read: it can refute the row and names no shard.
        gauge = action.partition("`zones.budgets.generation`")[2]
        for mark in ("names no shard", "only in a zone of one shard", "refutes the row"):
            with self.subTest(mark):
                self.assertIn(mark, gauge)
        with self.subTest("one of the two"):
            self.assertNotIn("Until one of the two exists", action)
        with self.subTest("the Deviation"):
            self.assertIn("gauge", confirm.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])

    def test_a_committed_store_runbook_lists_each_alarm_a_guide_sends_to_it_and_covers_its_log_steps(self):
        name = "RB-store-degraded.md"
        sent = set()
        for guide in sorted((ROOT / rd.RUNBOOKS).glob("RB-route-*.md")):
            for alarm, line in table_lines(guide.read_text(encoding="utf-8")):
                if any(file == name for file, _ in GUIDE_LINK.findall(line.split("|")[5])):
                    sent.add(alarm)
        # The scan reads the guides' decision rows: it finds the rows that name the runbook for one of their cases.
        self.assertLessEqual({"store-unread", "warm-up-unended", "publication-stuck", "store-regression"}, sent)
        points = self.row(name, "Entry points")
        for alarm in sorted(sent):
            with self.subTest(alarm):
                self.assertIn(f"`{alarm}`", points)
        # The header rows cover steps L1 and L2 as they cover the outage and the restore.
        for row, mark in (("Decision authority", "step L1"), ("Decision authority", "step L2"),
                          ("Evidence", "its raw item and its `ver`"), ("Evidence", "the escalation record"),
                          ("Required access", "the host's watermark log for step L2 (`TBD - BLOCKS EXECUTION`)"),
                          ("Global abort", "start a host owner's client over a watermark log")):
            with self.subTest(row=row, mark=mark):
                self.assertIn(mark, self.row(name, row))

    def test_a_committed_runbook_names_every_format_family_and_blocks_a_read_of_the_sealed_status(self):
        families = (ROOT / "crates/kestrike/src/failover/rollout/formats.rs").read_text(encoding="utf-8")
        count = re.search(r"pub const COUNT: usize = (\d+);", families)
        assert count is not None
        compare = self.step("RB-rollback.md", 1)
        listed = compare.partition("`Family` in `failover/rollout/formats.rs`: ")[2].partition(")")[0]
        self.assertEqual(len(listed.split(", ")), int(count.group(1)), listed)
        self.assertIn("attachment era", listed)
        detach = self.step("RB-attach-slots.md", "E1").partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        self.assertIn("in the sealed status", detach)
        self.assertIn(rd.TBD, detach.partition("in the sealed status")[2])

    def test_a_committed_wave_and_its_stop_state_what_done_shows(self):
        wave = (ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", wave, re.M)
        assert outcome is not None
        self.assertIn("hosts that own a shard", outcome.group())
        self.assertIn("A host of the color that owns no shard", " ".join(wave.split()))
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", stop, re.M)
        assert verification is not None
        self.assertIn("`gate.state` reads `Halted`, `Held` or `Done`", verification.group())
        for mark in ("covers the release's restarts only",
                     "an unreleased handoff can still stand, and step 2 abandons it"):
            self.assertIn(mark, verification.group())

    def test_a_committed_runbook_writes_a_gate_state_in_the_form_of_the_field_it_reads(self):
        # The sealed field's values are the labels the status contract holds, and no other: a label the contract
        # gains is a value the rule has to know.
        contract = json.loads(committed("crates/kestrike/src/failover/report/status_contract.json"))
        self.assertEqual(sorted(contract["labels"]["gate.state"]),
                         sorted([*(name.lower() for name in GATE_STATES), *SEALED_ONLY]))
        texts = indexed_runbooks()
        self.assertEqual({name: wrong for name, text in texts.items() if (wrong := miswritten_gate_states(text))}, {})
        self.assertIn("`gate.state` reads `Halted` or `Held` on each later tick", texts[f"{rd.RUNBOOKS}RB-wave.md"])
        # RB-handoff names the gate's state without the field, so the rule above reads none of these three; its one
        # status surface is `status.json`, and step 3 writes the state as that file prints it and the reason as a label.
        handoff = " ".join(texts[f"{rd.RUNBOOKS}RB-handoff.md"].split())
        for said in ("once the gate reads `Halted` with `progress-unverified` it refuses every handoff under a new id "
                     "`halted`",
                     "until then it reads `Held` with `resumed`, or `moved` when the record changed",
                     "while the gate reads `Held` with `resumed`, the target proof reads"):
            self.assertIn(said, handoff)
        for text, wrong in (
                ("`gate.state` reads `halted`.", [("gate.state", "halted")]),
                ("`gate.state` reads `Halted`, `held` or\n  `done` with no admission.",
                 [("gate.state", "held"), ("gate.state", "done")]),
                ("`gate.state` moves to `admitting`, then `verifying`; the first admission is the canary.",
                 [("gate.state", "admitting"), ("gate.state", "verifying")]),
                ("`gate.state` `Idle` and `idle`, or `Done`.", [("gate.state", "idle")]),
                ("`gate.state` reads `Halted`, or `held`, and `done`.",
                 [("gate.state", "held"), ("gate.state", "done")]),
                ("`zones.gate.state` reads `Halted`.", [("zones.gate.state", "Halted")]),
                ("`zones.gate.state` reads `halted` and `gate.state` reads `Halted`.", []),
                ("`zones.gate.state` reads `halted` and `gate.state` reads `halted`.", [("gate.state", "halted")]),
                ("`gate.state` reads `Held`, `Halted` or `zones.gate.state` reads `Done`.",
                 [("zones.gate.state", "Done")]),
                ("`gate.state` and `zones.gate.state` read `Halted`.", [("zones.gate.state", "Halted")]),
                ("`gate.state` `Idle` or `Done`, read from `status.json`; the entry reads `entries.hold` `held`.", []),
                ("`gate.state` reads one of five states. `admitting`: the tick admitted a restart.", []),
                ("`gate.state` in `status.json` reads `halted`.", [("gate.state", "halted")]),
                ("`gate.state`, which `status.json` prints, reads `Halted`, `held` or `done`.",
                 [("gate.state", "held"), ("gate.state", "done")]),
                ("`gate.state` of `{state_dir}/status.json` moves to `admitting`.", [("gate.state", "admitting")]),
                ("`gate.state` in `status.json` reads `Halted`.", []),
                ("`gate.state` and `gate.reason` of `status.json` read `halted` and `wave-halted`.", []),
                ("`gate.state` stands in `status.json`. The sealed status reads `halted`.", []),
                ("`gate.state` reads `HALTED`.", [("gate.state", "HALTED")]),
                ("`zones.gate.state` reads `HALTED`, `halted` or `hEld`.",
                 [("zones.gate.state", "HALTED"), ("zones.gate.state", "hEld")]),
                ("`gate.state` reads `Halted`, `HELD` or `done`.", [("gate.state", "HELD"), ("gate.state", "done")]),
                ("`gate.state` reads `HALTING` with `Wave-Halted`.", []),
                ("`gate.state` ([reading the status](README.md#reading-the-reconciler-status)) reads `halted`.",
                 [("gate.state", "halted")]),
                ("`zones.gate.state`, read as [the README](../failover/README.md#status) says, is `Held` or `done`.",
                 [("zones.gate.state", "Held")]),
                ("`gate.state` is read as [the README](README.md) says. The sealed status reads `halted`.", []),
                ("``gate.state`` reads ``halted``.", [("gate.state", "halted")]),
                ("`` zones.gate.state `` reads ``` Held ``` or `done`.", [("zones.gate.state", "Held")]),
                ("``gate.state`` reads ``Halted``, then `` `halted` `` in a sample.", []),
                ("`zones.gate.state` reads `Absent`.", [("zones.gate.state", "Absent")]),
                ("`zones.gate.state` reads `absent`, then `Idle`.", [("zones.gate.state", "Idle")]),
                ("`gate.state` reads `absent`.", [("gate.state", "absent")]),
                ("`gate.state` reads `Absent` or `halted`.", [("gate.state", "Absent"), ("gate.state", "halted")]),
                ("`gate.state` reads `Held`/`halted`.", [("gate.state", "halted")]),
                ("`gate.state` reads `Held` (`halted` after a halt) & `done`.",
                 [("gate.state", "halted"), ("gate.state", "done")]),
                ("`zones.gate.state` reads `held`; later `Done`.", [("zones.gate.state", "Done")]),
                # A state of another record reads as the field's where no span stands between; behind its own
                # field, as the runbooks write it, it ends the reading.
                ("`gate.state` reads `Idle`, while the hold reads `held`.", [("gate.state", "held")]),
                ("`gate.state` reads `Idle`, while `entries.hold` reads `held`.", []),
                ("The gate reads `halted` with `progress-unverified`.", [])):
            with self.subTest(text):
                self.assertEqual(miswritten_gate_states(text), wrong)

    def test_a_committed_runbook_declares_the_read_role_of_each_read_its_steps_make(self):
        texts = indexed_runbooks()
        missing = {}
        for name, text in texts.items():
            lacks = step_reads_undeclared(text, inherited_access(text, texts, indexed_files()))
            if lacks:
                missing[name] = lacks
        self.assertEqual(missing, {})
        # A runbook's parent is the index entry its row names, read from that entry's file: below a directory, and
        # under a name that is not its id.
        files = {"RB-stop": f"{rd.RUNBOOKS}routes/RB-stop.md", "RB-wave": f"{rd.RUNBOOKS}wave/main.md"}
        planted = {files["RB-stop"]: "| Required access | As [RB-wave](../wave/main.md); the stop. |\n",
                   files["RB-wave"]: "| Required access | `{state_dir}` of the wave. |\n"}
        self.assertEqual(inherited_access(planted[files["RB-stop"]], planted, files),
                         "| Required access | `{state_dir}` of the wave. |")
        self.assertEqual(inherited_access(planted[files["RB-wave"]], planted, files), "")

        def runbook(action, access="`{escalation_owner}`"):
            return f"| Required access | {access}. |\n\n## Procedure\n\n### Step 1: Read\n\n- **Action:** {action}\n"
        for action, roles in (
                ("`aws ec2 describe-volumes`", ["{ec2_read_role}"]),
                ("the read under\n  `--profile {ec2_read_profile}`", ["{ec2_read_role}"]),
                ("`aws dynamodb scan`", ["{store_read_role}"]),
                ("[a record](README.md#reading-a-store-record)", ["{store_read_role}"]),
                ("the shard-record\n  read", ["{store_read_role}"]),
                ("read every shard\n  record", ["{store_read_role}"]),
                ("edit `{directory_file}`", ["{directory_file}"]),
                ("[the edit](README.md#editing-the-directory-file)", ["{directory_file}", "{directory_lock}"]),
                ("the operator hold with\n  [RB-zone-hold](RB-zone-hold.md)", ["{directory_file}", "{directory_lock}"]),
                ("take `{directory_lock}`", ["{directory_lock}"]),
                ("`status.json`", ["{state_dir}"]),
                ("[the status](README.md#reading-the-reconciler-status)", ["{state_dir}"]),
                ("the journal under `{state_dir}`", ["{state_dir}"]),
                ("`{origin_rate_source}`", ["{origin_rate_source}"]),
                ("[a report](README.md#reading-a-host-report)", ["{report_viewer}"])):
            with self.subTest(action):
                self.assertEqual(step_reads_undeclared(runbook(action)), roles)
                self.assertEqual(step_reads_undeclared(runbook(action, "; ".join(f"`{role}`" for role in roles))), [])
                self.assertEqual(step_reads_undeclared(runbook(action), "; ".join(roles)), [])
        for label, text, lacks in (
                ("a denied read of the status", runbook(f"{NO_STATUS_READ} either"), []),
                ("the denial on two lines", runbook("The shard rows of `status.json` are no such\n  list either"), []),
                ("no step heading", runbook("`status.json`").replace("### Step 1: Read", "Read"), ["### Step"]),
                ("a heading of another word",
                 runbook("`status.json`", "`{state_dir}`").replace("### Step 1", "### Steps"), ["### Step"]),
                ("a level-four heading", runbook("`status.json`", "`{state_dir}`").replace("### Step", "#### Step"),
                 ["### Step"]),
                ("a heading inside a line",
                 runbook("`status.json`", "`{state_dir}`").replace("### Step", "See ### Step"), ["### Step"]),
                ("a heading with no body", runbook("x").partition("- **Action:**")[0], ["### Step"]),
                ("a heading that names a read and has no body",
                 runbook("x", "`{state_dir}`").partition("- **Action:**")[0].replace("Read", "Read `status.json`"),
                 ["### Step"]),
                ("headings with no body",
                 runbook("x").partition("- **Action:**")[0] + "### Step 2: Act\n", ["### Step"]),
                ("a read in a later step", runbook("x") + "\n### Step 2: Read `status.json`\n\n- **Action:** y\n",
                 ["{state_dir}"]),
                ("a read in a step's heading", runbook("x").replace("Read", "Read `status.json`"), ["{state_dir}"]),
                ("an empty step ahead of an appendix",
                 runbook("x").partition("- **Action:**")[0] + "## Appendix\n\nNotes.\n", ["### Step"]),
                ("a step that holds a level-four heading alone",
                 runbook("x").partition("- **Action:**")[0] + "#### Details\n", ["### Step"]),
                ("a step whose text stands under a level-four heading",
                 runbook("x").partition("- **Action:**")[0] + "#### Details\n\n- **Action:** `status.json`\n",
                 ["{state_dir}"]),
                ("an empty step ahead of one with a body",
                 runbook("x").partition("- **Action:**")[0] + "### Step 2: Act\n\n- **Action:** `status.json`\n",
                 ["{state_dir}"]),
                ("a read in an appendix behind the steps", runbook("x") + "\n## Appendix\n\n`status.json`\n",
                 ["{state_dir}"]),
                ("a step heading inside a fenced block alone",
                 runbook("x").replace("### Step 1: Read\n", "```\n### Step 1: Read\n") + "```\n", ["### Step"]),
                ("a step heading inside a block fenced by tildes alone",
                 runbook("x").replace("### Step 1: Read\n", "~~~\n### Step 1: Read\n") + "~~~\n", ["### Step"]),
                ("a step whose body is one fenced block",
                 runbook("x").replace("- **Action:** x\n", "```\naws ec2 describe-volumes\n```\n"), ["### Step"]),
                ("a step whose fenced block holds a line that starts with #",
                 runbook("x").replace("- **Action:** x\n", "```\n# read the volumes\naws ec2 describe-volumes\n```\n"),
                 ["### Step"]),
                ("a fenced example ahead of the first step",
                 runbook("x").replace("## Procedure\n", "## Procedure\n\n```\n### Step 9: Shown\n`status.json`\n```\n"),
                 []),
                ("a step heading inside a longer fenced block that holds a shorter fence line",
                 runbook("x").replace("### Step 1: Read\n", "````\n```\n### Step 1: Read\n") + "```\n````\n",
                 ["### Step"]),
                ("a step heading inside a comment block",
                 runbook("x").replace("### Step 1: Read\n", "<!--\n### Step 1: Read\n") + "-->\n", ["### Step"]),
                ("a line continued right behind the word aws",
                 runbook("run\n\n```\naws \\\nec2 describe-volumes --profile {ec2_read_profile}\n```"),
                 ["{ec2_read_role}"]),
                ("a step that holds a comment on one line alone",
                 runbook("x").partition("- **Action:**")[0] + "<!-- to be written -->\n", ["### Step"]),
                ("a step that holds a comment block alone",
                 runbook("x").partition("- **Action:**")[0] + "<!--\nto be written\n-->\n", ["### Step"]),
                ("a step that holds an anchor alone",
                 runbook("x").partition("- **Action:**")[0] + '<a id="read"></a>\n', ["### Step"]),
                ("a step heading behind three blanks",
                 runbook("`status.json`").replace("### Step 1: Read", "   ### Step 1: Read"), ["{state_dir}"]),
                ("a step heading behind a quote marker",
                 runbook("`status.json`", "`{state_dir}`").replace("### Step 1: Read", "> ### Step 1: Read"),
                 ["### Step"]),
                ("a step with a field and a fenced command", runbook("run\n\n```\naws ec2 describe-volumes\n```"),
                 ["{ec2_read_role}"]),
                ("a read inside a comment block of a step", runbook("x") + "\n<!--\n`status.json`\n-->\n",
                 ["{state_dir}"]),
                ("a status link behind ./", runbook("[the status](./README.md#reading-the-reconciler-status)"),
                 ["{state_dir}"]),
                ("a status link in angle brackets", runbook("[the status](<README.md#reading-the-reconciler-status>)"),
                 ["{state_dir}"]),
                ("a status link with a title",
                 runbook('[the status](README.md#reading-the-reconciler-status "the status")'), ["{state_dir}"]),
                ("a store-record link behind ./", runbook("[a record](./README.md#reading-a-store-record)"),
                 ["{store_read_role}"]),
                ("a directory-edit link behind ./", runbook("[the edit](./README.md#editing-the-directory-file)"),
                 ["{directory_file}", "{directory_lock}"]),
                ("a host-report link behind ./", runbook("[a report](./README.md#reading-a-host-report)"),
                 ["{report_viewer}"]),
                ("a link to another section of the README",
                 runbook("[the rules](./README.md#rules-every-runbook-follows)"), []),
                ("the README named with no section", runbook("see [the README](README.md) and README.md"), []),
                ("a step that holds a link reference definition alone",
                 runbook("x").partition("- **Action:**")[0] + "[note]: https://example.invalid\n", []),
                ("a step that holds a rule alone", runbook("x").partition("- **Action:**")[0] + "---\n", []),
                ("a step that holds an empty list marker alone",
                 runbook("x").partition("- **Action:**")[0] + "-\n", [])):
            with self.subTest(label):
                self.assertEqual(step_reads_undeclared(text), lacks)

    def test_a_committed_orphan_proof_reads_every_shard_record_of_the_zone(self):
        prove = self.step("RB-orphan-cleanup.md", 2)
        action = prove.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("every shard record and every receipt of the store table", "aws dynamodb scan",
                     "--consistent-read", "`shard#`", "`replacement#`", "to its last page"):
            self.assertIn(mark, action)
        self.assertNotIn("by the shard rows of `status.json`", action)
        holds = prove.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("no shard record of the table", holds)

    def test_a_committed_cap_raise_is_irreversible_and_a_stop_records_its_decision_on_closing(self):
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        raised = self.step("RB-census.md", 3)
        self.assertIn("IRREVERSIBLE", raised.partition("**Effect:**")[2].partition("- **Precondition:**")[0])
        highest = re.search(r"^\| Highest effect and overlays \|.*$", census, re.M)
        assert highest is not None
        self.assertIn("IRREVERSIBLE", highest.group())
        back = raised.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        self.assertIn("none for the census", back)
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", stop, re.M)
        verification = re.search(r"^\| Verification \|.*$", stop, re.M)
        assert outcome is not None and verification is not None
        self.assertIn("where step 3's recorded decision is to close", outcome.group())
        self.assertIn("the decision on closing writable traffic is recorded, to close or not", verification.group())
        close = self.step("RB-emergency-stop.md", 3)
        self.assertIn("to close or not", close.partition("**Evidence:**")[2])

    def test_a_committed_handoff_proves_an_active_target_and_verifies_a_resumed_one(self):
        text = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        proof = self.step("RB-handoff.md", 1).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        self.assertIn("reads `active` in `{directory_file}`", proof)
        verification = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verification is not None
        for mark in ("`E + 2`", "resumed in place", "names the original owner at its `(g, E)`", "released"):
            self.assertIn(mark, verification.group())
        compare = self.step("RB-rollback.md", 1)
        self.assertIn("holds the wave `stale`", compare)

    def test_a_committed_handoff_keeps_its_target_active_through_admission_and_verifies_without_an_exit_report(self):
        request, verify = self.step("RB-handoff.md", 2), self.step("RB-handoff.md", 4)
        before = request.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("`{directory_lock}` is held from step 1's read of `{directory_file}`", before)
        admitted = request.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("The admitted target reads `draining`", admitted)
        ready = verify.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("reads `exited`", "its reports stopped", "the shard record names the target owner"):
            self.assertIn(mark, ready)

    def test_a_committed_zone_return_records_its_origin_baseline_and_a_decommission_reads_each_hosts_headroom(self):
        start, check = self.step("RB-zone-return.md", 3), self.step("RB-zone-return.md", 4)
        self.assertIn("`{origin_baseline}`", start.partition("**Target proof:**")[2].partition("- **Action:**")[0])
        self.assertIn("above `{origin_baseline}`",
                      check.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0])
        retire = self.capacity()
        for mark in ("`headroom.recovery`", "`headroom.attachments`", "`standbys_per_host_max`", "`host_roles_max`",
                     "a fresh report"):
            self.assertIn(mark, retire)

    def test_a_committed_fire_drill_opens_each_clean_twins_window_at_its_injection_and_closes_it_before_any_control(
            self):
        """A control's reports can meet another row than its own: the `registrant_foreign` control sets the flip and
        the `report` withdrawal on an owner entry, which the `retirement-requested` row reads. A twin that runs
        after any control can so run while its own alarm fires, and the drill closes every twin's window first."""
        drill = package(CTX["gamedays"], "GD-14")
        window = ("which opens at the twin's injection and stays open until the alarm delivery time has passed after "
                  "the evaluator records the twin's last report as received; every twin is injected, and its window "
                  "closes, before the first control history is injected, so that each twin runs while no control has "
                  "fired an alarm, its own row's or another row's that the control's reports also meet")
        action, reach = drill["injection"]["action"], drill["oracle"]["reach"]
        self.assertTrue(action.endswith(window), action[-320:])
        self.assertIn("the twin in its own window, which closes before the first control is injected;", reach)
        self.assertTrue(reach.endswith("; a twin whose window the log shows open at or after any control's injection "
                                       "failed to inject"), reach[-140:])
        for text in (action, reach):
            self.assertNotIn("before its control", text)
            self.assertNotIn("after its control", text)
        self.assertIn("no route records a page for a clean twin from its injection until the alarm delivery time "
                      "has passed after the evaluator records its last report as received", drill["oracle"]["expected"])
        self.assertNotIn("within its window", drill["oracle"]["expected"])

    def test_a_committed_fire_drill_injects_each_control_in_a_window_of_its_own_after_the_earlier_alarms_cleared(
            self):
        """The reference evaluator fires a row once when it starts to hold on a series and again only after it stops
        holding (`Series::latch` in `failover/report/alarm_tests/mod.rs`). The controls of `registrant_foreign` and
        `retirement_requested` write one series, host 1's entry of shard 1, and the first also meets the second's
        row, so a control injected while an earlier control's alarm fires can record no page of its own, and a page
        of that row still on its way could be taken for the later control's. Each control runs alone, after the
        earlier alarms cleared, in a window with a finite end, and a page counts for a drilled alarm only by the
        firing it names, one the evaluator records on a report of that alarm's own control (`Fired`)."""
        drill = package(CTX["gamedays"], "GD-14")
        action, reach, expected = drill["injection"]["action"], drill["oracle"]["reach"], drill["oracle"]["expected"]
        alone = ("into the staging evaluator, each control in an observation window of its own, which opens at the "
                 "control's injection, stays open until the route of every alarm the evaluator records the control "
                 "as raising, its own row's or another row's that its reports also meet, has recorded that alarm or "
                 "the alarm delivery time has passed after the evaluator records the control's last report as "
                 "received, whichever comes first, and closes once an operator has then cleared each of those "
                 "alarms; no control is injected while another control's window is open, so that each control is "
                 "injected while no earlier control's alarm fires and its row fires anew on its own reports; and "
                 "the clean twin of each drilled alarm, ")
        self.assertIn(alone, action)
        refused = ("; a control whose injection the log shows while another control's window is open, or while the "
                   "evaluator records an alarm an earlier control raised as still firing, failed to inject; a twin "
                   "whose window the log shows open at or after any control's injection failed to inject")
        self.assertTrue(reach.endswith(refused), reach[-320:])
        self.assertNotIn("recorded it, failed to inject", reach)
        counted = ("and each remaining paging route records the page of the alarm drilled for it; a page counts for a "
                   "drilled alarm only where it names the firing it delivers, by the row, the series and the record "
                   "time the evaluator records for that firing, and the evaluator records that firing on a report of "
                   "that alarm's own control; a page that names no firing, or a firing on another control's report, "
                   "counts for no drilled alarm, whenever it arrives; each drilled page's delivery time, a "
                   "structural safety alarm's included, is measured from its own injection against the alarm "
                   "delivery time")
        self.assertIn(counted, expected)
        self.assertNotIn("at or after the injection of that alarm's own control", expected)
        self.assertEqual(drill["prerequisites"][2],
                         "the alarm catalog's routes and the staging evaluator (O-6), with the evaluator's record of "
                         "each firing and that firing's name on the page its route records: " + rd.TBD)
        self.assertEqual(len(drill["prerequisites"]), rd.GAMEDAY_PREREQUISITES["GD-14"])
        self.assertLess(action.index("each control in an observation window of its own"),
                        action.index("and the clean twin of each drilled alarm"))
        self.assertEqual(drill["restoration"]["steps"], "an operator clears each drilled alarm")

    def test_a_committed_return_reads_a_later_checkpoint_as_expected_and_a_batched_resume_takes_two_persons(self):
        compare = self.step("RB-zone-return.md", 2)
        action = compare.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        self.assertIn("compare its owner, active volume and generation with the baseline", action)
        self.assertIn("a checkpoint later than the baseline's is the expected reading", action)
        self.assertNotIn("generation and checkpoint with the baseline", action)
        deviation = compare.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("a record's owner, active volume or generation differs from the baseline", deviation)
        start = self.step("RB-wave.md", 2)
        self.assertIn("TWO-PERSON-REQUIRED when the batch carries a `Resume`",
                      start.partition("**Effect:**")[2].partition("- **Precondition:**")[0])
        halted = start.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("under step 6's precondition, target proof and approval", halted)
        handoff = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", handoff, re.M)
        assert verification is not None
        self.assertIn("released by an approved `Abandon`", verification.group())
        self.assertNotIn("retry's evidence", verification.group())
        self.assertIn("`rebuilding` while a host of the zone has sent no report", self.step("RB-rollback.md", 1))

    def test_a_committed_drain_settles_the_handoffs_that_target_its_host_before_the_edit(self):
        drain = self.step("RB-handoff.md", 5)
        before = drain.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("no unreleased handoff of the deploy gate targets the host", rd.TBD,
                     "sends no handoff for a shard whose record names the host standby"):
            self.assertIn(mark, before)
        after = drain.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        self.assertIn("read the zone's shard records again after the edit", after)

    def test_a_committed_rollback_waits_for_the_actions_that_refuse_it_busy(self):
        before = self.step("RB-rollback.md", 2).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("every unreleased restart of another release and every unreleased handoff reads verified", before)
        self.assertIn("A restart of this release may stand", before)

    def test_a_committed_rollback_reads_every_state_an_accepted_command_leaves_and_routes_a_hold_and_a_halt(self):
        # An accepted rollback reads any installed-wave state in its own tick; `Held` and `Halted` are read on.
        submit = self.step("RB-rollback.md", 2)
        seen = submit.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("it reads `Accepted`", seen)
        self.assertIn("`gate.state` reads one of five states", seen)
        for state in ("`Admitting`:", "`Verifying`:", "`Held` with its reason:", "`Halted` with its reason:",
                      "`Done`:"):
            self.assertIn(state, seen)
        for mark in ("the tick latches again after it takes the command",
                     "at once where no host of the color owns a shard"):
            self.assertIn(mark, seen)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("`Accepted` with `Held` or `Halted`", "[RB-wave](RB-wave.md) step 4 or step 5",
                     "Do not send it again to move the state"):
            self.assertIn(mark, deviation)
        ready = self.step("RB-rollback.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("step 2's command reads `Accepted`", ready)
        self.assertNotIn("admitted", ready)

    def test_a_committed_rollback_proves_what_the_gate_checks_and_names_the_accepted_commands_that_keep_a_halt(self):
        # `Gate::start` returns `Accepted` for two commands before it clears a halt, and it refuses a release or
        # an authorization on more than the target's format set.
        text = " ".join((ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8").split())
        code = text.partition("## What the code does")[2].partition("### Step 1:")[0]
        for mark in ("It clears a latched halt when the gate installs it (`Gate::start`)",
                     "Two rollbacks read `Accepted` and change nothing, a latched halt included",
                     "a repeat of the installed release under the installed authorization",
                     "a rollback of an earlier color of the installed release"):
            self.assertIn(mark, code)
        submit = self.step("RB-rollback.md", 2)
        proof = submit.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("one for every digest a fresh host of the zone reports", "The authorization names this zone",
                     "the release's target digest", "a color of the release's color order",
                     "its `until_us` lies ahead of the gate's clock", "`observed_us` in `status.json`"):
            self.assertIn(mark, proof)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("A rollback clears the halt only when the gate installs it",
                     "A repeat of the installed release under the installed authorization",
                     "a rollback of an earlier color of the installed release, read `Accepted` and change nothing",
                     "Read that halt by [RB-wave](RB-wave.md) step 5 and clear it by step 6"):
            self.assertIn(mark, deviation)
        self.assertNotIn("Only an accepted rollback clears the halt", deviation)

    def test_a_committed_rollback_halts_on_either_direction_and_reads_a_host_with_no_shard_apart_from_done(self):
        # `rollout::compatible` fails in both directions, and `Gate::color_done` reads a host that owns no shard
        # done whatever build it reports.
        compare = self.step("RB-rollback.md", 1)
        missing = compare.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("halts `digest` for a build whose format set the release lacks",
                     "`incompatible` for a build that fails `rollout::compatible` against the target in either "
                     "direction"):
            self.assertIn(mark, missing)
        self.assertNotIn("lacks or cannot read", missing)
        rollback = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", rollback, re.M)
        assert verification is not None
        done = verification.group().partition("; or step 1's")[0]
        for mark in ("a host of the color that owns no shard takes no restart",
                     "reads done whatever build it reports, `Gate::color_done`", "read its digest apart",
                     "one that still reports the newer artifact is not rolled back"):
            self.assertIn(mark, done)

    def test_a_committed_entry_anchors_the_command_function_its_runbook_sends_a_gate_command_through(self):
        # `ZoneLoop::command` refuses a command by itself, so a change of it reaches a rehearsed runbook that names
        # it only where the entry anchors it.
        entries, _ = rd.read_index(LIVE["files"]["runbooks_sha256"])
        senders = [e for e in entries if "`ZoneLoop::command`" in (ROOT / e["file"]).read_text(encoding="utf-8")]
        self.assertIn("RB-rollback", [e["id"] for e in senders])
        function = ("crates/kestrike/src/failover/zone_loop/deploy.rs", "pub fn command")
        self.assertEqual([e["id"] for e in senders
                          if function not in {(a["path"], a["symbol"]) for a in e["actions"]}], [])

    def test_a_committed_rollback_states_the_effect_classes_of_the_wave_steps_it_follows(self):
        # RB-rollback reaches a resume and an abandon through RB-wave; its header and its steps state their classes.
        def effect(name, number):
            return self.step(name, number).partition("**Effect:**")[2].partition("- **Precondition:**")[0].strip()
        strongest = "IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED"
        self.assertEqual(effect("RB-wave.md", 7), strongest)
        self.assertEqual(effect("RB-wave.md", 6), "REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED")
        rollback = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        highest = re.search(r"^\| Highest effect and overlays \| (.*) \|$", rollback, re.M)
        assert highest is not None
        self.assertTrue(highest.group(1).startswith(f"{strongest} (an abandon by RB-wave step 7, which step 2's "
                                                    "`busy` deviation and step 3 reach); "), highest.group(1))
        self.assertIn("TWO-PERSON-REQUIRED for step 2 and for a resume in step 3 (RB-wave step 6)", highest.group(1))
        followed = effect("RB-rollback.md", 3)
        for mark in ("a resume (step 6) is TWO-PERSON-REQUIRED", f"an abandon (step 7) is {strongest}"):
            self.assertIn(mark, followed)
        busy = self.step("RB-rollback.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("by an approved `Abandon` ([RB-wave](RB-wave.md) step 7: IRREVERSIBLE, TWO-PERSON-REQUIRED)",
                      busy)

    def test_a_committed_rollback_names_the_finished_wave_that_neither_holds_nor_halts_on_an_uncompared_host(self):
        # `Gate::advance` reads a color that owns no shard done ahead of the `stale` hold, and `Gate::latch` latches
        # no halt for a finished wave, so the gate's own check never reaches a host step 1 could not compare.
        compare = self.step("RB-rollback.md", 1)
        missing = compare.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        promise, _, exception = missing.partition("so no restart is admitted on the missing comparison. ")
        self.assertIn("holds the wave `stale`", promise)
        exception = exception.partition("A family fails in")[0]
        for mark in ("Where no host of the color owns a shard the gate gives no `stale` hold",
                     "the wave reads `Done` ahead of it (`Gate::advance`)",
                     "that color is also the last of the release's color order the gate gives no halt either",
                     "it latches none for a finished wave with no unreleased action (`Gate::latch`)",
                     "halts nothing", "has compared nothing for the host with no fresh report",
                     "wait for that host's fresh report and compare its set by this step before the controller "
                     "moves a host of the color outside the gate"):
            self.assertIn(mark, exception)
        seen = self.step("RB-rollback.md", 2).partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("(`Gate::color_done`), there ahead of the `stale` hold (step 1's deviation)", seen)

    def test_a_committed_rollback_proves_the_authorization_past_the_actuation_clock_of_the_tick_that_takes_it(self):
        # `Gate::start` compares `until_us` with the `now_us` of the tick's `ZoneLoop::actuate`, which lies up to one
        # tick period past the tick's start that `observed_us` prints, and a queued command waits for a deploy phase.
        submit = self.step("RB-rollback.md", 2)
        proof = submit.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        clock = proof.partition("its `until_us` lies ahead of the gate's clock")[2]
        for mark in ("That clock is the loop's at the tick's actuation (`ZoneLoop::actuate` in "
                     "`failover/zone_loop/actuate.rs`, which runs the deploy phase)",
                     "at or after the tick's start, which `observed_us` in `status.json` prints",
                     "less than one tick period (`tick_us`) past it",
                     "A queued command waits for the first tick whose actuation reads the zone view",
                     "an `until_us` that only passes the newest `observed_us` proves nothing",
                     "ahead of that `observed_us` by every tick the command can wait and one tick period more",
                     "A shorter margin can read `Refused` with `authorization`"):
            self.assertIn(mark, clock)
        self.assertNotIn("reads at each tick's start", proof)
        entries, _ = rd.read_index(LIVE["files"]["runbooks_sha256"])
        anchored = {(a["path"], a["symbol"]) for e in entries if e["id"] == "RB-rollback" for a in e["actions"]}
        self.assertIn(("crates/kestrike/src/failover/zone_loop/actuate.rs", "pub fn actuate"), anchored)

    def test_a_committed_rollback_says_a_refusal_stops_no_wave_in_flight_and_routes_its_stop(self):
        # `Gate::start` changes no gate state on a refusal and `Gate::tick` runs `Gate::advance` behind it, so a wave
        # installed before a refused rollback can admit its next restart in the refusal's own tick.
        stop = "[RB-emergency-stop](RB-emergency-stop.md)"
        text = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        code = " ".join(text.partition("## What the code does")[2].partition("### Step 1:")[0].split())
        for mark in ("is refused before any restart toward it is admitted",
                     "a latched halt stays latched and an installed wave stays installed",
                     "A refusal stops nothing: the tick that refuses the command still runs the wave installed "
                     "before it (`Gate::tick`)",
                     "while that wave is unfinished, not halted and not held, the tick can admit its next restart",
                     f"The gate's commands carry no halt; a wave that must not go on is stopped by {stop}"):
            self.assertIn(mark, code)
        submit = self.step("RB-rollback.md", 2)
        seen = submit.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("reads `Refused` with `digest` or `incompatible` and the rollback admits nothing", seen)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        refused = deviation.partition("`Refused` with `digest` or `incompatible`: **the procedure ends**. ")[2]
        refused = refused.partition("`Refused` with `busy`")[0]
        for mark in ("The rollback restarts no host; do not restart hosts by hand",
                     "No refusal of this step stops a wave that was installed before the command",
                     "that wave goes on and can admit its next restart in the tick of the refusal (`Gate::tick`)",
                     f"Stop it by {stop} where it must not go on",
                     "otherwise follow it by [RB-wave](RB-wave.md)"):
            self.assertIn(mark, refused)
        self.assertNotIn("No host restarts;", deviation)
        fails = self.step("RB-rollback.md", 1).partition("A family fails in either direction:")[2]
        self.assertIn(f"A wave in flight goes on past that end: stop it by {stop} where it must not go on",
                      fails.partition("The one exception is")[0])
        rows = {}
        for row in ("Outcome", "Verification"):
            match = re.search(rf"^\| {row} \|.*$", text, re.M)
            assert match is not None, row
            rows[row] = match.group()
        self.assertIn("the procedure ends before the rollback restarts any host", rows["Outcome"])
        self.assertIn(f"a wave already in flight goes on unless {stop} stops it", rows["Outcome"])
        self.assertIn("no host restarted toward the earlier artifact (a wave in flight before the command keeps "
                      "admitting its own restarts)", rows["Verification"])
        rehearsal = " ".join(text.partition("## Rehearsal (game day GD-13)")[2].split())
        self.assertIn("the refused command admits nothing, no host restarts toward that artifact, and the gate's "
                      "state, a latched halt and an installed wave included, stays as it was", rehearsal)

    def test_a_committed_rollback_binds_the_release_id_in_its_target_proof_and_its_authorization_refusal(self):
        # `Gate::start` refuses `authorization` for a release id the gate holds toward another digest or under
        # another descriptor, so a release that changed is sent under a new id.
        submit = self.step("RB-rollback.md", 2)
        proof = submit.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        bound = proof.partition("(step 1's list). ")[2].partition("The authorization names this zone")[0]
        for mark in ("The release id is bound to no other target or descriptor",
                     "the gate holds no restart of that id toward another digest",
                     "the installed release carries that id only where it equals this release in every field "
                     "(`Gate::start`)",
                     "a release that changed in a field, its target, configuration, policy, color order or "
                     "format list, takes a new release id",
                     "A new release id carries no evidence of the old one (`Gate::verified` reads evidence by "
                     "release id): send it for the first color of its color order",
                     "Sent for a later color it reads `Refused` with `order` while a host of an earlier color owns "
                     "a shard",
                     "its wave restarts again each host that owns a shard, the hosts the old id already moved "
                     "included"):
            self.assertIn(mark, bound)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        named = deviation.partition("`Refused` with `authorization`, `rebuilding`, `store` or `order`:")[2]
        for mark in ("`authorization` also reads for a release id bound to another target or descriptor",
                     "the authorization itself can be in order", "send the changed release under a new release id",
                     "for the first color of its color order, since the new id carries no evidence of the old one",
                     "`order` reads where a color ahead of the command's in the release's color order is not done "
                     "under this release id (`Gate::start`): send the release for that color first"):
            self.assertIn(mark, named.partition("A rollback clears the halt only when the gate installs it")[0])
        start = self.step("RB-wave.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("or the release id is bound to another target or descriptor", start)

    def test_a_committed_wave_and_the_gates_docs_end_a_halt_by_a_rollback_the_gate_installs(self):
        # `Gate::start` returns `Accepted` twice ahead of the line that clears a halt, so RB-wave, which RB-rollback
        # step 2 sends the operator to for that halt, and the gate's own docs name the install and not the decision.
        wave = (ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8")
        code = " ".join(wave.partition("## What the code does")[2].partition("### Step 1:")[0].split())
        for mark in ("`Halted` latches until `Resume` or a `Rollback` the gate installs (`Gate::start`",
                     "a repeat of the installed release under its authorization, and a rollback of an earlier color "
                     "of it, read `Accepted` and keep the halt)"):
            self.assertIn(mark, code)
        gate_rs = (ROOT / "crates/kestrike/src/failover/rollout/gate.rs").read_text(encoding="utf-8")
        docs = " ".join(line.strip().removeprefix("///").strip() for line in gate_rs.splitlines()
                        if line.strip().startswith("///"))
        for mark in ("the state stays until `Resume` or a `Rollback` the gate installs",
                     "Once the gate installs it, it also clears a latched halt"):
            self.assertIn(mark, docs)
        for text in (code, docs):
            self.assertNotIn("an admitted `Rollback`", text)
        catalog = json.loads((ROOT / "verification/obligations.json").read_text(encoding="utf-8"))
        halts = [row["invariant"] for row in catalog["records"]
                 if row["id"] == "deploy-gate-admission-grading-and-halts"]
        self.assertEqual(len(halts), 1)
        self.assertIn("each halt input latches until a Resume that finds it cleared or a Rollback the gate installs;",
                      halts[0])
        deviation = self.step("RB-rollback.md", 2).partition("**Deviation:**")[2]
        self.assertIn("Read that halt by [RB-wave](RB-wave.md) step 5 and clear it by step 6", deviation)

    def test_a_committed_runbook_orders_a_batch_splits_own_entry_and_guards_a_hosts_rollback(self):
        start = self.step("RB-wave.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("the `Resume` first and the `Start` after it", start)
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("`OwnEntry` with a retained `Ended` entry", "format-2 detach or force-detach",
                     "escalate to `{escalation_owner}`"):
            self.assertIn(mark, choose)
        add = self.step("RB-host-replacement.md", 3).partition("**Rollback or roll-forward:**")[2].partition(
            "- **Evidence:**")[0]
        for mark in ("set it `draining` (step 1)", "step 2", "retire it by step 4", "enrollment can give it a role"):
            self.assertIn(mark, add)
        self.assertNotIn("`status.json`", add)
        self.assertNotIn("only while", add)
        added = self.step("RB-host-replacement.md", 3).partition("**Effect:**")[2].partition("- **Precondition:**")[0]
        self.assertIn("IRREVERSIBLE", added)

    def test_a_committed_retirement_declares_the_access_of_its_host_stop_and_reads_the_stop_back(self):
        text = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", text, re.M)
        assert access is not None
        for mark in ("`{instance_control}`", "`{ec2_read_role}`", rd.TBD):
            self.assertIn(mark, access.group())
        action = self.step("RB-host-replacement.md", 4).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("aws ec2 describe-instance-status --profile {ec2_read_profile}", "--include-all-instances",
                     "HibernationOptions.Configured", "a hibernated instance keeps its processes"):
            self.assertIn(mark, action)

    def test_a_committed_host_change_proves_room_in_both_flows_and_stops_its_host_reversibly(self):
        text = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", text, re.M)
        assert access is not None
        self.assertIn("the handoff command's access", access.group())
        retire = self.step("RB-host-replacement.md", 4)
        before = retire.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("In both cases", "the replacement among them", "keeps the retirement blocked"):
            self.assertIn(mark, before)
        self.assertIn("a stop that a start undoes",
                      retire.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])
        lost = retire.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("reads terminated", "[RB-blocker](RB-blocker.md)"):
            self.assertIn(mark, lost)
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        row = re.search(r"^\| Required access \|.*$", slots, re.M)
        assert row is not None
        for mark in ("`{directory_file}`", "`{instance_control}`", rd.TBD):
            self.assertIn(mark, row.group())
        self.assertIn("`{directory_file}`",
                      self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
                          "- **Action:**")[0])
        drain = self.step("RB-handoff.md", 5).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("handoff command the controller sent has its decision read", drain)

    def test_a_committed_return_asks_for_its_shard_baseline_and_a_stop_settles_the_queue_before_its_list(self):
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        entry = re.search(r"^\| Entry conditions \|.*$", text, re.M)
        assert entry is not None
        for mark in ("`{zone_baseline}`", "`{origin_baseline}`", rd.TBD):
            self.assertIn(mark, entry.group())
        abandon = self.step("RB-emergency-stop.md", 2)
        before = abandon.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("command the controller sent before its stop has its decision read",
                     "`ZoneLoop::command`"):
            self.assertIn(mark, before)
        self.assertIn("read the list again", abandon.partition("**Retry or reconcile:**")[2])

    def test_a_committed_handoff_names_what_releases_a_moved_shards_action_and_waits_for_it_in_a_drain(self):
        text = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verification is not None
        released = ("a report of the former owner showed the exit `withdrawn`, `waiting` or `exited`",
                    "a new standby is enrolled")
        verify = self.step("RB-handoff.md", 4)
        for mark in released:
            self.assertIn(mark, verification.group())
            self.assertIn(mark, verify)
        ready = verify.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("never verifies", ready)
        self.assertNotIn("grades the handoff from the record and the target's report", ready)
        busy = self.step("RB-handoff.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("`Refused` with `busy`", busy)
        for name, number in (("RB-handoff.md", 5), ("RB-host-replacement.md", 2)):
            action = self.step(name, number).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
            self.assertIn("wait for the moved shard's new standby", action, name)

    def test_a_committed_host_change_charges_each_role_names_its_dispatch_hold_and_proves_a_volumes_origin(self):
        retire = self.capacity()
        self.assertIn("each role this list gives a host is one more attach charged against that gauge", retire)
        for mark in ("is not the shard's owner", "another partition and another color than the owner",
                     "holds no device-failure hold", "`Closed::of`", "`LiveCap`", "`KeyTaken`",
                     "closes every candidate keeps the retirement blocked", "a live verdict",
                     "aws ec2 describe-instance-status --profile {ec2_read_profile}", "`verdicts`",
                     "status checks pass"):
            self.assertIn(mark, retire)
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", census, re.M)
        assert outcome is not None
        for mark in ("that needs only a standby keeps serving", "a fresh need", "has no serving owner until"):
            self.assertIn(mark, outcome.group())
        drain = self.step("RB-handoff.md", 5)
        again = drain.partition("**Retry or reconcile:**")[2].partition("- **Rollback or roll-forward:**")[0]
        for mark in ("names the host owner or standby", "takes the shard over", "read the zone's shard records again",
                     "keeps a draining host's standby roles while the host reports and holds its attach",
                     "Only its retirement", "ends when no shard record names the host owner"):
            self.assertIn(mark, again)
        self.assertNotIn("Until the loop enrolls another standby", again)
        held = drain.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("while the host reads `draining`", held)
        hold = "The controller's hold that keeps such handoffs unsent"
        for name, number in (("RB-handoff.md", 5), ("RB-host-replacement.md", 4)):
            before = self.step(name, number).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
            self.assertIn(hold, before, name)
            self.assertIn(rd.TBD, before.partition(hold)[2][:160], name)
        delete = self.step("RB-orphan-cleanup.md", 5)
        proof = delete.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("the provider's audit record of the volume's `CreateVolume`", "the reconciler's principal",
                     "A matching tag and the store's silence do not show who created a volume", rd.TBD):
            self.assertIn(mark, proof)

    def test_a_committed_return_compares_before_each_batch_and_a_cap_restart_asks_for_an_idle_gate(self):
        start = self.step("RB-zone-return.md", 3)
        before = start.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("repeated right before each batch", before)
        back = start.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        for mark in ("keep a verified batch running", "takes the shard over"):
            self.assertIn(mark, back)
        self.assertNotIn("stop the batch's hosts; their records keep naming them", back)
        retire = self.capacity()
        for mark in ("`MIN_ERA`", "omits the host's instance"):
            self.assertIn(mark, retire)
        for mark in ("`Zone::choose`", "in the planner's order", "the planner's stuck set", "`Census::pending`",
                     "`complete`", "read from `{config}`"):
            self.assertIn(mark, retire)
        self.assertEqual(re.findall(r" (\d)\. ", retire), list("123456789"))
        change = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", change, re.M)
        assert access is not None
        self.assertIn("`{config}`", access.group())
        step = self.step("RB-host-replacement.md", 4)
        self.assertIn("(#the-capacity-proof-of-step-4)",
                      step.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        refused = step.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("The directory edit is refused", "start the old host's processes again"):
            self.assertIn(mark, refused)
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("no wave is installed", "has its decision read", "discards the loop's command queue"):
            self.assertIn(mark, raised)

    def test_a_committed_return_orders_a_batch_and_a_rejected_spare_waits_for_its_receipt(self):
        start = self.step("RB-zone-return.md", 3).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("Within a batch", "start a shard's owner first", "holds a live attach of that shard's volume"):
            self.assertIn(mark, start)
        capacity = self.capacity()
        for mark in ("Read the list again right before the edit", "nothing on this tree holds that capacity"):
            self.assertIn(mark, capacity)
        prove = self.step("RB-orphan-cleanup.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("a replacement spare the loop rejected", "`Reconciler::abandon`", rd.TBD,
                     "escalate to `{escalation_owner}`"):
            self.assertIn(mark, prove)
        wave = (ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", wave, re.M)
        assert access is not None
        for mark in ("each command's decision", "the gate's unreleased actions", rd.TBD):
            self.assertIn(mark, access.group())

    def test_a_committed_return_admits_a_takeover_by_an_earlier_host_and_a_stop_names_its_close_access(self):
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", text, re.M)
        assert outcome is not None
        self.assertIn("took the shard over while its owner was still down", outcome.group())
        start = self.step("RB-zone-return.md", 3)
        before = start.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("active volume or generation differs from the baseline stops the return",
                     "is a takeover by a host that returned earlier"):
            self.assertIn(mark, before)
        action = start.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("have no such order", "start them together in one act"):
            self.assertIn(mark, action)
        verify = self.step("RB-zone-return.md", 4).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        self.assertIn("`takeover`", verify)
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", stop, re.M)
        assert access is not None
        for mark in ("closes a zone and color to writable traffic", rd.TBD):
            self.assertIn(mark, access.group())

    def test_a_committed_cleanup_scopes_an_untagged_volume_and_a_paired_ended_entry_goes_to_the_registrant(self):
        cleanup = (ROOT / rd.RUNBOOKS / "RB-orphan-cleanup.md").read_text(encoding="utf-8")
        scope = re.search(r"^\| Applies to / excludes \|.*$", cleanup, re.M)
        assert scope is not None
        self.assertIn("an untagged volume that no volume record holds", scope.group().partition("Excludes")[2])
        listed = self.step("RB-orphan-cleanup.md", 1).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("is outside this runbook's scope", "Record its id", "escalate to `{escalation_owner}`"):
            self.assertIn(mark, listed)
        self.assertNotIn("is no cache volume of this system", listed)
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("whose pair the record still holds", "comes first", "an `Ended` entry with no pair", "[stall 3]"):
            self.assertIn(mark, choose)
        self.assertLess(choose.find("[stall 3]"), choose.find("[stall 2]"))
        rollback = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", rollback, re.M)
        assert access is not None
        for mark in ("prints a build's declared format set", rd.TBD):
            self.assertIn(mark, access.group())

    def test_a_committed_slot_runbook_reads_its_bounds_from_the_configuration_and_keeps_an_old_pair_stalled(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", slots, re.M)
        assert access is not None
        self.assertIn("`{config}`", access.group())
        code = " ".join(slots.partition("## What the code does")[2].partition("### Step 1")[0].split())
        for mark in ("are the defaults", "read the zone's values from `{config}`", "`owner.registrant_max`",
                     "`detach_settle_us`", "`attach_stuck_us`", "has no default",
                     "only a value below 8 lowers it"):
            self.assertIn(mark, code)
        self.assertNotIn("`owner.registrant_max` (8)", code)
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("the old pair is still the stall", "by the old entry's key"):
            self.assertIn(mark, find)
        self.assertNotIn("under a new entry: no stall", find)
        capacity = self.capacity()
        for mark in ("each pending replacement whose created volume's first attach event names it",
                     "one for each census entry that names it"):
            self.assertIn(mark, capacity)

    def test_a_committed_slot_runbook_stops_no_registration_whose_pair_pins_no_ended_entry(self):
        # The owner drops only the pairs of ended entries, so a stop for any other pair frees nothing, and a stop
        # on a host that the records name in a role can move the shards it owns.
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        live, shed = find.partition("The volume record lists no pair")[::2]
        self.assertTrue(shed)
        for mark in ("That pair pins no `Ended` entry", "Keep step K2 unrun", "escalate to `{escalation_owner}`"):
            with self.subTest("the live attach keeps step K2 unrun", mark=mark):
                self.assertIn(mark, live)
        with self.subTest("no case goes on to step K2"):
            self.assertNotIn("Go on to step K2", find)
        stop = self.step("RB-attach-slots.md", "K2")
        with self.subTest("the stop asks for an ended entry"):
            self.assertIn("the pair pins an `Ended` entry", stop.partition("**Precondition:**")[2].partition(
                "- **Target proof:**")[0])
        proof = stop.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("shard-record read issued right before the stop",
                     "or owner of any shard, is not stopped under this step"):
            with self.subTest("the stop proves the host's roles", mark=mark):
                self.assertIn(mark, proof)

    def test_a_committed_slot_runbook_proves_the_stop_of_step_k2_by_every_shard_record_of_the_table(self):
        # A shard record names its owner only once it is read, so the proof that the host owns no shard lists the
        # records from the table itself, and a list that is cut short proves nothing. The scan is the one of
        # RB-orphan-cleanup step 2, so each of that step's signs of a cut list counts here: either marker in the
        # output, and an option added to the command, which can read a part of the table and mark nothing.
        proof = self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
            "- **Action:**")[0]
        for mark in ("of every shard record of the store table",
                     "RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records",
                     "and not from the directory file or from `status.json`",
                     "then filter the records for the host",
                     "no record of the table names the host owner",
                     "Run the scan as that step writes it and add no option to it",
                     "A scan that fails, that ran with an option added, or whose output is cut short",
                     "(it carries `NextToken` or `LastEvaluatedKey`)",
                     "proves no role absent: the host is not stopped"):
            with self.subTest(mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("the read presupposes no list of the host's shards"):
            self.assertNotIn("of every shard whose record names the host owner", proof)

    def test_a_committed_slot_runbook_binds_the_stop_of_step_k2_to_no_run_by_a_host_report(self):
        # A host report's entry holds neither the process id nor the incarnation of the run that produced it, so
        # the read that binds the stop to one run is blocked, and the step stays unrun until it exists.
        proof = self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
            "- **Action:**")[0]
        run = proof.partition("A shard-record read issued right before the stop")[0]
        for mark in (f"the volume's newest incarnation and its process id: `{rd.TBD}`",
                     "(`VolumeEntry` in `failover/report.rs`)", "(`Status` in `host/link.rs`)",
                     "keep this step unrun"):
            with self.subTest(mark=mark):
                self.assertIn(mark, run)
        with self.subTest("no host report shows the run that registers"):
            self.assertNotIn("still shows the same incarnation registering", proof)

    def test_a_committed_slot_runbook_ties_a_refused_attach_to_no_single_row_in_phase_recorded(self):
        # The refusal count drops the request's target, and a shard reads phase `Recorded` before any attach
        # request and while a listing is unavailable, so every such row is a candidate and none is the refusal.
        failed = self.step("RB-attach-slots.md", 1).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("The phase is no mark of a refusal", "before the loop has sent an attach request",
                     "(`Zone::enroll` in `failover/zone_loop/plan.rs`)", "Collect every such row of the zone",
                     "attribute the refusal to no one of them", "with every candidate"):
            with self.subTest(mark=mark):
                self.assertIn(mark, failed)
        with self.subTest("no single row stands for the refused request"):
            self.assertNotIn("the step's one observation of a request that did not land", failed)

    def test_a_committed_slot_runbook_sends_an_ended_pair_at_the_entry_cap_to_the_owners_recovery(self):
        # The owner's drop asks for an ended pair and a serving owner and for no bound, so an ended entry that
        # keeps its pair below the pair cap leaves by the owner's recovery, and the entry cap alone escalates
        # only where no such pair is recorded.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        reclaim, none = choose.partition("- `KeyTaken`, or `EntryCap`")[::2]
        reclaim = reclaim.rpartition("- `EntryCap` with no gone entry the record can shed, where")[2]
        for mark in ("an `Ended` entry whose pair is still recorded", "whether or not its pairs reach the pair cap",
                     "(`VolumeRecord::dropped` in `failover/records.rs`)",
                     "[step P1](#step-p1-recover-the-owner)"):
            with self.subTest("the ended pair goes to the owner's recovery", mark=mark):
                self.assertIn(mark, reclaim)
        for mark in ("and no `Ended` entry whose pair is still recorded",
                     "no operator act frees it on this tree"):
            with self.subTest("the entry cap alone escalates", mark=mark):
                self.assertIn(mark, none.partition("- `LiveCap`")[0])
        with self.subTest("step P1 takes the branch"):
            self.assertIn("or the `EntryCap` branch of step 2", self.step("RB-attach-slots.md", "P1").partition(
                "**Precondition:**")[2].partition("- **Target proof:**")[0])

    def test_a_committed_slot_runbook_verifies_on_the_named_volume_record_ahead_of_the_zone_counts(self):
        # The status sums the attach fields over every active volume of the zone and counts every refusal of
        # the loop, so another volume can hide or mimic the target's change: the record is the check.
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        match = re.search(r"^\| Verification \| (.*) \|$", slots, re.M)
        assert match is not None
        row = match.group(1)
        for mark in ("on the named volume's record first", "sum over every active volume of the zone",
                     "supporting evidence only",
                     "Stall 1 and stall 3: the volume record no longer holds the ended pair",
                     "Stall 2: the record's entry reads `Gone`",
                     "or the record no longer holds it and holds a later attach entry",
                     "sheds the gone entry in the same write (`standby_successor` in `failover/reconcile.rs`)",
                     f"`attach-failed`: no completed check until a read binds the refused request's target (`{rd.TBD}`",
                     "A candidate row of step 1 that leaves phase `Recorded` supports the recovery",
                     "a row that stays in it is no deviation"):
            with self.subTest(mark=mark):
                self.assertIn(mark, row)
        for count in ("`zones.attaches.ended_paired`", "`zones.attaches.ended_unpaired`", "`zones.attaches.gone`",
                      "`zones.events.attaches.failed`"):
            with self.subTest("each zone count stands behind the record's read", count=count):
                self.assertIn(count, row.partition("supporting evidence only")[2])
        with self.subTest("no refusal's recovery waits for every candidate row"):
            self.assertNotIn("every candidate row of step 1 leaves phase `Recorded`", row)

    def test_a_committed_slot_runbook_lets_a_live_attach_enroll_below_a_full_set_of_recorded_pairs(self):
        # A new attach counts the live attaches that await enrollment toward the pair cap; a live attach is
        # refused only at a full set of recorded pairs, so below it that attach still enrolls and can take over.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        first = choose.partition("[stall 1](#stall-1-the-pair-cap-is-reached)")[2].partition(
            "- `EntryCap` with an `Ended` entry with no pair")[0]
        for mark in ("Where the recorded pairs alone stay below the cap",
                     "only at a full set of recorded pairs", "`VolumeRecord::enroll` refuses `Full` only there",
                     "Let them enroll before step P1 judges that no host has an enrolled pair",
                     "unless a recorded pair holds its own entry's key",
                     "`VolumeRecord::enroll` refuses it `Shared`", "its host counts as not enrolled"):
            with self.subTest("the stall", mark=mark):
                self.assertIn(mark, first)
        recover = self.step("RB-attach-slots.md", "P1").partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("where the recorded pairs alone reach the pair cap",
                     "Below that it can still enroll", "(`enroll_standby` in `failover/reconcile.rs`)",
                     "unless a recorded pair holds its entry's key (`KeyTaken`)",
                     "wait for it before judging that no host's pair is enrolled"):
            with self.subTest("the recovery", mark=mark):
                self.assertIn(mark, recover)

    def test_a_committed_slot_runbook_names_no_host_by_the_label_of_the_registrants_alone(self):
        # `entries.registrants` is one label for the whole Report and names neither the registering pair nor
        # its host, so every recorded pair that pins no live attach is a candidate until a read binds the key.
        find = self.step("RB-attach-slots.md", "K1")
        action = find.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("list every recorded pair of the volume record that pins no live attach",
                     "these pairs are the candidates", "it names neither the registering pair nor its host",
                     "(`Registrants` in `failover/report.rs`)",
                     "with one candidate it does not show that the candidate is the registrant",
                     f"The read that binds the registering key to one candidate: `{rd.TBD}`"):
            with self.subTest("the candidates", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("no single pair is taken for the registrant"):
            self.assertNotIn("take the host from the volume record's recorded pair that pins no live attach", action)
        invariant = find.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        with self.subTest("the step names a host only by the binding read"):
            self.assertIn("Until that read exists, this step names no host and step K2 stays unrun", invariant)
        before = self.step("RB-attach-slots.md", "K2").partition("**Precondition:**")[2].partition(
            "- **Target proof:**")[0]
        with self.subTest("the stop asks for the bound host"):
            self.assertIn("by the read that binds the registering key to its pair", before)

    def test_a_committed_slot_runbook_routes_an_unrecorded_ended_key_whose_entry_the_record_retains(self):
        # A late Register under the key of a pair the owner has dropped reads `ended-registrant` while the
        # record still retains the entry: no pair is left to drop, the owner's Preempt removes the
        # registration, and step K2, which asks for a recorded pair, stays unrun.
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        unrecorded = find.partition("The volume record lists no pair")[2]
        for mark in ("The owner has dropped the pair, or the record has shed the entry",
                     "still retains the ended or gone entry of the key's number",
                     "that entry names the host", "no pair is left to drop",
                     "(`EndedPreempt` in `storage/device/reservation.rs`,", rd.TBD,
                     "keep step K2 unrun, which asks for a recorded pair",
                     "escalate to `{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, unrecorded)
        with self.subTest("the branch does not wait for a shed entry"):
            self.assertNotIn("and the record retains no entry of its number", find)

    def test_a_committed_ownership_guide_gives_the_owners_drop_to_the_pairs_of_ended_entries_alone(self):
        # The owner drops only a pair whose entry reads `Ended`, so the guide that names the label's producers
        # promises no drop for a pair of a detach-marked attach, and sends it to step K1 of the slot runbook.
        guide = (ROOT / rd.RUNBOOKS / "RB-route-ownership.md").read_text(encoding="utf-8")
        listed = " ".join(guide.partition("- **Listed:**")[2].partition("- **Not listed:**")[0].split())
        self.assertTrue(listed)
        for mark in ("drops it only where its entry reads `Ended`",
                     "(`VolumeRecord::ended_pairs` and `VolumeRecord::dropped` in `failover/records.rs`)",
                     "stays recorded, and no owner drop frees it",
                     "[RB-attach-slots step K1](RB-attach-slots.md#step-k1-find-the-registering-host)"):
            with self.subTest(mark=mark):
                self.assertIn(mark, listed)
        with self.subTest("no drop is promised for every listed pair"):
            self.assertNotIn("The owner past its fencing boundary drops it once a Report shows its key absent.",
                             listed)

    def test_a_committed_slot_runbook_names_warm_up_among_the_holds_that_keep_the_loop_from_an_end(self):
        # A plan under warm-up holds no step, so neither end of a live attach runs while `holds.warm_up` reads
        # true, beside the two holds that withhold the crowded end alone.
        choose = self.step("RB-attach-slots.md", 2).partition("- `LiveCap`:")[2].partition(
            "- none of them is:")[0]
        for mark in ("only while `holds.operator` and `holds.zone_host` read false",
                     "Neither end runs while `holds.warm_up` reads true",
                     "a plan under warm-up holds no step (`plan` in `failover/zone_loop/plan.rs`)"):
            with self.subTest(mark=mark):
                self.assertIn(mark, choose)

    def test_a_committed_slot_runbook_gives_the_three_causes_of_an_unhealthy_bit_after_the_stop(self):
        # HOST-HEALTH turns the bit false for a hold, for a silence past the grace and for a process with no
        # status; the stop produces the second, and the bit does not say which one stands.
        after = self.step("RB-attach-slots.md", "K2").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("Three conditions give it", "(HOST-HEALTH in `host/agent.rs`)", "reports a hold",
                     "is silent past the restart grace after a status other than parked or closing",
                     "holds no status of it for longer than the grace",
                     "The stop of this step produces the second, and the bit does not say which of the three stands",
                     "escalate to `{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, after)

    def test_a_committed_slot_runbook_gives_no_wait_for_a_drop_that_no_process_runs(self):
        # Steps P1 and K2 tell the operator not to wait `{recovery_wait}` for a drop behind the gate, so the
        # Timeout of each gives that wait only for the time after the gate opens.
        for number in ("P1", "K2"):
            step = self.step("RB-attach-slots.md", number)
            timeout = step.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
            with self.subTest("the invariant tells the operator not to wait", step=number):
                self.assertIn("do not wait `{recovery_wait}`", step.partition("**Expected invariant:**")[2].partition(
                    "- **Timeout:**")[0])
            for mark in ("`{recovery_wait}` once the gate opens", "On this tree no wait applies"):
                with self.subTest(step=number, mark=mark):
                    self.assertIn(mark, timeout)

    def test_a_committed_slot_runbook_routes_a_full_pair_set_under_a_serving_owner_that_reads_no_ended_registrant(self):
        # With a serving owner and no registrant under an ended key the drop is the owner's own next step, so
        # the record matches a bullet of its own and does not fall to the step's Deviation.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        serving = choose.partition("- the same pair count with ended pairs recorded, while the owner serves")[2].partition(
            "- `EntryCap` with an `Ended` entry with no pair")[0]
        self.assertTrue(serving)
        for mark in ("does not read `ended-registrant`", "the drop is the owner's own next step",
                     "(`Volume::owner_reclaim` in `storage/volume/authority.rs`)",
                     "step P1 has no owner to recover", rd.TBD, "escalate to `{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, serving)

    def test_a_committed_slot_runbook_splits_the_entry_cap_branch_by_the_owners_state(self):
        # Step P1 recovers an owner that does not serve. An owner that serves and reads no `ended-registrant`
        # drops the pair by its own step, so the branch sends only the first case to step P1.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        branch = choose.rpartition("- `EntryCap` with no gone entry the record can shed, where")[2].partition(
            "- `KeyTaken`, or `EntryCap`")[0]
        absent, serving = branch.partition("Where the owner serves past it")[::2]
        self.assertTrue(serving)
        for mark in ("Where the owner does not serve past its fencing boundary",
                     "[step P1](#step-p1-recover-the-owner)"):
            with self.subTest("an owner that does not serve", mark=mark):
                self.assertIn(mark, absent)
        for mark in ("does not read `ended-registrant`", "step P1 has no owner to recover",
                     "the drop is the owner's own next step", rd.TBD, "escalate to `{escalation_owner}`"):
            with self.subTest("an owner that serves", mark=mark):
                self.assertIn(mark, serving)
        with self.subTest("step P1 takes the branch only for an owner that does not serve"):
            self.assertIn("in each case while the owner does not serve past its fencing boundary",
                          self.step("RB-attach-slots.md", "P1").partition("**Precondition:**")[2].partition(
                              "- **Target proof:**")[0])

    def test_a_committed_slot_runbook_covers_a_retained_attach_under_an_unrecorded_ended_key(self):
        # A format-2 attach that a later detach or force-detach marks is no live attach, so its key is spent
        # and an unrecorded registrant under it reads ended while the record retains the attach entry.
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        unrecorded = find.partition("The volume record lists no pair")[2]
        for mark in ("or the pair was never recorded",
                     "or the attach entry of that number that a later format-2 detach or force-detach marks",
                     "(`VolumeRecord::spent_key` in `failover/records.rs`)",
                     "its ended and gone entries that hold no pair and its detach-marked attach entries"):
            with self.subTest(mark=mark):
                self.assertIn(mark, unrecorded)

    def test_a_committed_slot_runbook_states_that_the_scan_of_step_k2_is_no_snapshot_of_the_table(self):
        # Each record is current when it is read and no later, so the proof narrows the owner case and does not
        # exclude it; the step's class and its second person stand for what the proof leaves open.
        proof = self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
            "- **Action:**")[0]
        limit = proof.partition("These reads do not rule that case out")[2]
        for mark in ("Nor is the scan a snapshot of the table",
                     "a record read early can name the host owner by the time of the stop",
                     "a shard record written behind the scan's page is not in its output",
                     "No step of this runbook holds the host's roles fixed from the scan to the stop",
                     "Treat every stop of this step as one that can reach it",
                     "that is why the step carries the class of an owner-process stop and asks for `{approver}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, limit)

    def test_a_committed_slot_runbook_rolls_the_stop_of_step_k2_back_only_where_no_takeover_committed(self):
        # A next incarnation reads its role from the records, so after a committed takeover a restart returns
        # nothing of the earlier role: the restart is a rollback only where no takeover committed.
        back = self.step("RB-attach-slots.md", "K2").partition("**Rollback or roll-forward:**")[2].partition(
            "- **Evidence:**")[0]
        for mark in ("where no takeover committed, start the process again",
                     "takes the role the records give it (`role` in `host/recover.rs`)",
                     "that role is `Unnamed`, whose wait issues no Register",
                     "or for a retired volume `Retired`, which ends the incarnation with `Exit::Retired` and parks"
                     " the process",
                     "it holds no device and issues only role reads"
                     " (`Exit::parks` in `host/exit.rs`, `wait` in `host/serve.rs`)",
                     "Neither registers, so the restart brings back no registration under the ended key",
                     "a restart returns nothing of it", "No step returns a committed takeover",
                     "[RB-blocker](RB-blocker.md#step-v2-stop-the-stale-process)",
                     "is the one path then"):
            with self.subTest(mark=mark):
                self.assertIn(mark, back)
        with self.subTest("no restart is promised to return the registration after a takeover"):
            self.assertNotIn("start the process again, which returns its registration.", back)
        with self.subTest("no restart is promised to register again"):
            self.assertNotIn("registers under it again", back)
        with self.subTest("a retired role is not said to end the process"):
            self.assertNotIn("ends the process with `Exit::Retired`", back)

    def test_a_committed_slot_runbook_routes_an_ended_pair_that_no_host_registers_under_out_of_own_entry(self):
        # A retained `Ended` entry of the judged host reads `OwnEntry` ahead of both caps. With its pair still
        # recorded and no registrant under its key the owner's drop frees it, so the record has a bullet that
        # splits by the owner's state and does not fall to the step's Deviation.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        own = choose.partition("- `OwnEntry` with a retained `Ended` entry of that host whose pair is still recorded")[2].partition(
            "- `OwnEntry` where the record holds no `Ended` entry")[0]
        self.assertTrue(own)
        absent, serving = own.partition("Where the owner serves past it")[::2]
        self.assertTrue(serving)
        for mark in ("while no host registers under its key", "at any pair count and entry count",
                     "Where the owner does not serve past its fencing boundary",
                     "[step P1](#step-p1-recover-the-owner)"):
            with self.subTest("an owner that does not serve", mark=mark):
                self.assertIn(mark, absent)
        for mark in ("the drop is the owner's own next step", rd.TBD, "escalate to `{escalation_owner}`"):
            with self.subTest("an owner that serves", mark=mark):
                self.assertIn(mark, serving)
        with self.subTest("step P1 takes the branch"):
            self.assertIn("or its `OwnEntry` branch", self.step("RB-attach-slots.md", "P1").partition(
                "**Precondition:**")[2].partition("- **Target proof:**")[0])

    def test_a_committed_slot_runbook_states_the_unhealthy_bit_after_the_stop_as_a_conditional_outcome(self):
        # The silence of the stopped process reaches the bit only where the agent's last sync names the host
        # owner beside a standby elsewhere, and not after a parked or closing status: a report that stays
        # `healthy` is the other outcome and shows no takeover.
        after = self.step("RB-attach-slots.md", "K2").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("can read `unhealthy` on a report after the stop; it does not after every stop",
                     "A report that still reads `healthy` after the grace is the other outcome and no deviation",
                     "the agent's last sync names the host in no such role for the stopped process's volume",
                     "or the process's last status was parked or closing",
                     "One report shows the bit at that report alone",
                     "can have read false between the stop and the report",
                     "once a later sync dropped the role from the agent's view",
                     "read every shard record again as the Target proof does",
                     "A shard whose owner or `E` differs from its record read before the stop",
                     "a shard record the earlier scan did not return",
                     "The two reads cannot tell such a shard from an unrelated restart or takeover",
                     "treat it as a possible committed takeover: take the second case of the Rollback",
                     "escalate to `{escalation_owner}` with both reads",
                     "read the bit again for as long as the process stays stopped"):
            with self.subTest(mark=mark):
                self.assertIn(mark, after)
        with self.subTest("one healthy report is no proof that the bit never turned"):
            self.assertNotIn("had turned the bit false at no time up to that report", after)
        with self.subTest("no comparison asks for an owner that the first read cannot hold"):
            self.assertNotIn("a shard whose owner moved off this host", after)

    def test_a_committed_slot_runbook_matches_stall_2_only_by_a_bound_an_unpaired_ended_entry_can_free(self):
        # The bullets are tried in order, so the stall 2 bullet names the two bounds an unpaired `Ended` entry
        # frees. Another host's stale entry under another bound leaves the row to the bullets below.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        wait = choose.partition("- `EntryCap` with an `Ended` entry with no pair, or `OwnEntry` with a retained"
                                " `Ended` entry of that host that has no pair")[2].partition(
            "- `OwnEntry` with a retained `Ended` entry of that host whose pair is still recorded")[0]
        self.assertTrue(wait)
        for mark in ("[stall 2](#stall-2-an-ended-entry-waits-for-its-detach)",
                     "frees the judged host by these two bounds alone",
                     "Under `EntryCap` only an entry the record can shed once it is gone counts",
                     "it binds an instance", "or not its host's last event",
                     "is no attach, detach or force-detach",
                     "stays in the record when it is gone",
                     "(`removable_gone` in `failover/records.rs`)", "(`own_entry_closed` in `failover/standbys.rs`)",
                     "is not this row's stall: go on to the bullets below"):
            with self.subTest(mark=mark):
                self.assertIn(mark, wait)
        with self.subTest("no unpaired entry of any host matches under any bound"):
            self.assertNotIn("- an `Ended` entry with no pair, or `OwnEntry`", choose)

    def test_a_committed_slot_runbook_splits_the_deviation_of_step_p1_by_the_owners_label(self):
        # Stall 3 asks for the label `ended-registrant`. A recovered owner that serves and reads no such label
        # keeps the pairs only because its own drop stands behind the gate, so it takes the wait and escalation.
        after = self.step("RB-attach-slots.md", "P1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        labelled, plain = after.partition("Where it does not")[::2]
        self.assertTrue(plain)
        for mark in ("the owner serves and the pairs stay", "reads `ended-registrant`: see stall 3"):
            with self.subTest("a registrant under an ended key", mark=mark):
                self.assertIn(mark, labelled)
        for mark in ("the drop is the owner's own next step", "(`Volume::owner_reclaim`)", rd.TBD,
                     "escalate to `{escalation_owner}`"):
            with self.subTest("no registrant under an ended key", mark=mark):
                self.assertIn(mark, plain)

    def test_a_committed_slot_runbook_waits_for_no_step_that_stands_behind_the_gate_on_this_tree(self):
        # The enrollment of a live attach and the loop's end of an attach take `StandbyGate`, which no process
        # of this tree holds, so step 2 and step P1 mark both waits blocked and give the escalation.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        enroll = choose.partition("Let them enroll before step P1 judges that no host has an enrolled pair")[2].partition(
            "- the same pair count with ended pairs recorded")[0]
        for mark in (f"no process runs it (`{rd.TBD}`)", "do not wait for it",
                     "go on to step P1 with those hosts counted as not enrolled"):
            with self.subTest("the enrollment", mark=mark):
                self.assertIn(mark, enroll)
        end = choose.partition("- `LiveCap`:")[2].partition("- none of them is:")[0]
        for mark in (f"both ends are behind `StandbyGate` (`{rd.TBD}`)", "do not wait for the end",
                     "escalate to `{escalation_owner}` with the record"):
            with self.subTest("the loop's end", mark=mark):
                self.assertIn(mark, end)
        detach = self.step("RB-attach-slots.md", "E1")
        invariant = detach.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in (f"On this tree: `{rd.TBD}`",
                     "which takes `StandbyGate` (`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`)",
                     "no process requests the detach", "do not wait two settle times for it"):
            with self.subTest("the detach, its invariant", mark=mark):
                self.assertIn(mark, invariant)
        timeout = detach.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
        for mark in ("two settle times once the gate opens", "On this tree no wait applies",
                     "escalate to `{escalation_owner}` with the record and the listing"):
            with self.subTest("the detach, its timeout", mark=mark):
                self.assertIn(mark, timeout)
        slots = " ".join((ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8").split())
        with self.subTest("the paragraph on this tree's reach names the three steps"):
            self.assertIn("The expected invariants of steps E1, P1 and K2 hold once the gate opens", slots)
        recover = self.step("RB-attach-slots.md", "P1").partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("once the gate opens, wait for it before judging that no host's pair is enrolled",
                     f"no process runs it (`{rd.TBD}`)", "count such a host as not enrolled"):
            with self.subTest("the recovery", mark=mark):
                self.assertIn(mark, recover)

    def test_a_committed_slot_runbook_sends_a_paired_entry_that_stays_when_gone_to_the_escalation(self):
        # The owner's drop frees entry space only through an entry the record sheds once it is gone, so the
        # `EntryCap` bullet for a recorded pair asks for such an entry, as the stall 2 bullet does.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        branch = choose.rpartition("- `EntryCap` with no gone entry the record can shed, where")[2].partition(
            "- `KeyTaken`, or `EntryCap`")[0]
        for mark in ("only where the record can shed the entry once it is gone",
                     "by the conditions of the stall 2 bullet above (`removable_gone` in `failover/records.rs`)",
                     "An entry that stays in the record when it is gone frees no entry space by the owner's drop",
                     "it matches the bullet below"):
            with self.subTest(mark=mark):
                self.assertIn(mark, branch)
        rest = choose.partition("- `KeyTaken`, or `EntryCap`")[2].partition("- `LiveCap`")[0]
        with self.subTest("the escalation takes the entry that stays"):
            self.assertIn("and no `Ended` entry whose pair is still recorded and that the record can shed once it"
                          " is gone", rest)

    def test_a_committed_slot_runbook_routes_a_closed_row_that_names_no_bound(self):
        # A volume record that admits no census reservation reads `Closed` before `Closed::of` judges a host,
        # so the row's `closed` is null, no stall fits it, and the step gives it an escalation of its own.
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        lead = choose.partition("- an `Ended` entry whose pair the record still holds")[0]
        for mark in ("A row whose `closed` reads null judged no host",
                     "its state is neither fresh nor active, or its origin is no longer intact",
                     "(`reservable` in `failover/reconcile.rs`, which `Zone::enroll` reads ahead of `Closed::of`)",
                     "No stall of this runbook fits such a row and no bullet below applies",
                     "escalate to `{escalation_owner}` with the row and the record"):
            with self.subTest(mark=mark):
                self.assertIn(mark, lead)
        name = self.step("RB-attach-slots.md", 1).partition("**Expected invariant:**")[2].partition(
            "- **Timeout:**")[0]
        with self.subTest("step 1 sends the row on to step 2"):
            self.assertIn("a row whose `closed` reads null names no bound: go on to step 2, which routes it", name)
        slots = " ".join((ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8").split())
        code = slots.partition("## What the code does")[2].partition("### Step 1")[0]
        with self.subTest("the code's paragraph names the row with no bound"):
            self.assertIn("reads `Closed` with that blocker and no bound (`reservable` in `failover/reconcile.rs`)",
                          code)

    def test_a_committed_slot_runbook_gives_the_stop_of_step_k2_the_class_of_an_owner_stop(self):
        # The host agent can read the stopped process's silence as a failed host, so the stop takes the class
        # RB-blocker gives the stop of an owner process, in the step and in the header, under two persons.
        stronger = "IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED"
        stop = self.step("RB-attach-slots.md", "K2")
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        rows = {}
        for row in ("Decision authority", "Highest effect and overlays", "Execution ownership"):
            match = re.search(rf"^\| {row} \| (.*) \|$", slots, re.M)
            assert match is not None, row
            rows[row] = match.group(1)
        effect = stop.partition("**Effect:**")[2].partition("- **Precondition:**")[0]
        before = stop.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        with self.subTest("the step's effect"):
            self.assertEqual(effect.strip(), stronger)
        with self.subTest("the step's approver"):
            self.assertIn("`{approver}`, not the requester, agrees", before)
        with self.subTest("the header's effect"):
            self.assertTrue(rows["Highest effect and overlays"].startswith(f"{stronger} (step K2,"),
                            rows["Highest effect and overlays"])
        with self.subTest("the header's authority"):
            self.assertIn("`{oncall}` and `{approver}` for the stop of step K2", rows["Decision authority"])
        with self.subTest("the header's observer"):
            self.assertIn("`{approver}` observes step K2", rows["Execution ownership"])

    def test_a_committed_slot_runbook_classes_its_stop_as_the_stop_of_an_owner_process_and_holds_its_checks(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        strongest = "IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED"
        stop = self.step("RB-attach-slots.md", "K2")
        self.assertEqual(stop.partition("**Effect:**")[2].partition("- **Precondition:**")[0].strip(), strongest)
        highest = re.search(r"^\| Highest effect and overlays \| (.*) \|$", slots, re.M)
        authority = re.search(r"^\| Decision authority \|.*$", slots, re.M)
        assert highest is not None and authority is not None
        self.assertTrue(highest.group(1).startswith(f"{strongest} (step K2"), highest.group(1))
        self.assertIn("`{approver}` for the stop of step K2", authority.group())
        self.assertIn("`{approver}`, not the requester, agrees",
                      stop.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        proof = stop.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("a read of the volume's shard record", "read the role the shard record names the host in",
                     "List the other shards the host owns whose records name a standby on another host",
                     "HOST-HEALTH in `host/agent.rs`", "which the stop does not interrupt once it runs",
                     "the owner's planned transfer while the process is stopped",
                     "Treat every stop of this step as one that can reach it",
                     "more than `{stall_stop_max}` shards", "a shard whose standby is not live",
                     "This step is stricter and admits no listed shard",
                     "so both bounds hold at every stop it admits",
                     "do not stop; escalate to `{escalation_owner}`"):
            self.assertIn(mark, proof)
        self.assertIn("do not repeat the stop on another host",
                      stop.partition("**Retry or reconcile:**")[2].partition("- **Rollback or roll-forward:**")[0])
        back = stop.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        self.assertIn("None for a takeover the stop started", back)
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        self.assertNotIn("pauses the role", find)
        # The stop ends whatever the process does under the new entry: a wait at its next read of the stop flag,
        # and for a host the record names owner a serving tenure at the end of its turn.
        for mark in ("it ends what the host's process does under its new entry",
                     "the wait of a host that the shard record names standby or in no role, at the process's next "
                     "read of the stop flag",
                     "the serving tenure of a host that the record names owner, at the end of its turn (`wait_with` "
                     "and `serve` in `host/serve.rs`)"):
            with self.subTest("the stop on a host that attached again", mark=mark):
                self.assertIn(mark, find)
        with self.subTest("the stop is not said to end a wait alone"):
            self.assertNotIn("it ends the wait the host's process holds under its new entry", find)
        # The health rule judges only a role whose record names the host owner beside a standby on another host,
        # so a false bit reaches those shards and is not said to reach every shard the host owns.
        whole = " ".join(stop.split())
        for mark in ("which can move every shard the host owns whose record names a standby on another host, and "
                     "with none it ends the owner",
                     "In both cases the false bit can move every shard the host owns whose record names a standby "
                     "on another host (`healthy` in `host/agent.rs`)"):
            with self.subTest("the reach of the health bit", mark=mark):
                self.assertIn(mark, whole)
        for wide in ("which can move every shard the host owns, and with none",
                     "it can move every shard the host owns: run the roll-forward"):
            with self.subTest("the bit is not said to move every shard", wide=wide):
                self.assertNotIn(wide, whole)

    def test_a_committed_slot_runbook_starts_the_stopped_process_again_where_the_record_names_its_host_owner(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        stop = self.step("RB-attach-slots.md", "K2")
        seen = stop.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("A read of the volume's shard record after the stop names the host in the role",
                     "A `healthy` reading does not show that", "`consumed` in `failover/flip.rs`",
                     "while the shard's owner process is stopped"):
            self.assertIn(mark, seen)
        missed = stop.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("The shard record read after the stop names the host owner of this volume, with or without a "
                     "standby", "No process serves the shard.",
                     "With no standby named, no host takes it over, and the bit falls at the next designation",
                     "the sync that names a standby on another host turns it false in the agent's turn that takes "
                     "that sync",
                     "With a standby on another host already named, the bit falls as soon as that status is older "
                     "than the grace, with no further write",
                     "run the roll-forward below at once", "do not wait for the key or for the grace"):
            self.assertIn(mark, missed)
        self.assertNotIn("names the host owner with no standby, on this volume", missed)
        forward = stop.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        for mark in ("Roll forward by the role the shard record read after the stop names the host in",
                     "Owner: start the process again at once: `TBD - BLOCKS EXECUTION`",
                     "`classify` and `recover` in `host/recover.rs`", "`receive` in `host/agent.rs`",
                     "reads the volume's entry `entries.phase` `serving`",
                     "Standby: start the process again once the owner dropped the pair",
                     "ENROLL-BEFORE-REGISTER in `host/recover.rs`",
                     "start no planned transfer of the shard to this host",
                     "a planned transfer names the host owner while its process is stopped"):
            self.assertIn(mark, forward)
        self.assertIn("the shard record read after the stop",
                      stop.partition("**Evidence:**")[2])
        verified = re.search(r"^\| Verification \|.*$", slots, re.M)
        assert verified is not None
        self.assertIn("a shard record read after the stop that names the host owner", verified.group())
        self.assertIn("`entries.phase` `serving`", verified.group())

    def test_a_committed_slot_runbook_stops_no_host_its_record_names_in_a_role_and_compares_two_scans(self):
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        stop = self.step("RB-attach-slots.md", "K2")
        proof = stop.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("Abort when the shard record names the host owner of the volume, with or without a standby",
                     "or names it standby", "and when one of the other records read again names the host owner",
                     "this step stops no owner process by plan", "It stops no named standby either",
                     "under its own target proofs (steps T2 and V2)"):
            self.assertIn(mark, proof)
        self.assertNotIn("start no takeover", proof)
        seen = stop.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("a second scan of every shard record",
                     "names for each shard the owner and the `(g, E)` the first scan named",
                     "returns no shard record the first did not",
                     "One `health` read does not show that", "the bit reads `healthy` again"):
            self.assertIn(mark, seen)
        missed = stop.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("can be such a shard, whatever `health` reads by then", missed)
        self.assertIn("the shard records of the scan before the stop and of the scan after it",
                      stop.partition("**Evidence:**")[2])
        verified = re.search(r"^\| Verification \|.*$", slots, re.M)
        assert verified is not None
        self.assertIn("names for each shard the owner and the `(g, E)` the scan before the stop named",
                      verified.group())
        find = self.step("RB-attach-slots.md", "K1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        self.assertNotIn("or the tenure", find)
        self.assertNotIn("Go on to step K2", find)

    def test_a_committed_create_in_flight_is_retried_only_for_a_pending_receipt(self):
        # The loop's replace step takes a receipt only while its request's generation is above its shard record's,
        # and `create_attempt` refuses any other before the provider call. So no sentence promises the retry of a
        # create in flight to every receipt: the scope of RB-volume-unnamed and the stop of RB-orphan-cleanup
        # step 2 name the pending receipt, and say that the call which settles another receipt's token has no
        # production command.
        strand = (ROOT / rd.RUNBOOKS / "RB-volume-unnamed.md").read_text(encoding="utf-8")
        scope = re.search(r"^\| Applies to / excludes \|.*$", strand, re.M)
        assert scope is not None
        for mark in ("The loop's retry of that create records the volume only where the receipt is pending, its "
                     "request's generation one above the shard record's (`replace` in "
                     "`failover/zone_loop/replace.rs`, `pending` in `failover/zone_loop/plan.rs`)",
                     "a receipt at or below its shard record's generation gets no retry",
                     "the call that settles its token, `Reconciler::create_replacement`, has no production command "
                     "(step 2's Deviation)"):
            with self.subTest("the scope of the stranded volume", mark=mark):
                self.assertIn(mark, scope.group())
        with self.subTest("the retry is not promised to every receipt"):
            self.assertNotIn("The retry of that create records the volume (`Reconciler::create_replacement`)",
                             scope.group())
        orphan = self.step("RB-orphan-cleanup.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("While EC2 keeps the token, a retry of the create under it gets this volume and records it in "
                     "the receipt (`create_at`)",
                     "The loop runs that retry only for a pending receipt (`replace` in "
                     "`failover/zone_loop/replace.rs`, `pending` in `failover/zone_loop/plan.rs`)",
                     "For a receipt at or below its shard record's generation `Reconciler::create_attempt` refuses "
                     "before the provider call",
                     f"`Reconciler::create_replacement`, has no production command: `{rd.TBD}`",
                     "A pending receipt that also reads `held` gets no retry until its hold is released"):
            with self.subTest("the orphan's stop", mark=mark):
                self.assertIn(mark, orphan)
        with self.subTest("the retry is not promised to every receipt"):
            self.assertNotIn("the retry of the create under it gets this volume", orphan)

    def test_a_committed_release_of_a_create_in_flight_is_the_release_of_a_pending_receipt(self):
        # RB-correlated-hold releases only a receipt whose request's generation is one above its shard record's,
        # and the loop repeats a token only for such a receipt, so each runbook that sends a held create in
        # flight to that release names the pending receipt and says what an earlier receipt gets.
        strand = self.step("RB-volume-unnamed.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("Where the receipt is pending, its request's generation one above the shard record's",
                     "Where the pending receipt also reads `held`, no retry runs",
                     "The release of a pending receipt is [RB-correlated-hold](RB-correlated-hold.md)'s",
                     "After the release of that pending receipt the retry gets this volume and records it",
                     "A receipt at or below its shard record's generation gets neither a retry nor that release",
                     "the loop's replace step takes a receipt only while it is pending",
                     "`Reconciler::create_attempt` refuses it before the provider call, `Held` under a hold and "
                     "otherwise `Stale` once the shard record holds the receipt's generation",
                     "RB-correlated-hold releases no such receipt (its step 2's Deviation)",
                     f"`Reconciler::create_replacement`, has no production command: `{rd.TBD}`"):
            with self.subTest("the stranded volume's stop", mark=mark):
                self.assertIn(mark, strand)
        with self.subTest("no release is promised to a receipt the hold runbook does not release"):
            self.assertNotIn("The release is [RB-correlated-hold]", strand)
        orphan = self.step("RB-orphan-cleanup.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("[RB-correlated-hold](RB-correlated-hold.md) releases a pending receipt alone",
                     "a held receipt at or below its shard record's generation gets no release there"):
            with self.subTest("the orphan's stop", mark=mark):
                self.assertIn(mark, orphan)
        hold = " ".join((ROOT / rd.RUNBOOKS / "RB-correlated-hold.md").read_text(encoding="utf-8").split())
        with self.subTest("the hold runbook"):
            self.assertIn("the release of that receipt, where it is the pending receipt step 2 admits, does not wait "
                          "for it", hold)

    def test_a_committed_stranded_volume_ties_a_provisioning_record_to_its_tag_under_either_test(self):
        # Both tests of step 2 read the shard the tag names, and a tag can be stale or copied, so a record that
        # reads `Provisioning` needs the tie whichever test admits it; a record with an attach had its create
        # settled, since the loop records an attach only behind a receipt that reads `Created` with the volume.
        held = self.step("RB-volume-unnamed.md", 2).partition("**Expected invariant:**")[2].partition(
            "- **Timeout:**")[0]
        for mark in ("The first test rests on the same tag",
                     "a record that reads `Provisioning` as `provision` wrote it needs the same tie under it",
                     "[RB-orphan-cleanup step 4](RB-orphan-cleanup.md#step-4-retire-a-volume-left-provisioning)",
                     "the receipt of the token's shard records this volume, as a superseded receipt does, or the "
                     "audit record names the tag's token",
                     "A record that holds an attachment event, a pair or a state past `Provisioning` needs neither",
                     "the loop records a replacement's attach only behind a receipt that reads `Created` with that "
                     "volume (`replace` in `failover/zone_loop/replace.rs`)",
                     "no receipt reads `Issued` under its real token"):
            with self.subTest(mark=mark):
                self.assertIn(mark, held)
        with self.subTest("the first test is not exempt for every volume no receipt records"):
            self.assertNotIn("The first test needs no such read where a superseded receipt records the volume", held)

    def test_a_committed_host_drain_gives_a_draining_slot_host_no_standby_role_on_a_later_tick(self):
        # DRAIN-YIELDS: the plan gives a draining host no new standby role. A census entry's host the record names
        # in no role takes no step, the plan ends its live attach, and where that attach takes no end the host
        # yields its slot as a lost host does. So the tick that spans the edit is the one way to a standby role.
        text = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        code = " ".join(text.partition("## What the code does")[2].partition("### Step 1")[0].split())
        with self.subTest("the bullet on directory states"):
            self.assertIn("A later tick gives it no standby role (DRAIN-YIELDS in `failover/zone_loop/plan.rs`)",
                          code)
        drain = self.step("RB-host-replacement.md", 1).partition("**Expected invariant:**")[2].partition(
            "- **Timeout:**")[0]
        for mark in ("the host takes no new role, with two exceptions",
                     "A later tick gives it none (DRAIN-YIELDS in `failover/zone_loop/plan.rs`)",
                     "at `E` above 0, names neither owner nor standby",
                     "takes no attach record, attach request or designation",
                     "the plan ends its live attach of the active volume (`Zone::ends`)",
                     "A draining slot host whose attach takes no end yields its slot",
                     "where the entry binds no instance, or its recorded pair is under a key that is neither the "
                     "entry's own nor a spent one, or where the host holds no live attach",
                     "as a host that reads lost does (`drained` and `Zone::slot_failed`)",
                     "reserves the slot for another host, or for the live named standby alone",
                     "the attach stays live with no end",
                     "At `E = 0` no host is designated: `Reconciler::designate` refuses a record with no attempt",
                     "The draining host the record already names standby keeps that role and its census entry "
                     "while it holds a live attach"):
            with self.subTest("step 1", mark=mark):
                self.assertIn(mark, drain)
        for gone in ("A later tick can", "resumes its enrollment", "Whether the loop reaches that state"):
            with self.subTest("no later designation is left open", gone=gone):
                self.assertNotIn(gone, " ".join(text.split()))

    def test_a_committed_drain_gives_the_draining_host_no_standby_role_on_a_later_tick(self):
        # RB-handoff step 5 is the step RB-host-replacement step 1 follows, so it states the same rule: under
        # DRAIN-YIELDS only the tick that spans the edit can name the draining host standby, and the step marks no
        # later designation as an open question.
        drain = self.step("RB-handoff.md", 5)
        holds = drain.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("A tick later than the one that spans the edit gives the host no standby role (DRAIN-YIELDS in "
                     "`failover/zone_loop/plan.rs`)",
                     "at `E` above 0, names neither owner nor standby takes no attach record, attach request or "
                     "designation",
                     "the plan ends its live attach of the active volume (`Zone::ends`)",
                     "A draining slot host whose attach takes no end yields its slot",
                     "where the entry binds no instance, or its recorded pair is under a key that is neither the "
                     "entry's own nor a spent one, or where the host holds no live attach",
                     "as a host that reads lost does (`drained` and `Zone::slot_failed`)",
                     "reserves the slot for another host, or for the live named standby alone",
                     "At `E = 0` no host is designated: `Reconciler::designate` refuses a record with no attempt",
                     "The draining host the record already names standby keeps that role and its census entry "
                     "while it holds a live attach",
                     "One designation can still land across the edit"):
            with self.subTest("the expected invariant", mark=mark):
                self.assertIn(mark, holds)
        again = drain.partition("**Retry or reconcile:**")[2].partition("- **Rollback or roll-forward:**")[0]
        with self.subTest("a later pass"):
            self.assertIn("allows it only in the tick that spans the edit, and a later tick gives the host none "
                          "(DRAIN-YIELDS), so say in the escalation which read first showed the role", again)
        for gone in ("#2598", "Whether the planner reaches that state", "resumes the entry host's enrollment",
                     "reads a retiring entry host as failed only once it holds no live attach"):
            with self.subTest("no later designation is left open", gone=gone):
                self.assertNotIn(gone, drain)
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        for code in ("retiring(view, host) && (volume.live(host).is_none() || unended)",
                     "|| drained(self.view, records, host)",
                     "let failed = |host| self.slot_failed(records, host) || ends.contains(&host);"):
            with self.subTest("the plan's rule the step is written from", code=code):
                self.assertIn(code, plan)

    def test_a_committed_return_reads_every_owner_entry_before_the_hold_clears(self):
        # `assess` puts the owner's hold on a row only where the enrollment set no blocker of its own, so a
        # `NoCandidate` or `Closed` row, and an `Enrolling` row with its own blocker, hides an owner that came to
        # hold behind its verified batch. The owner entries show it, and the game day's reach keeps the same read.
        clear = self.step("RB-zone-return.md", 5)
        before = clear.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("and the owner entry of every shard of the zone, in a report issued after the last batch is "
                     "verified",
                     "stands at the record's tenure",
                     "reads `entries.recovery.outcome` `completed` and `entries.serving` `serving`, as step 4 reads "
                     "it",
                     "The rows do not give that read",
                     "A `NoCandidate` or `Closed` row carries the enrollment's own blocker",
                     "so does an `Enrolling` row whose enrollment set one",
                     "the plan adds the owner's hold only to a row with no blocker of its own",
                     "An owner entry that does not stand at the record's tenure, or that falls short of a completed "
                     "recovery and `serving`",
                     "whatever its row reads",
                     "on a row that carries no blocker of its own the blocker shows a shard that came to hold"):
            with self.subTest("step 5", mark=mark):
                self.assertIn(mark, before)
        with self.subTest("the rows are not said to show every hold"):
            self.assertNotIn("Every host of the zone has started, so the blocker shows a shard that came to hold",
                             before)
        with self.subTest("the evidence"):
            self.assertIn("the owner entries the precondition read", clear.partition("**Evidence:**")[2])
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        verified = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verified is not None
        with self.subTest("the verification row"):
            self.assertIn("and so does an owner entry that step 5's precondition reads short of `serving` at the "
                          "record's tenure, whatever its row reads", verified.group())
        reach = package(CTX["gamedays"], "GD-5")["oracle"]["reach"]
        for mark in ("the shard records, the owner entries and the host parts of the named standbys that "
                     "RB-zone-return step 5's precondition reads over every shard of the AZ",
                     "every shard's owner entry stands at its record's tenure and reads "
                     "`entries.recovery.outcome` `completed` and `entries.serving` `serving`"):
            with self.subTest("the game day's reach", mark=mark):
                self.assertIn(mark, reach)

    def test_a_committed_return_reads_every_named_standbys_host_part_before_the_hold_clears(self):
        # The host-side blocker is one value: a held restart, then the owner entry's hold, then the named standby's
        # `SelfSuspect`, and `assess` puts it on a row only behind the enrollment's own blocker. So a row with a
        # blocker of its own hides a standby that suspects itself as it hides an owner that holds, and a row with
        # none shows the standby only while its owner reads other than live or unhealthy. The standby's host part
        # shows the dwell itself, and the game day's reach keeps the same read.
        clear = self.step("RB-zone-return.md", 5)
        before = clear.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("and the host part of every host that a shard record of this repetition names standby, in a "
                     "report issued after the last batch is verified, reads `detector.self_suspect_us` 0",
                     "Nor do the rows give the standby's read",
                     "The named standby's `SelfSuspect` is the last part of the same host-side blocker",
                     "where the shard holds no held restart and its owner entry no hold",
                     "(`Zone::host_side` and `assess`)",
                     "a row with a blocker of its own does not show a named standby that suspects itself",
                     "only while the loop reads the owner other than live or the owner's host part reads `health` "
                     "`unhealthy` (`Zone::standby_side`)",
                     "the host part's read takes the standby's dwell itself, whatever the owner reads",
                     "in every row, every owner entry and every named standby's host part",
                     "A named standby whose host part reads `detector.self_suspect_us` above 0: the standby "
                     "suspects itself, whatever its shard's row reads",
                     "[a host that suspects itself](RB-blocker.md#a-host-that-suspects-itself) for that host",
                     "reads the field null, or that has no report issued after the last batch is verified, leaves "
                     "the read open"):
            with self.subTest("step 5", mark=mark):
                self.assertIn(mark, before)
        with self.subTest("the evidence"):
            self.assertIn("the host part of each named standby", clear.partition("**Evidence:**")[2])
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        verified = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verified is not None
        with self.subTest("the verification row"):
            self.assertIn("and a named standby whose host part that precondition reads with "
                          "`detector.self_suspect_us` above 0, whatever its shard's row reads", verified.group())
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        for code in ("owner_side.or(self.standby_side(records))", "blocker: blocker.or(host_side),",
                     "(takes_over && suspecting.is_some_and(|left| left > 0)).then_some(Blocker::SelfSuspect)"):
            with self.subTest("the plan's rule the step is written from", code=code):
                self.assertIn(code, plan)
        reach = package(CTX["gamedays"], "GD-5")["oracle"]["reach"]
        with self.subTest("the game day's reach"):
            self.assertIn("and the host part of every host those records name standby reads "
                          "`detector.self_suspect_us` 0", reach)

    def test_a_committed_wave_admits_under_a_host_hold_only_a_protected_shard_whose_record_names_a_standby(self):
        deviation = self.step("RB-wave.md", 1).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("the gate refuses the candidate of a host that owns a shard in another state than `Protected`, "
                     "or a shard whose record names no standby, as a record of `Instance` or `Attached` reach does "
                     "(`standby_of` in `failover/rollout/grade.rs`)",
                     "can admit under a host hold the restart of a `Protected` shard whose record names a standby, "
                     "where the candidate's other checks pass (`standby_ready` in `failover/rollout/gate.rs`), and "
                     "then halts on the tick after",
                     "Whenever the gate evaluates the candidate of a host that owns a shard of `Instance` or "
                     "`Attached` reach, it refuses it with `no-standby`, and no input of the wave clears that "
                     "refusal; a gate that is rebuilding holds the wave first, ahead of any candidate. The wave "
                     "restarts no such host and can stand `Held` on it (step 4). Record the host and the shard row "
                     "and escalate to `{escalation_owner}` before the start."):
            with self.subTest("step 1 Deviation", mark=mark):
                self.assertIn(mark, deviation)
        with self.subTest("step 1 Deviation promises no admission"):
            self.assertNotIn("admits the restart", deviation)
        with self.subTest("step 4 leaves no single-reach refusal to clear by itself"):
            self.assertIn("A `no-standby` for a host that owns a shard of `Instance` or `Attached` reach has no "
                          "input that clears: step 1's Deviation names the act.",
                          self.step("RB-wave.md", 4).partition("**Action:**")[2])
        capacity = (ROOT / rd.RUNBOOKS / "RB-route-standby-capacity.md").read_text(encoding="utf-8")
        build = (ROOT / "crates/kestrike/src/failover/report/status/build.rs").read_text(encoding="utf-8")
        with self.subTest("the capacity guide counts an unread shard as unknown, whatever its clock"):
            self.assertIn("a row that reads `Unobserved` keeps an open clock as it stood, and the alarm does not "
                          "count it by that clock: an unread shard's standby state reads `unknown` (`standby` in "
                          "`failover/report/status/build.rs`), which counts in `zones.standby.unknown` and not in "
                          "`zones.standby.past`, however long the clock has run.", capacity)
            self.assertIn("ShardState::Unobserved(_) | ShardState::StandbyUnknown => Standby::Unknown,", build)
            self.assertIn("whose row reads another state than `Initial` has no live named standby", capacity)
        source = ROOT / "crates/kestrike/src/failover/rollout"
        for path, code in (("grade.rs", ".filter(|_| fact.state == ShardState::Protected)"),
                           ("grade.rs", "Reason::NoStandby"),
                           ("gate.rs", "let (standby, report) = standby_of(fact, record, observation)?;"),
                           ("gate.rs", "return Err(Reason::Headroom);"),
                           ("gate.rs", "return Err(Reason::Placement);")):
            with self.subTest("the gate's checks the step is written from", code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))

    def test_a_committed_return_stops_on_an_active_volume_the_joined_listing_does_not_read_available(self):
        evidence = (ROOT / "crates/kestrike/src/failover/zone_loop/evidence.rs").read_text(encoding="utf-8")
        health = evidence.partition("pub fn volume_health(")[2].partition("\n}\n")[0]
        for code in ("let ok = status_ok(condition.status)?;",
                     "ListedVolumeState::Available | ListedVolumeState::InUse if ok => Health::Available,"):
            with self.subTest("the loop's reading the step repeats", code=code):
                self.assertIn(code, health)
        with self.subTest("a status with no value gives no health"):
            self.assertIn("VolumeStatus::InsufficientData => None,", evidence)
        listed = evidence.partition("pub fn health(&self, volume: VolumeId, tick: u64) -> Option<Health> {")[2]
        with self.subTest("a volume the tick's listing leaves out gives no health"):
            self.assertTrue(listed.partition("\n    }\n")[0].strip().startswith(
                "let &entry = self.current(tick)?.get(&volume)?;"))
        adapter = (ROOT / "crates/kestrike-aws/src/ec2/volumes.rs").read_text(encoding="utf-8")
        with self.subTest("a volume with no status row reads `insufficient-data`"):
            self.assertIn("status: status.unwrap_or(VolumeStatus::InsufficientData),", adapter)
        compare = self.step("RB-zone-return.md", 2)
        action = compare.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        zone = "--filters Name=availability-zone,Values={zone_name}`"
        for mark in ("Then list the zone's volumes with their state, and their status checks:",
                     f"`aws ec2 describe-volumes --profile {{ec2_read_profile}} --region {{region}} {zone} and",
                     f"`aws ec2 describe-volume-status --profile {{ec2_read_profile}} --region {{region}} {zone},",
                     "join the two listings by volume id, and find in the joined listing the active volume of each "
                     "record of `Shared` or `Attached` reach, the volume the record names now, and the device of a "
                     "record of `Instance` reach where the listing holds a row for it.",
                     "Read each as the loop does (`volume_health` in `failover/zone_loop/evidence.rs`): state "
                     "`in-use` or `available` with a status check of `ok` reads available, and no other reading does.",
                     "A record of `Instance` reach holds its data on its owner's instance storage, which the "
                     "provider documents as lost when the instance stops, hibernates or terminates.",
                     "So for each such record, ahead of its shard's batch, read the owner's instance, whose id the "
                     "directory holds for the owner's host: `aws ec2 describe-instances --profile "
                     "{ec2_read_profile} --region {region} --instance-ids <instance id> --query "
                     "'Reservations[].Instances[].{id:InstanceId,state:State.Name,launch:LaunchTime}'`, and compare "
                     "its id and its launch time with the ones `{zone_baseline}` holds for that host",
                     "Where `{zone_baseline}` holds the shard records alone, with no instance id and launch time for "
                     "the owner's host, the comparison cannot be made, which counts as a failed read.",
                     "Where the listing holds no row for the device of such a record, this step reads no state of "
                     "the device itself ahead of the batch; the owner's entry shows it only behind the batch (step "
                     "4), and step 5's precondition reads it again.",
                     "In a repetition before a later batch, read also the rows' blocker `DeviceFailureHold` "
                     "([RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)) and, for each shard of `Instance` "
                     "reach that an earlier batch started, its owner's entry",
                     "(`Zone::protected` in `failover/zone_loop/plan.rs`)"):
            with self.subTest("step 2 Action", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("step 2 Action lists the zone once, with no filter on the volume's state"):
            self.assertEqual(action.count("aws ec2 describe-volumes "), 1)
            self.assertNotIn("Name=status,Values=error", action)
        invariant = compare.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("so each restart of a record of `Shared` or `Attached` reach loads warm, and the joined listing "
                     "reads the active volume of each such record available, as it reads the device of a record of "
                     "`Instance` reach that it shows.",
                     "For a record of `Instance` reach the owner's instance reads `running` or `pending` under the "
                     "id the directory held at the read of `{zone_baseline}`, with a launch time no later than that "
                     "read.",
                     "The step holds no reading of the device of such a record that the listing does not show, so it "
                     "promises no warm load for it ahead of its batch."):
            with self.subTest("step 2 Expected invariant", mark=mark):
                self.assertIn(mark, invariant)
        stops = compare.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        unavailable = ("The stop test is rows 5 to 8 and 11 of the table in "
                       "[step G1 of the device guide](RB-route-device.md#step-g1-read-the-alarms-series), read over "
                       "the active volume of each record of `Shared` or `Attached` reach and over the device of a "
                       "record of `Instance` reach that the listing shows.")
        for mark in (unavailable,
                     "Such a volume stops the return before step 3, before the first batch and in each repetition, "
                     "whatever its shard's row reads, where the joined listing shows it in state `error` with a "
                     "status value (row 5), with a status check that is missing or reads `insufficient-data` (row "
                     "6), in another state than `in-use` and `available` or with a status check that reads "
                     "`impaired` or `warning` (row 7), or not at all (row 8).",
                     "The return stops at the first such listing and starts no batch over it.",
                     "For a status check that is missing or reads `insufficient-data` (row 6), list again before any "
                     "route, as that row does: after `loss_ticks` (2) further reads that still show it, take the "
                     "routes below, and a read that shows a value goes on by that value.",
                     "The loop gives a volume of rows 6 and 8 no health value (`volume_health`), so the shard's row reads as it "
                     "would over a healthy volume, the lost count leaves the volume out and `zones.volumes.unknown` "
                     "of the sealed status alone counts it.",
                     "The row gives the way on: a row in another state than the six by the list below, as "
                     "`VolumeImpaired` to [an impaired volume](RB-hold-device.md#an-impaired-volume) and "
                     "`RetirementRequested` to [RB-retirement](RB-retirement.md); every other row, as `Protected`, "
                     "`Initial`, `Enrolling`, `NoCandidate`, `Closed`, `StandbyUnknown` or `OwnerUnknown`, to "
                     "[a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone) with the row and the volume, "
                     "whose escalation applies to a record of `Instance` or `Attached` reach.",
                     "A record that names a completed replacement is read by the replacement it names (row 11), so "
                     "the volume it named before stops nothing, deleted or in state `error`.",
                     "A record of `Instance` reach whose owner's instance reads `stopping`, `stopped`, "
                     "`shutting-down` or `terminated`, shows a launch time later than the read of `{zone_baseline}` "
                     "or another id than the directory held at that read, or whose instance read fails, stops the "
                     "return for that shard ahead of its batch; a reply that leaves the instance out, or one of the "
                     "three fields, and a baseline with no instance reading for the owner's host each count as a "
                     "failed read.",
                     "For a record of `Shared` reach behind such a row, whose volume the listing leaves out or shows "
                     "with no status value, escalate to `{escalation_owner}` with the row, the record and the "
                     "listing: that section's escalation speaks of single reach.",
                     "Start no batch that holds that owner, and take the shard to "
                     "[a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone) with the row and the record, "
                     "whose escalation applies.",
                     "In a repetition before a later batch, a row whose `blocker` reads `DeviceFailureHold` stops "
                     "the return ([RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)), and so does a shard "
                     "of `Instance` reach that an earlier batch started whose owner's report holds no entry for it: "
                     "read a later report, and open [RB-blocker](RB-blocker.md) for the shard where the entry stays "
                     "missing.",
                     "A listing that fails or is cut short shows no volume's state: read it again before step 3 or, "
                     "in the repetition of step 5's precondition, before the clearing, and open "
                     "[RB-control-plane](RB-control-plane.md) where it keeps failing."):
            with self.subTest("step 2 Deviation", mark=mark):
                self.assertIn(mark, stops)
        with self.subTest("step 2 Deviation, the volume's stop ahead of the rows' states"):
            self.assertTrue(0 <= stops.find(unavailable) < stops.find("A shard row in another state than the six"))
        with self.subTest("no count is said to hold every volume the listing leaves out"):
            self.assertNotIn("no count shows it", stops)
        with self.subTest("step 2 Evidence"):
            self.assertIn("the listing of the zone's volumes joined with its status checks",
                          compare.partition("**Evidence:**")[2])
        clear = self.step("RB-zone-return.md", 5)
        before = clear.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("(its rows, the count, its records and the listing of the zone's volumes joined with its status "
                     "checks)",
                     "Each of these clears nothing, with the hold still set",
                     "- A volume that step 2's stop test stops on, whatever its shard's row reads: step 2's "
                     "Deviation.",
                     "A record of `Instance` reach whose device the listing does not show is read by its owner entry "
                     "and the blocker `DeviceFailureHold`, by the bullets below.",
                     "- A record of `Instance` reach whose owner's instance step 2's read shows stopped, started "
                     "again or replaced since the read of `{zone_baseline}`, or whose instance read fails: step 2's "
                     "Deviation.",
                     "- A listing that fails or is cut short in this repetition: it shows no volume's state, so the "
                     "precondition is not met. List again, and open [RB-control-plane](RB-control-plane.md) where "
                     "it keeps failing.",
                     "A row whose `blocker` reads `QuorumUnreachable`, `SelfSuspect`, `RecordedHolderHold` or "
                     "`DeviceFailureHold`",
                     "Before a batch step 2 does not stop on the first three",
                     "`DeviceFailureHold` stops a repetition before a later batch, and `RestartHeld` every "
                     "repetition, by step 2's Deviation.",
                     "An owner entry that does not stand at the record's tenure, or that falls short of a completed "
                     "recovery and `serving`"):
            with self.subTest("step 5 Precondition", mark=mark):
                self.assertIn(mark, before)
        with self.subTest("step 5 Evidence"):
            self.assertIn("the listing of volumes joined with its status checks", clear.partition("**Evidence:**")[2])
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        with self.subTest("the access of the listing"):
            self.assertIn("`{ec2_read_role}` (steps 2 and 4)", access_row(text))
        with self.subTest("the outcome row"):
            self.assertIn("a shard row, a count, a record, a listed volume or a receipt, by step 2's Deviation",
                          header_row(text, "Outcome"))
        with self.subTest("the verification row"):
            self.assertIn("The active volume of a record of `Shared` or `Attached` reach, or the listed device of a "
                          "record of `Instance` reach, that step 2's joined "
                          "listing does not read available, which is state `in-use` or `available` with a status "
                          "check of `ok`, is step 2's deviation, whatever its shard's row reads, and so is a record "
                          "of `Instance` reach whose owner's instance was stopped, started again or replaced since "
                          "the read of `{zone_baseline}`.", header_row(text, "Verification"))
        with self.subTest("the baseline holds the owner's instance, and its producer is marked as blocking"):
            self.assertIn("For a zone that holds a record of `Instance` reach, the snapshot of `{zone_baseline}` also "
                          "holds, for the owner's host of each such record, the instance id and the launch time the "
                          f"provider listed at that read; the producer of that part: `{rd.TBD}` (no job of this tree "
                          "writes it).", header_row(text, "Entry conditions"))
            self.assertIn("For a record of `Instance` reach, also the instance id and the launch time of its "
                          "owner's host as `{zone_baseline}` holds them (Entry conditions; the producer of that part "
                          f"reads `{rd.TBD}`).", compare.partition("**Target proof:**")[2].partition("- **Action:**")[0])
        with self.subTest("what the code does, the instance storage a stop does not keep"):
            self.assertIn("The instance storage of a record of `Instance` reach is lost when its owner's instance "
                          "stops, hibernates or terminates, by the provider's documented behavior, and step 2 stops "
                          "the return for such a shard ahead of its batch.", " ".join(text.split()))
        lone = (ROOT / rd.RUNBOOKS / "RB-correlated-hold.md").read_text(encoding="utf-8")
        with self.subTest("the section of RB-correlated-hold the step opens"):
            self.assertIn("a-volume-lost-alone", rd.anchors(lone))
        section = " ".join(lone.partition("\n## A volume lost alone\n")[2].partition("\n### Step A1")[0].split())
        for mark in ("retains every record of single reach, whatever the other volumes and the generation read",
                     "while `volume-lost` keeps counting its volume, so the absence of a loss row does not end the "
                     "incident; escalate to `{escalation_owner}` with the row and the volume."):
            with self.subTest("the escalation the section holds for a retained loss", mark=mark):
                self.assertIn(mark, section)
        plan = (ROOT / "crates/kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        protected = plan.partition("fn protected(&self, records: &ShardRecords) -> bool {")[2].partition("\n    }\n")[0]
        with self.subTest("the plan's rule the step is written from"):
            self.assertIn("record.reach != Reach::Shared\n            || record.standby.is_some_and(", protected)
        drill = package(CTX["gamedays"], "GD-5")
        for mark in ("the run keeps the shard rows, the count of unnamed volumes, the listing of the AZ's volumes "
                     "joined with its status checks, the shard records,",
                     "the joined listing reads the active volume of each record of `Shared` or `Attached` reach, "
                     "and the device of a record of `Instance` reach that it shows, available, in state `in-use` or "
                     "`available` with a status check of `ok`,",
                     "the run keeps the shard records, the volume records and the joined listing of the AZ's volumes "
                     "RB-zone-return step 2 read before each batch, matched against the active volumes those records "
                     "name as that step's invariant reads them"):
            with self.subTest("the game day's reach", mark=mark):
                self.assertIn(mark, drill["oracle"]["reach"])
        with self.subTest("the game day runs in an AZ with no record of `Instance` reach"):
            self.assertTrue(drill["injection"]["action"].startswith(
                "stop every instance of one staging AZ whose shard records name no record of `Instance` reach, "))
            self.assertIn("those records name no record of `Instance` reach, whose instance storage the stop would "
                          "lose, and an AZ that holds one failed to inject;", drill["oracle"]["reach"])
            self.assertIn("the return of a shard whose record states Instance reach: the drill's stop of its "
                          "owner's instance loses its instance storage, by the provider's documented behavior, so "
                          "the drill runs in an AZ whose shard records name no such record", drill["not_claimed"])
            self.assertIn("whose step 2 stops ahead of its batch a shard of `Instance` reach found in the AZ against "
                          "the drill's precondition and escalates it,", drill["restoration"]["steps"])
        with self.subTest("the game day's injection clears the hold as the return's step 5 does"):
            self.assertTrue(drill["injection"]["action"].endswith(
                "and clear the hold as RB-zone-return step 5 does, by RB-zone-hold once that step's whole "
                "precondition passes after the last batch"))
        normal, _, abort = drill["restoration"]["steps"].partition("On an abort")
        only = ("clears the operator zone hold only through RB-zone-return step 5, after its whole precondition "
                "passes on a fresh read (every batch verified, the repetition of step 2 passed, every shard row "
                "reading `Protected`, `Enrolling`, `NoCandidate` or `Closed` with no held blocker, every owner entry "
                "serving at its record's tenure, and the host part of every named standby reading "
                "`detector.self_suspect_us` 0), by RB-zone-hold's two-person step")
        with self.subTest("the game day's restoration clears the hold behind the return's whole precondition"):
            self.assertIn(f"each behind that runbook's step 2 with its joined listing of the AZ's volumes, and {only}",
                          normal)
        for mark in ("Where those reads show a replacement in progress, actuation stays stopped, the hold stays and "
                     "the operator escalates as RB-zone-return's Escalation row names, with the receipt and the "
                     "record.",
                     "The hold is cleared only through RB-zone-return step 5: it stays until that step's whole "
                     "precondition, each part the restoration above names, passes on a fresh read, and only then "
                     "RB-zone-hold's two-person step clears it",
                     "Where the precondition cannot pass, the hold stays and the operator escalates as "
                     "RB-zone-return's Escalation row names."):
            with self.subTest("the game day's abort clears the hold the same way, or keeps it", mark=mark):
                self.assertIn(mark, abort)
        named = clear.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("every batch verified, and one repetition of step 2, issued after the last batch is verified",
                     "in which every shard row reads `Protected`, `Enrolling`, `NoCandidate` or `Closed` and no row's "
                     "`blocker` shows the shard's owner or its standby held",
                     "reads `entries.recovery.outcome` `completed` and `entries.serving` `serving`",
                     "reads `detector.self_suspect_us` 0"):
            with self.subTest("step 5's precondition holds each part the game day names", mark=mark):
                self.assertIn(mark, named)
        for part, text in (("restoration", normal), ("abort", abort)):
            with self.subTest("no branch clears the hold by RB-zone-hold's step alone", part=part):
                cleared = [sentence for sentence in sentences(text) if "RB-zone-hold's two-person step" in sentence]
                self.assertTrue(cleared and all("RB-zone-return step 5" in sentence for sentence in cleared))

    def test_a_committed_store_hold_says_which_held_restart_reaches_a_report(self):
        # A restart held on a store error other than `unknown` that ended `Exit::Held` hands over no final status:
        # `held_status` builds one for the unknown bump alone, and the process has ended. The agent then seals no
        # entry of the shard, so `hold-store`, which reads the entry's recovery part, has nothing to fire on, the
        # producer-missing gauge counts the volume and the shard reads silent. The section says so before step S1,
        # whose precondition reads that entry, and step S1 keeps the read of denied calls GD-6's deny phase rests on.
        text = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        found = re.search(r"^## A restart held on a store error\n.*?(?=^### Step S1: )", text, re.M | re.S)
        assert found is not None
        section = " ".join(found.group().split())
        for mark in ("A hold of this section whose incarnation ended `Exit::Held` leaves the host agent no entry of "
                     "the shard to seal",
                     "the host code builds a held incarnation's final status only for a restart held after a bump "
                     "whose reply is unknown (`held_status` in `host/recover.rs`; "
                     "[RB-unknown-write](RB-unknown-write.md))",
                     "and the process that held has ended",
                     "So `hold-store` fires on such a hold only where the owner binary, which does not ship on this "
                     "tree ([RB-activation](RB-activation.md)), publishes the refused attempt in a status of its own",
                     "Until it does, the host's reports hold no entry of the shard, as for an owner process that "
                     "stopped publishing",
                     "the host part's `producer.missing` counts the volume (`producer-missing`)",
                     "the shard's row reads class `silent` (`shard-silent`), both on the telemetry route",
                     "Step S1's precondition then has no entry to read",
                     "One cause has a source outside the report, the read of the writer principal's denied calls, "
                     "which is `TBD - BLOCKS EXECUTION`"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        check = self.step("RB-blocker.md", "S1")
        for mark in ("**Precondition:** `entries.recovery.store` names a class other than `unknown`.",
                     "the read of that principal's denied calls is `TBD - BLOCKS EXECUTION`"):
            with self.subTest("step S1", mark=mark):
                self.assertIn(mark, check)
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/recover.rs", "entry.held_restart().then(|| Status {"),
                           ("failover/report.rs", "Some(RecoveryNext::Hold),\n                Some(StoreClass::"
                            "Unknown),\n            )\n    }"),
                           ("host/exit.rs", "Self::Stopped | Self::Rerun(_) | Self::Held { .. } | Self::Deposed | "
                            "Self::Fault(_) => {\n                false"),
                           ("host/agent.rs", "fn own_entry(status: &Status) -> Option<VolumeEntry> {\n        let "
                            "entry = status.entry?;"),
                           ("host/agent.rs", "producer_missing(owned.iter().map(|&(shard, volume)| {\n"
                            "                (entries.iter()).any(|entry| {"),
                           ("failover/report/status/build.rs", "entry.map_or(Class::Silent, |(_, entry)| "
                            "entry_class(entry))")):
            with self.subTest("the code the section is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))
        rows = {row["id"]: row for row in json.loads((ROOT / ALARMS).read_text(encoding="utf-8"))["rows"]}
        page = rows["hold-store"]
        with self.subTest("the page reads the entry's recovery part"):
            self.assertEqual((page["source"], page["signal"], page["where"]),
                             ("report", "entries.recovery.store", [{"field": "entries.recovery.next", "in": ["hold"]}]))
            self.assertTrue({"refused", "unavailable"} <= set(page["condition"]["values"]))
            self.assertNotIn("unknown", page["condition"]["values"])
        for name, signal in (("producer-missing", "producer.missing"), ("shard-silent", "zones.classes.silent")):
            with self.subTest("the rows that show the hold", row=name):
                self.assertEqual((rows[name]["signal"], rows[name]["route"]), (signal, "telemetry"))

    def test_a_committed_store_hold_says_when_an_entry_the_agent_took_before_the_hold_leaves_the_reports(self):
        # The agent keeps one status a volume, whichever incarnation published it, and seals an entry for each fresh
        # kept status that carries one. So an entry the agent took before a hold that ended `Exit::Held` stays in the
        # reports until a later status of the volume replaces the kept one, or until the kept status is `STALE_US`
        # past its arrival. An incarnation's `Starting` status holds no entry: the held incarnation's replaces an
        # earlier incarnation's status, and the rerun's replaces one the held incarnation published behind its own.
        # While the entry seals, the producer-missing gauge leaves the volume uncounted and the shard's row reads
        # the owner's entry. The section says so before step S1, so an operator does not read the two telemetry
        # rows' delay as a deviation.
        text = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        found = re.search(r"^## A restart held on a store error\n.*?(?=^### Step S1: )", text, re.M | re.S)
        assert found is not None
        section = " ".join(found.group().split())
        for mark in ("An entry of the shard that the agent took before the hold leaves the reports first",
                     "The agent keeps the last status it took of a volume, whichever incarnation published it, and "
                     "seals that status's entry until a later status of the volume replaces it (`receive` in "
                     "`host/agent.rs`) or until the status is `STALE_US`, three status periods, past its arrival "
                     "(`fresh_at`)",
                     "An incarnation's `Starting` status, which its starter publishes before the recovery runs "
                     "(`recover` in `host/recover.rs`), holds no entry for the agent to seal (`Status::idle`; "
                     "`own_entry`)",
                     "the held incarnation's replaces an earlier incarnation's status, and the rerun's replaces a "
                     "status the held incarnation published behind its own",
                     "While the agent seals the entry, `producer.missing` leaves the volume uncounted unless the "
                     "entry's phase is `Standby` (`seal`)",
                     "the shard's row reads the class of the owner's entry at the record's tenure (`class` in "
                     "`failover/report/status/build.rs`)",
                     "so both rows show the hold only once that entry has left"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        with self.subTest("the section narrows the entry to no one incarnation"):
            self.assertNotIn("An entry of the shard that an earlier incarnation published", section)
        with self.subTest("the entry's leaving stands between the two rows and step S1's read"):
            marks = [section.find(mark) for mark in ("both on the telemetry route", "leaves the reports first",
                                                     "Step S1's precondition then has no entry to read")]
            self.assertEqual(marks, sorted(marks))
            self.assertNotIn(-1, marks)
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/agent.rs", "Some(kept) => *kept = received,"),
                           ("host/agent.rs", "let older = newest.is_some_and(|at| status.incarnation < "
                            "self.newest[at].1);"),
                           ("host/agent.rs", "pub const STALE_US: u64 = 3 * STATUS_US;"),
                           ("host/agent.rs", "fn fresh_at(&self, now: u64) -> bool {\n        "
                            "now.saturating_sub(self.at) <= STALE_US"),
                           ("host/agent.rs", "(self.fresh(now).filter(|status| !Self::final_held(status)))"),
                           ("host/agent.rs", "fn own_entry(status: &Status) -> Option<VolumeEntry> {\n        let "
                            "entry = status.entry?;"),
                           ("host/agent.rs", "&& entry.phase != Some(Phase::Standby)\n                        "
                            "&& !entry.held_restart()"),
                           ("host/recover.rs", "/// The caller publishes the incarnation's `Starting` status before "
                            "this call (STARTING-ORDER in [`super`])."),
                           ("host/link.rs", "pub fn idle(shard: Shard, volume: VolumeId, (pid, incarnation): Run, "
                            "phase: Phase) -> Self {"),
                           ("host/link.rs", "            pending: 0,\n            entry: None,\n            ended: "
                            "None,\n        }\n    }\n\n    /// `parked` preserves"),
                           ("failover/report/status/build.rs", "let entry = records.entries.iter().find(|(host, _)| "
                            "*host == owner);")):
            with self.subTest("the code the sentences are written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_a_committed_store_hold_names_a_source_outside_the_report_for_a_denied_write_alone(self):
        # A hold of the section that ended `Exit::Held` has no entry, so no report names its class. The read of the
        # writer principal's denied calls shows a write of the restart that the store denied, which is class
        # `refused`, and step S1 admits the hold by that call. A denied read shows there too and is no evidence of
        # a refused write: the client reads every failed read `unavailable`. The store route's rows do not show the
        # restart's attempt either: its report rows read an entry of the shard, and its status rows read the
        # reconciler's own client and survey. So the section gives the denied write its source and sends every
        # other entryless hold to the telemetry guide.
        text = (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8")
        found = re.search(r"^## A restart held on a store error\n.*?(?=^### Step S1: )", text, re.M | re.S)
        assert found is not None
        section = " ".join(found.group().split())
        for mark in ("Step S1's precondition then has no entry to read, and no report names the hold's class",
                     "One cause has a source outside the report, the read of the writer principal's denied calls, "
                     "which is `TBD - BLOCKS EXECUTION`",
                     "It shows a write of the restart that the store denied, for a bump a denied write under the "
                     "shard record's key `shard#<shard>` (`text` in `storage/store/dynamo.rs`), and that write's "
                     "class is `refused` (`Refusal::Denied`; `classify`)",
                     "step S1 admits the hold by that call",
                     "A denied read shows in the same read and is no evidence of a refused write: the client reads "
                     "every failed read `unavailable`, denied or not (`read`)",
                     "A hold with no denied write of its restart has no source for its class",
                     "The store route's rows do not show it: its report rows read an entry of the shard, and its "
                     "status rows read the reconciler's own store reads (`store-unread`)",
                     "For such a hold the two telemetry rows are the only signal: follow "
                     "[RB-route-telemetry](RB-route-telemetry.md) from them, and take no class on a guess"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        for gone in ("the operator takes the class from outside the report",
                     "step S1 then goes on at `refused`",
                     "as a read that returned no value, leaves no denied call"):
            with self.subTest("the section holds no sentence the code does not bear", gone=gone):
                self.assertNotIn(gone, section)
        check = self.step("RB-blocker.md", "S1")
        for mark in ("**Precondition:** `entries.recovery.store` names a class other than `unknown`. A hold with no "
                     "entry meets it by a denied write of its restart in the read of the writer principal's denied "
                     "calls, which is `TBD - BLOCKS EXECUTION`: the class is then `refused`.",
                     "**Target proof:** the class and the shard; for a hold with no entry, the denied call's key, "
                     "which names the shard.",
                     "Escalate to `{escalation_store}` with the record, the class and, for a hold with no entry, "
                     "the denied call.",
                     "**Evidence:** the store class and its source, the entry or, for a hold with no entry, the "
                     "denied call with its key and time; the store route's rows.",
                     "`unavailable` (a read returned no value)",
                     "`refused` (a write did not commit): the label covers a condition that did not hold, a rejected "
                     "request and a denied principal"):
            with self.subTest("step S1 admits the denied write and keeps its classes", mark=mark):
                self.assertIn(mark, check)
        rows = json.loads((ROOT / ALARMS).read_text(encoding="utf-8"))["rows"]
        store = {row["id"]: (row["source"], row["signal"]) for row in rows if row["route"] == "store"}
        with self.subTest("the store route's report rows read an entry and its status rows the reconciler"):
            self.assertEqual(sorted(name for name, (source, _) in store.items() if source == "report"),
                             ["coverage-saturated", "hold-store", "mutation-backlog-full", "store-instance-change",
                              "store-regression", "store-unknown-rate"])
            self.assertEqual({source for source, _ in store.values()}, {"report", "status"})
            for name, (source, signal) in store.items():
                if source == "report":
                    self.assertTrue(signal.startswith("entries."), (name, signal))
            # Every status row of the catalog reads `zones.`, the rows the loop builds from host entries among them
            # (`shard-silent`, `shard-blocked`), so the four signals are compared whole: the blocker the survey
            # raises on its own failed read, and the reconciler's own client's alarm and outcomes.
            self.assertEqual({name: signal for name, (source, signal) in store.items() if source == "status"},
                             {"store-unread": "zones.blockers.store-unavailable",
                              "store-regression-reconciler": "zones.store.alarm",
                              "store-instance-change-reconciler": "zones.store.alarm",
                              "store-unknown-rate-reconciler": "zones.store.outcomes.unknown"})
        with self.subTest("the two telemetry rows name the telemetry guide"):
            self.assertEqual({row["runbook"] for row in rows if row["id"] in ("producer-missing", "shard-silent")},
                             {"RB-route-telemetry"})
        host = ROOT / "crates/kestrike/src"
        for path, code in (("storage/store/dynamo.rs", '"AccessDeniedException" => Outcome::NotCommitted('
                            "Refusal::Denied),"),
                           ("storage/store/dynamo.rs", "_ => Outcome::Unknown,"),
                           ("storage/store/dynamo.rs", "self.0.get(&text(key)).map_err(|_| Unavailable)"),
                           ("storage/store/dynamo.rs", "Err(Fault::Error(code)) => classify(&code),"),
                           ("storage/store/dynamo.rs", 'Key::Shard(shard) => format!("shard#{}", shard.get()),')):
            with self.subTest("the code the sentence is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_a_committed_hold_store_page_carries_the_store_holds_limit_wherever_a_held_exit_reaches_it(self):
        # `hold-store` reads a report entry's recovery part. A refused restart whose split ends `Exit::Held` ends the
        # process, and the host code hands over a final status for the unknown bump alone, so the page fires on such
        # a hold only as the store hold's section says. Three more sentences name the page for a hold that can end
        # `Exit::Held`: a failed restart bump (RB-store-degraded), a failed reread of the lineage arm and a coverage
        # refusal with a store error (RB-blocker). Each carries the limit and links the section, and none states
        # the page without it.
        def flat(name):
            return " ".join((ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8").split())
        limit = ("pages `hold-store` only where its entry reaches a report: a hold that ended `Exit::Held` leaves the "
                 "host's reports none")
        link = "([the store hold](%s#a-restart-held-on-a-store-error))"
        for name, mark in (("RB-store-degraded.md", "A bump whose reply is unknown pages `unknown-recovery-write`; "
                            "a bump the store refused " + limit + " " + link % "RB-blocker.md" + "."),
                           ("RB-blocker.md", "a failed reread of the arm " + limit + " " + link % "" + ". Each "
                            "refusal of the arm consumed one `E`"),
                           ("RB-blocker.md", "A coverage refusal that carries a store error " + limit + " " +
                            link % "" + ".")):
            with self.subTest("the sentence carries the limit", name=name, mark=mark[:48]):
                self.assertIn(mark, flat(name))
        for name, bare in (("RB-store-degraded.md", "holds (`hold-store` or `unknown-recovery-write`)"),
                           ("RB-blocker.md", "a failed reread of the arm pages `hold-store`. "),
                           ("RB-blocker.md", "carries a store error pages `hold-store`: ")):
            with self.subTest("no sentence states the page without the limit", name=name, bare=bare):
                self.assertNotIn(bare, flat(name))
        # Step 3 of RB-store-degraded reads a restart that holds again from its entry and from the owners' counters.
        # One that ended `Exit::Held` on a class other than `unknown` has neither, so the step's Deviation says
        # where it shows.
        again = self.step("RB-store-degraded.md", 3).partition("- **Deviation:**")[2].partition("- **Retry")[0]
        with self.subTest("step 3 of RB-store-degraded names a restart that holds again with no entry"):
            self.assertIn("A restart still holds on any other store class: open [RB-blocker]"
                          "(RB-blocker.md#a-restart-held-on-a-store-error), whose section excludes `unknown`. A "
                          "restart that holds again on such a class and ended `Exit::Held` leaves the host's "
                          "reports no entry, so neither that field nor this step's counters show it: its signals "
                          "are `producer-missing` and `shard-silent` for its volume, or a denied write of its "
                          "restart, as [the store hold](RB-blocker.md#a-restart-held-on-a-store-error) says.",
                          again)
        with self.subTest("the section the three link"):
            self.assertIn("\n## A restart held on a store error\n",
                          (ROOT / rd.RUNBOOKS / "RB-blocker.md").read_text(encoding="utf-8"))
            self.assertIn("RB-store-degraded", package(LIVE["gamedays"], "GD-6")["runbooks"])
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/recover.rs", "(None, Some(recovery)) => Exit::Held { recovery },"),
                           ("host/recover.rs", "Coverage::Sequence => split(refused),\n        },\n        _ => "
                            "split(refused),"),
                           ("host/recover.rs", "FenceRefused::Fence(Withdraw::Store(_) | Withdraw::NoPage { .. } | "
                            "Withdraw::Unpaired)"),
                           ("failover/restart.rs", ".map_err(|error| Check::Lineage(Lineage::Reread(error)))?"),
                           ("host/exit.rs", "Self::Stopped | Self::Rerun(_) | Self::Held { .. } | Self::Deposed | "
                            "Self::Fault(_) => {\n                false"),
                           ("host/recover.rs", "entry.held_restart().then(|| Status {")):
            with self.subTest("the code the limit is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_a_committed_outcome_covers_every_end_its_steps_allow(self):
        def rows(name):
            text = (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8")
            found = []
            for row in ("Outcome", "Verification"):
                match = re.search(rf"^\| {row} \|.*$", text, re.M)
                assert match is not None, (name, row)
                found.append(match.group())
            return found
        outcome, verification = rows("RB-rollback.md")
        self.assertIn("step 1's comparison fails", outcome)
        self.assertIn("no rollback command was sent", verification)
        ran = ("list of the builds that ran against `{store_table}` shows a build that declares writes of volume "
               "format 4 while the earlier artifact")
        self.assertIn(ran, outcome)
        self.assertIn(ran, verification)
        # A create this build began can wait under an earlier artifact that names no shard: step 1 records the
        # row, and the code the sentence is written from refuses the named record and waits.
        waits = self.step("RB-rollback.md", 1).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("reads volume format 4 and names no shard passes this step",
                     "reads `Replacing` with `phase` `Issued`, record the row", "roll forward"):
            self.assertIn(mark, " ".join(waits.split()))
        failover = ROOT / "crates/kestrike/src/failover"
        for path, code in (("reconcile.rs", "if *held.value() != unnamed {\n                    "
                            "return Err(ReconcileError::Conflict);"),
                           ("zone_loop/actuate.rs", "| ReconcileError::Conflict => Verdict::Wait(Reason::Moved),")):
            with self.subTest("the code the wait is written from", path=path, code=code):
                self.assertIn(code, (failover / path).read_text(encoding="utf-8"))
        outcome, verification = rows("RB-host-replacement.md")
        self.assertIn("is eligible capacity of the zone", outcome)
        self.assertNotIn("its replacement takes roles", outcome)
        self.assertIn("where enrollment gave it a role", verification)
        zone = ("`live` under `verdicts` equals the number of hosts of this zone that `{directory_file}` lists short "
                "of `retired`")
        for mark in ("reads `active` in `{directory_file}`", "its instance reads running", zone,
                     "at or above `MIN_ERA`"):
            self.assertIn(mark, verification)
        self.assertNotIn("`conflict` and `unknown` at 0", verification)
        capacity = self.capacity()
        for mark in (zone, "a count of `conflict` and `unknown` at 0 does not show it",
                     "the loop's fresh window (`report_period_us` times `fresh_periods` of `{config}`"):
            self.assertIn(mark, capacity)
        outcome, verification = rows("RB-handoff.md")
        self.assertIn("restarted once on its own tenure", outcome)
        for mark in ("at a higher attempt counter", "restarted once on its own tenure"):
            self.assertIn(mark, verification)
        compare = self.step("RB-zone-return.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("Before the first batch", "In the repetition before a later batch"):
            self.assertIn(mark, compare)

    def test_a_committed_return_accepts_only_a_takeover_that_serves_and_a_cap_raise_names_a_masked_blocker(self):
        start = self.step("RB-zone-return.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("`entries.recovery.outcome` `completed`", "`entries.serving` `serving`",
                     "is no accepted takeover", "[RB-blocker](RB-blocker.md)"):
            self.assertIn(mark, start)
        verify = self.step("RB-zone-return.md", 4)
        holds = verify.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("every owner entry of the batch reads `entries.recovery.outcome` `completed`",
                     "`entries.serving` `serving`", "carries its load time `entries.times.loaded_us`"):
            self.assertIn(mark, holds)
        short = verify.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("An owner entry short of a completed recovery and `serving`", short)
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        rows = {}
        for row in ("Outcome", "Verification", "Required access"):
            match = re.search(rf"^\| {row} \|.*$", census, re.M)
            assert match is not None, row
            rows[row] = match.group()
        self.assertIn("another blocker that the full census had masked", rows["Verification"])
        self.assertIn("reads that blocker", rows["Outcome"])
        for mark in ("each command's decision", "the gate's unreleased actions", rd.TBD):
            self.assertIn(mark, rows["Required access"])
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("names `CensusFull` before it tries a candidate", "the raise is irreversible"):
            self.assertIn(mark, raised)

    def census_row(self, name):
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        row = re.search(rf"^\| {name} \|.*$", census, re.M)
        assert row is not None, name
        return row.group()

    def test_a_committed_cap_raise_proves_the_directory_file_by_its_time_its_version_and_no_refusal(self):
        proof = self.step("RB-census.md", 3).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("`observed_at_us` is later than the last modification of `{directory_file}`",
                     "its `directory_version` is non-null and equals the file's `version`",
                     "no shard reads `Unobserved` with source `Succession` or `Directory`"):
            self.assertIn(mark, proof)
        failed = self.step("RB-census.md", 3).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("The directory proof fails: stop.",
                     "Where `directory_version` reads null, or a shard reads `Unobserved` with source `Succession` "
                     "or `Directory`, the tick refused the file: follow the rule of "
                     "[editing the directory file](README.md#editing-the-directory-file) for a refused file first",
                     "Where the document is older than the file's last modification, or reads another "
                     "`directory_version` than the file's `version`, the next tick rereads the file: read the proof "
                     "again on its document"):
            self.assertIn(mark, failed)
        self.assertIn("`{directory_file}`, its modification time and its `version` for the target proof",
                      self.census_row("Required access"))

    def test_a_committed_cap_raise_reads_the_gate_in_its_fields_form_and_takes_done_for_a_last_color_alone(self):
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("The check passes on `gate` null;",
                     "on `gate.state` `Idle`, which the gate gives only while no wave is installed and no action is "
                     "unreleased",
                     "on `gate.state` `Done` where the controller's record shows the installed color to be the last "
                     "of its release's color order and no action is unreleased",
                     "never reads `Idle` again in that process",
                     "a `Done` of a release with a color left is a wave in flight, as is `Admitting` or `Verifying`",
                     "`Held` and `Halted` do not show whether a wave is installed, and the restart drops a latched "
                     "halt",
                     "return once `gate.state` reads `Idle`, or `Done` for the release's last color"):
            self.assertIn(mark, raised)
        self.assertNotIn("`idle`", raised)
        self.assertIn("and of the installed release's color order and its colors done: `" + rd.TBD,
                      self.census_row("Required access"))

    def test_a_committed_cap_raise_holds_the_controllers_dispatch_stopped_from_the_gate_check_to_the_restart(self):
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("That read holds for its tick alone",
                     "A `gate` that reads null needs no more: the loop then holds no deploy phase and refuses every "
                     "command",
                     "While `gate` reads non-null the loop accepts a controller's command at any time and decides it "
                     "on a later tick (`ZoneLoop::command`)",
                     "a `Start` sent after the read is either discarded undecided by the restart, or decided first, "
                     "and the restart then finds a wave in flight",
                     "Where the check passes on a non-null `gate`, stop the zone's deploy dispatch at the controller "
                     "with `{controller_stop}`, as [RB-emergency-stop](RB-emergency-stop.md) step 1 names it",
                     "take the check again on the document of a tick after the stop, with the decision read of "
                     "every command sent before the stop",
                     "Keep the dispatch stopped through the restart and resume it after the first document that "
                     "follows",
                     "Where the second check does not pass, a command went out ahead of the stop: this step has "
                     "sent no `Abandon`, so resume the dispatch, stop here"):
            self.assertIn(mark, raised)
        stop = self.step("RB-emergency-stop.md", 1).partition("**Action:**")[2].partition("- **Expected")[0]
        self.assertIn("stop the zone's deploy dispatch at the deployment controller", stop)
        self.assertIn("with `{controller_stop}`, the controller's command the operator file names", stop)
        self.assertIn("where that check passes on a non-null `gate`, the controller's stop of the zone's deploy "
                      "dispatch, `{controller_stop}`, and its resume", self.census_row("Required access"))

    def test_a_committed_census_read_takes_each_shards_owner_and_need_from_its_records(self):
        confirm = self.step("RB-census.md", 2)
        action = confirm.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("read the shard record `shard#<shard>` and the record of its active volume",
                     "(README.md#reading-a-store-record)",
                     "The shard record names the owner; the row does not",
                     "A `NoCandidate` row prints a null `target` and no `need`",
                     "An `Enrolling` row with `CensusFull` prints `need` `Standby`",
                     "holds another tenure than the record's and can name an earlier owner",
                     "Take a `NoCandidate` row's need from the two records as the `need-fresh` row of "
                     "[RB-route-standby-capacity](RB-route-standby-capacity.md) takes it",
                     "read the owner entry of the owner the record names"):
            self.assertIn(mark, action)
        guide = (ROOT / rd.RUNBOOKS / "RB-route-standby-capacity.md").read_text(encoding="utf-8")
        row = re.search(r"^\| `need-fresh` \|.*$", guide, re.M)
        assert row is not None
        self.assertIn("take the need as `need_of` does", row.group())
        deviation = confirm.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("an owner does not serve and the shard's need is not fresh: open [RB-blocker](RB-blocker.md)",
                     "A row the records leave undecided between the two needs is recorded undecided",
                     "where its owner does not serve, open [RB-blocker](RB-blocker.md) for it as well"):
            self.assertIn(mark, deviation)
        self.assertIn("`{store_read_role}` (the census read of step 1 and the shard and volume records of step 2)",
                      self.census_row("Required access"))

    def test_a_committed_census_read_takes_the_owner_entry_at_the_records_volume_and_tenure(self):
        action = self.step("RB-census.md", 2).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("A report holds one entry for each volume",
                     "take the entry whose `entries.shard` is the shard, whose `entries.volume` is the record's "
                     "active volume and whose `entries.tenure` reads the record's `(g, 2E)`",
                     "that entry reads `entries.serving` `serving`",
                     "One host's report can hold an entry of an earlier tenure of the shard beside it, on another "
                     "volume, and that entry can still read `serving`",
                     "it does not show that the record's owner serves",
                     "Where the report holds no entry at the record's volume and tenure, or that entry reads "
                     "another state, read the owner as not serving"):
            self.assertIn(mark, action)
        self.assertNotIn("(README.md#reading-a-host-report)): `entries.serving` `serving`", action)
        guide = (ROOT / rd.RUNBOOKS / "RB-route-ownership.md").read_text(encoding="utf-8")
        self.assertIsNotNone(re.search(r"^\| `stale-serving` \|", guide, re.M))

    def test_a_committed_cap_raise_admits_a_full_census_under_a_null_cap_below_and_passes_unlisted_entries(self):
        census = " ".join((ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8").split())
        code = census.partition("## What the code does")[2].partition("### Step 1:")[0]
        for mark in ("The cap counts every entry of the census",
                     "A later directory may leave a shard out",
                     "The survey reads the records of listed shards alone",
                     "Each tick that plans steps gives one of them a release, as the plan's last step",
                     "the entries taking turns in shard order by the tick number",
                     "(DIRECTORY-SCOPE, `Zone::release_outside` in `failover/zone_loop/plan.rs`)",
                     "behind the steps of the listed shards and the retirement of displaced volumes, on a write "
                     "they leave (`ZoneLoop::actuate` in `failover/zone_loop/actuate.rs`)",
                     "For a shard record of shared reach the release drops the entry exactly where "
                     "`Census::released` does",
                     "beside a shard record of single reach (`Reach::Instance` or `Reach::Attached`), which "
                     "`Reconciler::release` refuses with `SingleReach`",
                     "while its shard's record names a standby or holds the entry's `(g, owner, E)`",
                     "or while its host, another host than the owner, holds a live attach of the record's active "
                     "volume and does not read lost",
                     f"On this tree the release takes `StandbyGate`, so no process runs it (`{rd.TBD}`)",
                     "a shard the directory lists reads `CensusFull` under a cap at or above the directory's shard "
                     "count only while such entries hold places",
                     "they number `census` less the shard rows that print a `target`"):
            self.assertIn(mark, code)
        raised = self.step("RB-census.md", 3)
        before = raised.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("the cap is below the directory's shard count, which `cap_below` shows by reading non-null",
                     "or `census` reads at least `cap` and a shard row reads `CensusFull`;"):
            self.assertIn(mark, before)
        self.assertNotIn("by the owner's decision", before)
        action = raised.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("Where `cap_below` reads null and the census is full",
                     "removing the field gives the directory's shard count again and leaves the census full",
                     "Set the explicit value in both cases",
                     "Whatever `cap_below` reads, the new value is at least the directory's shard count plus the "
                     "entries of shards the directory does not list",
                     "The cap counts every entry, those among them (What the code does). `census` less the shard "
                     "rows that print a `target` is the number of all unlisted entries, those the census's own "
                     "rule frees included",
                     "it bounds the kept ones from above and does not count them",
                     "that the census keeps",
                     "An unlisted entry beside a shard record of shared reach that the rule frees is no reason for a raise",
                     "Each tick that plans steps gives one unlisted entry a release step, and the turns run over "
                     "every unlisted entry in shard order, the kept ones included",
                     "over an unchanged census, `n` such ticks in a row give each of `n` unlisted entries one turn "
                     "(`Zone::release_outside` in `failover/zone_loop/plan.rs`)",
                     "A turn on an entry of a shared-reach shard that the rule frees drops it, on a write the listed "
                     "shards leave, and its place then admits a listed shard; a turn on a kept entry releases none, "
                     "and a turn on an entry beside a shard record of single reach is refused `SingleReach`",
                     "Read the census record and, for each unlisted entry, its shard record and that record's "
                     "active volume record, and count the entries the rule keeps",
                     "until the gate opens every unlisted entry stays, and the count is all of them",
                     "Under that value every shard the directory lists can hold an entry once the entries the rule "
                     "frees have left, so no order of admission and no later need leaves one of them refused",
                     "Where the cap is at or above the directory's shard count and the rule frees every unlisted "
                     "entry, do not raise it",
                     "Removing the field is enough only where no such entry stands",
                     "Where one does, the shard count falls short by their number",
                     "Under a non-null `cap_below` a raise to the shard count leaves up to that many listed shards "
                     "reading `CensusFull`",
                     "A kept entry stays until its shard's record changes or, where its host's live attach of the "
                     "record's active volume is what keeps it, until that attach ends or the loop reads the host "
                     "lost",
                     "the release counts a host it reads lost as holding no live attach (`Reconciler::release`, "
                     "with the loss evidence of `Tick::lost` in `failover/zone_loop/actuate.rs`)",
                     "No operator act of this runbook moves any of the three",
                     "this raise is irreversible"):
            self.assertIn(mark, action)
        for gone in ("No rule releases such an entry", "no rule releases it",
                     "the plan releases an entry only of a shard the directory lists",
                     "and they number `census` less the shard rows that print a `target`. An unlisted",
                     "the plan releases one such entry on each tick that plans steps",
                     "A kept entry stays until its shard's record or its host's attach changes"):
            self.assertNotIn(gone, census)

    def test_a_committed_census_runbook_applies_to_a_full_census_under_a_null_cap_below(self):
        applies = self.census_row("Applies to / excludes")
        for mark in ("A zone whose standby census lists `population_cap` shards;",
                     "a configured cap below the zone's shard count;",
                     "a census that is full under a cap at or above the directory's shard count, where `cap_below` "
                     "reads null because entries of shards the directory does not list hold places (step 3)",
                     "Excludes a shard with a slot that cannot attach ([RB-attach-slots](RB-attach-slots.md))"):
            self.assertIn(mark, applies)

    def test_a_committed_cap_raise_takes_no_value_below_a_place_for_every_listed_shard(self):
        raised = self.step("RB-census.md", 3)
        action = raised.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("This step takes no smaller value, because the operator cannot fix which shards a smaller one "
                     "admits",
                     "the plan takes the shards that have no census entry in its own order: a fresh need first, "
                     "then the longer `exposure_us`, then the owner with more shards past `E = 0` that lack a "
                     "live named standby whose pair is enrolled, then the lower shard number",
                     "Each one whose candidate passes the planner's other checks takes a place, until the census "
                     "reaches the cap (`plan` and `Zone::admit` in `failover/zone_loop/plan.rs`)",
                     "A shard that comes to need a standby between the approver's read and the restart, or after "
                     "it, takes its turn in that order, a fresh need ahead of every row read before",
                     "the order holds no place for a start that opens a new attach",
                     "in a tick where the attach window is spent (`attach_starts_per_window` new starts within "
                     "`attach_window_us`, 16 within 600 s by default), or where `holds.operator` or "
                     "`holds.zone_host` reads true, the plan passes that start over and counts no place for it",
                     "a later row whose candidate holds a live attach of its active volume takes the place",
                     "No status field names that limit",
                     "A smaller value can so admit an entry nobody agreed to and leave an intended shard refused, "
                     "with `census-refused-full` still firing",
                     "A cap the owner keeps below the shard count is step 4's"):
            self.assertIn(mark, action)
        for gone in ("smaller raise", "the raise is sized for", "the raise is meant to help"):
            self.assertNotIn(gone, raised)
        before = raised.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("the census entries it admits, which can be one for every shard the directory lists (Action) "
                     "and which a later lower cap leaves listed",
                     "read them first for each shard row that reads `CensusFull`"):
            self.assertIn(mark, before)
        self.assertIn("A cap raise (step 3): `census-refused-full` and `census-cap-below-shards` stop;",
                      self.census_row("Verification"))
        kept = self.step("RB-census.md", 4)
        self.assertIn("the owner keeps a cap below the shard count",
                      kept.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        self.assertIn("`census-cap-below-shards` keeps firing while it holds",
                      kept.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])

    def test_a_committed_cap_raise_stops_before_the_edit_where_it_needs_a_cap_above_4096(self):
        raised = self.step("RB-census.md", 3)
        action = raised.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("A census holds at most 4096 entries, and the service refuses a `population_cap` above 4096",
                     "it exits 2 at its start, and the unit starts it again after no exit of 2, so the zone has no "
                     "reconciler until the previous file is back",
                     "(`MAX_SLOTS` in `failover/standbys.rs`, `ZoneConfig::validate`;",
                     "(../../agents/reconciler.md#deployment)",
                     "Where the value this step needs is above 4096, as it is once the directory's shard count and "
                     "the unlisted entries the census keeps pass it together, stop before the edit and escalate to "
                     "`{escalation_owner}`",
                     "no cap then admits every listed shard until one of those entries leaves by the census's own "
                     "rule"):
            self.assertIn(mark, action)
        holds = raised.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("the new value is above 0 and at most 4096 (`ZoneConfig::validate`)", holds)
        guide = (ROOT / "docs/agents/reconciler.md").read_text(encoding="utf-8")
        deployment = " ".join(guide.partition("\n## Deployment\n")[2].split())
        self.assertIn("The unit restarts the service after every exit except 2, 3 and 4", deployment)
        unit = (ROOT / "crates/kestrike-reconciler/kestrike-reconciler.service").read_text(encoding="utf-8")
        self.assertIn("RestartPreventExitStatus=2 3 4", unit)

    def test_a_committed_cap_raise_reads_placement_for_a_standby_need_alone_and_declares_the_capacity_reads(self):
        self.assertIn(" 4. sits in another partition and another color than the owner", self.capacity())
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("as the capacity proof of [RB-host-replacement](RB-host-replacement.md"
                     "#the-capacity-proof-of-step-4) lists them",
                     "Item 4 holds for a standby need alone",
                     "for a shard whose need is fresh, count a candidate in any partition and color",
                     "where the record of a shard with no census entry names a standby that holds a live attach of "
                     "the active volume, that host is the shard's one candidate until the loop reads it lost",
                     "in any partition and color and also where the directory reads it `draining`",
                     "count no other host for it"):
            self.assertIn(mark, raised)
        access = self.census_row("Required access")
        for mark in ("for step 3's read of the planner's other checks, what the capacity proof of "
                     "[RB-host-replacement](RB-host-replacement.md#the-capacity-proof-of-step-4) reads",
                     "the content of `{directory_file}`",
                     "`{store_read_role}` for the shard, volume and census records and the replacement receipts",
                     "`{report_viewer}` for the candidates' reports",
                     "`{ec2_read_role}` for its instance and attachment reads"):
            self.assertIn(mark, access)

    def test_a_committed_cap_raise_counts_a_named_standbys_roles_without_the_designation_it_converts(self):
        capacity = self.capacity()
        for mark in (" 6. has role room", "fewer roles in all than the directory's `host_roles_max`",
                     "one for each record that names it standby while the shard has no census entry or its entry "
                     "names another host"):
            self.assertIn(mark, capacity)
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("Item 6 counts one role less for that host",
                     "the reservation turns the record's designation of it for this shard into the census entry and "
                     "adds no role",
                     "leave that designation out of its roles in all",
                     "a host that stands at the directory's `host_roles_max` with it counted passes",
                     "(`Zone::roles` and `Zone::fits`)",
                     "Its standby roles are held to `standbys_per_host_max` as item 6 states, which counts no "
                     "designation of a shard without a census entry"):
            self.assertIn(mark, raised)

    def test_a_committed_census_runbook_reads_cap_below_as_null_or_the_cap_and_the_shard_count(self):
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        self.assertIn("`cap_below` reading non-null and `census-cap-below-shards` still firing",
                      self.census_row("Verification"))
        kept = self.step("RB-census.md", 4).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        self.assertIn("`cap_below` in the document, which reads non-null and names the cap and the shard count", kept)
        for form in ("`cap_below` reading true", "`cap_below` reads true", "`cap_below` holds"):
            self.assertNotIn(form, " ".join(census.split()))

    def test_a_committed_cap_raise_sends_a_masked_blocker_to_the_procedure_its_verification_row_names(self):
        outcome = self.census_row("Outcome")
        self.assertIn("the procedure the Verification row names for that blocker takes it from there", outcome)
        self.assertNotIn("RB-blocker.md", outcome)
        verification = self.census_row("Verification")
        for mark in ("`AttachClosed` to [RB-attach-slots](RB-attach-slots.md)",
                     "`DeviceFailureHold` to [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)",
                     "`ControlPlaneUnavailable` to [RB-control-plane](RB-control-plane.md)",
                     "every other one is an observation, recorded as the `no-standby-past-target` row of the "
                     "standby-capacity guide reads it ([RB-route-standby-capacity](RB-route-standby-capacity.md))"):
            self.assertIn(mark, verification)
        self.assertNotIn("RB-blocker.md", verification)

    def test_a_committed_cleanup_proves_an_untagged_retired_volume_by_the_scan(self):
        prove = self.step("RB-orphan-cleanup.md", 2)
        target = prove.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("A retired volume with no create-token tag has no token to read, and its proof needs none",
                     "every shard record and every receipt of the table"):
            self.assertIn(mark, target)
        self.assertNotIn("until a way to name its shard exists apart from the token", target)
        holds = prove.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("no receipt of the table records it", holds)
        delete = self.step("RB-orphan-cleanup.md", 5).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("its token tag value where it carries one", "for a tagged volume, the token as its client token"):
            self.assertIn(mark, delete)

    def test_a_committed_retirement_reads_the_shard_records_again_after_the_hosts_processes_stop(self):
        action = self.step("RB-host-replacement.md", 4).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        order = [action.find(mark) for mark in ("stop the old host's owner and standby processes",
                                                "read every shard record of the zone again",
                                                "set the old host `retired`")]
        self.assertEqual(order, sorted(set(order) - {-1}))

    def test_a_committed_host_change_verifies_every_host_it_starts_and_keeps_a_retired_host_stopped(self):
        retire = self.step("RB-host-replacement.md", 4)
        before = retire.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("its reports issued after step 3 are accepted under the report key step 3 wrote",
                     "Its verdict reads live", "In a replacement,",
                     "In a decommission with no replacement, step 3 is skipped",
                     "no unreleased handoff whose target is the old host"):
            self.assertIn(mark, before)
        self.assertIn("keep them stopped", retire.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])
        verify = self.step("RB-zone-return.md", 4)
        self.assertIn("every host of the batch", verify.partition("**Target proof:**")[2].partition("- **Action:**")[0])
        action = verify.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("aws ec2 describe-instance-status", "a report issued after its start"):
            self.assertIn(mark, action)

    def test_a_committed_orphan_scan_lists_the_volumes_that_carry_no_create_token(self):
        action = self.step("RB-orphan-cleanup.md", 1).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("Name=tag-key,Values=kestrike:create-token", "without the tag filter",
                     "a shard's first volume carries no token", "whose record `volume#<volume id>` reads retired",
                     "recorded short of retired leaves the scan"):
            self.assertIn(mark, action)

    def test_a_committed_rollback_rehearsal_submits_the_incompatible_artifact_to_the_gate(self):
        text = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        rehearsal = " ".join(text.partition("## Rehearsal (game day GD-13)")[2].split())
        for mark in ("step 2", "`Refused(Incompatible)`", "no host restarts"):
            self.assertIn(mark, rehearsal)
        self.assertIn("[the rehearsal](#rehearsal-game-day-gd-13)", self.step("RB-rollback.md", 1))
        submitted = [e["id"] for e in LIVE["gamedays"]["entries"]
                     if "submit a rollback wave whose artifact cannot read" in e["injection"]["action"]]
        self.assertEqual(submitted, ["GD-13"])
        self.assertIn("RB-rollback", package(LIVE["gamedays"], "GD-13")["runbooks"])

    def test_a_committed_emergency_stop_holds_the_zones_dispatch_until_each_abandoned_action_is_accounted_for(self):
        abandon, account = self.step("RB-emergency-stop.md", 2), self.step("RB-emergency-stop.md", 4)
        self.assertIn("send `Abandon { id }` for each unreleased action", abandon)
        stop = self.step("RB-emergency-stop.md", 1).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        held = account.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for command in ("every color", "`Start`", "`Rollback`", "`Handoff`", "`Resume`", "no new authorization"):
            self.assertIn(command, stop)
            self.assertIn(command, held)
        close = self.step("RB-emergency-stop.md", 3)
        self.assertIn(rd.TBD, close.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])
        self.assertIn("step 4 follows step 2 and does not wait on this step", close)
        self.assertIn("whether or not step 3 ran", held)
        action = account.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("keep the dispatch stopped", "`entries.exit.operation`", "`resumed-*`",
                     "another generation or attempt counter", "serving at that tenure", "terminated",
                     "Elapsed time is no proof"):
            self.assertIn(mark, action)
        self.assertLess(action.find("Elapsed time is no proof"), action.find("Then choose"))
        self.assertIn(rd.TBD, account.partition("**Timeout:**")[2].partition("- **Deviation:**")[0])
        self.assertIn("keep the dispatch stopped and escalate",
                      account.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])
        for name in ("RB-wave.md", "RB-rollback.md", "RB-handoff.md"):
            row = re.search(r"^\| Entry conditions \|.*$", (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8"),
                            re.M)
            assert row is not None, name
            self.assertIn("[RB-emergency-stop](RB-emergency-stop.md) step 4", row.group(), name)

    def test_a_committed_emergency_stop_reads_the_authorizations_end_on_the_loops_clock_and_waits_out_its_abandons(
            self):
        # The gate compares `until_us` with the loop's clock. A wall-clock reading is far above it, and an abandon
        # sent on that reading goes out under a current authorization and frees a slot the wave fills again.
        status = (ROOT / "crates/kestrike-reconciler/src/status.rs").read_text(encoding="utf-8")
        for printed in ('"observed_us": context.now_us', '"observed_at_us": context.wall_us'):
            with self.subTest(printed):
                self.assertEqual(status.count(printed), 1, printed)
        lapse = self.step("RB-emergency-stop.md", 2)
        action = lapse.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        with self.subTest("the loop's clock is named ahead of the bound it is compared with"):
            self.assertIn("`observed_us` in `status.json`", action.partition("`until_us`")[0])
        for mark in ("`observed_at_us` is the wall clock", "no input of the gate",
                     "Once `observed_us` reads at or above the authorization's `until_us`"):
            with self.subTest(mark):
                self.assertIn(mark, action)
        timeout = lapse.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
        for mark in ("a document whose `observed_us` reads at or above `until_us`",
                     "one tick for the deploy phase that decides the abandons",
                     "one more for each repeat of the list read"):
            with self.subTest(mark):
                self.assertIn(mark, timeout)

    def test_a_committed_emergency_stop_blocks_on_the_controllers_stop_command(self):
        # No file of this tree holds the controller or its stop, so each place that rests on the stop carries the
        # marker the activation audit lists a step by.
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        row = re.search(r"^\| Required access \|.*$", stop, re.M)
        assert row is not None
        access = row.group().partition("`{deploy_controller}`")[2].partition("The control that closes")[0]
        for mark in ("`{controller_stop}`", rd.TBD, "(O-12)"):
            with self.subTest("Required access", mark=mark):
                self.assertIn(mark, access)
        halt = self.step("RB-emergency-stop.md", 1)
        action = halt.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        command = action.partition("`{controller_stop}`")[2].partition("Under the O-12 assumption")[0]
        for mark in (rd.TBD, "(O-12)", "`ZoneLoop::command`, has no production caller on this tree"):
            with self.subTest("step 1 Action", mark=mark):
                self.assertIn(mark, command)
        deviation = halt.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("step 1 Deviation"):
            self.assertIn("the operator file names no stop command", deviation)

    def test_a_committed_emergency_stop_reads_a_resumed_handoffs_retry_as_no_wave_admission(self):
        # Past the authorization's end the gate still admits the one retry of a handoff that resumed in place, so
        # step 2's Action names the states that retry shows.
        lapse = self.step("RB-emergency-stop.md", 2)
        action = lapse.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        # A document's `gate` stays the outcome of a phase before the end while no deploy phase runs, so the order
        # of the documents proves no phase past the end; the abandons rest on the clock alone.
        phase = action.partition("A document's `gate` is")[2].partition("The gate reads `Held` with reason")[0]
        for mark in ("the outcome of the last deploy phase that ran before its tick",
                     "a tick runs a deploy phase only inside a `ZoneLoop::actuate` call the loop accepts",
                     "leaves the earlier outcome in the documents that follow",
                     "only from a document that follows a deploy phase proved at or above `until_us`",
                     "`ZoneLoop::actuate` has no production caller on this tree", rd.TBD,
                     "The abandons below wait for no such proof"):
            with self.subTest("the document that shows a phase past the end", mark=mark):
                self.assertIn(mark, phase)
        with self.subTest("document order alone proves no phase past the end"):
            self.assertNotIn("judge the gate past the end from a later document", action)
        retry = action.partition("An unreleased handoff that resumed in place")[2].partition(
            "If the expiry cannot be proved")[0]
        for mark in ("`Gate::advance` runs `Gate::retry` ahead of its authorization check",
                     "`Held` with `Resumed`", "`Verifying` under a refusal the gate waits out",
                     "`Admitting` on the tick that admits the retry",
                     "an `Abandon` of the handoff it replaced abandons the retry"):
            with self.subTest("step 2 Action", mark=mark):
                self.assertIn(mark, retry)
        deviation = lapse.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        # No reading of the step excuses an admission past the end: the owner's entry keeps `resumed-*` until its
        # owner takes another request, and a `Handoff` command's admission shows no `Admitting`. So every action
        # admitted after the end escalates, the gate's own retry included, and the escalation's owner closes that one.
        for mark in ("an action is admitted after the authorization's end: escalate, whatever the action",
                     "One rule covers a restart of the release, the transfer of a `Handoff` command and the gate's "
                     "one retry",
                     "no reading of this step excuses it",
                     "until that owner takes another request",
                     "it cannot tell the retry from a wave admission under a renewed authorization",
                     "`{escalation_owner}` closes the escalation where the admitted action is the retry",
                     "only in a document that follows a deploy phase proved at or above `until_us`",
                     "where the proof cannot be had, escalate",
                     "A `Handoff` command's admission reads no `Admitting`",
                     "an action on the list whose `admitted_us` reads at or above `until_us`",
                     "the abandon does not replace the escalation"):
            with self.subTest("step 2 Deviation", mark=mark):
                self.assertIn(mark, deviation)
        for excuse in ("is no deviation", "unless", "is a `Handoff` command taken from the queue",
                       "in a later document than the one whose"):
            with self.subTest("step 2 Deviation excuses no admission", excuse=excuse):
                self.assertNotIn(excuse, deviation)
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", stop, re.M)
        assert verification is not None
        with self.subTest("Verification"):
            self.assertIn("whose ticks can read `Verifying` or `Admitting`",
                          verification.group().partition("the gate's own retry of a resumed handoff")[2])

    def test_a_committed_store_runbook_reads_a_failed_watermark_log_through_the_rerun_that_follows_it(self):
        # A completion that shows the store client withdrawn ends the incarnation `Rerun::Withdrawn`, and the next
        # incarnation opens an admitted client over the log as it stands. So the entry's alarm can read `clear`
        # again and the host can write again with nothing repaired, and steps L1 and L2 say so.
        read = self.step("RB-store-degraded.md", "L1")
        invariant = read.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        for mark in ("`Rerun::Withdrawn`", "next incarnation"):
            with self.subTest("step L1 Expected invariant", mark=mark):
                self.assertIn(mark, invariant)
        deviation = read.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("step L1 Deviation"):
            self.assertIn("reads `clear` on a later report", deviation)
        # The agent seals an entry only from a fresh status, so an ended process that nothing reruns leaves the
        # report with no entry for the volume, and the alarm, quiet on a missing entry, ends with no repair.
        for mark in ("A later report holds no entry for the volume", "`Agent::seal` in `host/agent.rs`",
                     "shows no repair of the log either"):
            with self.subTest("step L1 Deviation, the entry that left the report", mark=mark):
                self.assertIn(mark, deviation)
        with self.subTest("step L2 keeps no client withdrawn across a rerun"):
            self.assertNotIn("or the client stays withdrawn", self.step("RB-store-degraded.md", "L2"))
        text = (ROOT / rd.RUNBOOKS / "RB-store-degraded.md").read_text(encoding="utf-8")
        # A view's completion returns the exit its poll names ahead of the rerun, and such an exit can park the
        # process until a role read on the withdrawn client ends it. A client opens only over a log that reloads.
        section = text.partition("## A host owner's failed watermark log")[2].partition("### Step L1")[0]
        for mark in ("`viewed` in `host/duties.rs`", "`Rerun::Records`"):
            with self.subTest("the section, a view's completion whose poll names an exit", mark=mark):
                self.assertIn(mark, " ".join(section.split()))
        with self.subTest("step L1 Expected invariant, a view's completion whose poll names an exit"):
            self.assertIn("`Rerun::Records`", invariant)
        repair = self.step("RB-store-degraded.md", "L2")
        for part in (repair.partition("**Action:**")[2].partition("- **Expected invariant:**")[0],
                     repair.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]):
            with self.subTest("step L2 opens a client only where the log reloads", part=part[:40]):
                self.assertIn("where the log reloads", part)
        # A rerun's session comes from its own acknowledged write, so on the path where the entry reads `clear`
        # again the shard record can read otherwise than step L1 first read it. The Verification row asks for the
        # unchanged record under `log` alone, and under `clear` for the tenure and the `ver` that read found.
        verification = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verification is not None
        log = verification.group().partition("A host owner's failed watermark log (steps L1 and L2):")[2]
        kept, _, rerun = log.partition("; or the entry reads `clear` on a later report")
        with self.subTest("Verification, the record reads as step L1 read it under `log` alone"):
            self.assertIn("reads as step L1 read it", kept)
            self.assertNotIn("reads as step L1 read it;", rerun)
        for mark in ("the shard record's `ver` at that read are recorded with the escalation",
                     "`Rerun` in `host/exit.rs`", "the escalation is acknowledged"):
            with self.subTest("Verification, the rerun's branch", mark=mark):
                self.assertIn(mark, rerun)
        with self.subTest("Verification, the branch of an entry that left the report"):
            self.assertIn("; or a later report holds no entry for the volume, and the last report that held it",
                          rerun)

    def test_a_committed_activation_waits_for_a_retirement_that_proves_its_volume_is_its_shards(self):
        # `Reconciler::retire` and the third case of `retire_spare` judge the record of the one shard they are
        # given, so under a shard whose record does not name the volume they retire it, also where another shard's
        # record names it active. RB-activation holds the change that gives either step a production caller, the
        # standby gate's opening or an operator's retire command, until the steps prove the pairing from the
        # records. `add_spare` and `create_shard` take the pair on their caller's word and no gate either, so the
        # step holds a change that gives any of the four a caller outside the zone loop's actuation. The step is
        # held to the code it is written from and to every runbook act that drives one of the four. The names
        # `retire` and `create_shard` are also methods of the store client and of other types, so no count of a
        # name holds their callers: the inventory below holds `add_spare` and `retire_spare` alone.
        proof = self.step("RB-activation.md", 8)

        def field(name, then=None):
            rest = proof.partition(f"**{name}:**")[2]
            return rest.partition(f"- **{then}:**")[0] if then else rest

        with self.subTest("the step's name"):
            self.assertEqual(proof.partition(" - **Effect:** ")[0],
                             "### Step 8: A retirement proves that its volume is its shard's")
        with self.subTest("the step reads and changes nothing"):
            self.assertEqual(field("Effect", "Precondition").strip(), "READ-ONLY")
        marks = {
            ("Precondition", "Target proof"): (
                "the change gives `Reconciler::retire`, `Reconciler::retire_spare`, `Reconciler::add_spare` or "
                "`Reconciler::create_shard` a production caller",
                "None of the four takes a gate (`failover/reconcile.rs`), and each pairs a volume with a shard on "
                "its caller's word, so two changes do",
                "the one that opens the standby gate, under which the zone loop's actuation calls the first three",
                "one that gives any of the four a caller outside that actuation, whether or not it opens a gate",
                "An operator's retire command is such a caller, and so is a path of the service or a command that "
                "creates a shard.",
                "On this tree, outside the tests, the actuation is the one caller of the first three, and "
                "`create_shard` has none."),
            ("Target proof", "Action"): (
                "`retire` and `retire_spare` and the tests of their refusals in the change's tree",
                "`Reconciler::add_spare` and the flip (`Reconciler::flip`, `flip_to` and `flip_for`)",
                "each caller of `create_shard` that the change adds"),
            ("Action", "Expected invariant"): (
                "confirm that the proof of the pairing that #2588 asks for has landed",
                "`retire` and `retire_spare` refuse, before their first write, a volume that the store's records "
                "do not show to be the given shard's",
                f"On this tree neither does: `{rd.TBD}`",
                "takes the shard and the volume it acts on as separate inputs and judges the volume against that "
                "shard's record, so the caller supplies a volume the shard owns (the doc of `Reconciler`)",
                "A volume record names its shard where a replacement's create or a flip wrote it "
                "(SHARD-FROM-RECORDS), and neither `retire` nor `retire_spare` reads that name",
                "`retire` reads the volume record and the record of the shard it is given, and no other shard's",
                "For a volume short of retired it refuses `Named` where that record names the volume active or "
                "spare",
                "writes the volume's retired state where that record names it in no role",
                "`retire_spare` writes the same state in that case (its third case)",
                "a call that carries a shard whose record does not name the volume retires it, also where another "
                "shard's record names it active",
                "the test `retire_judges_only_the_shard_it_is_given` holds `retire` to that outcome",
                "A retired record stays retired (RETIRED-IS-FINAL)",
                "`Reconciler::add_spare` takes its volume on the same word of its caller",
                "the flip activates the spare that `add_spare` named",
                "they name and activate no volume that the records show under another shard",
                f"Three runbook acts drive `retire` for an operator, and each reads `{rd.TBD}`",
                "[RB-volume-unnamed step 3](RB-volume-unnamed.md#step-3-retire-the-stranded-volume), which names "
                "the same issue"),
            ("Expected invariant", "Timeout"): (
                "`retire` and `retire_spare` each refuse a volume under a shard that the records do not pair it "
                "with, and write nothing",
                "`add_spare` and the flip refuse a volume that the records show under another shard",
                "a test that fails without its refusal holds each of those four refusals",
                "no test holds a retirement under another shard as its expected outcome"),
            ("Deviation", "Retry or reconcile"): (
                "`retire`, `retire_spare`, `add_spare` or the flip still takes its caller's word for the shard, or "
                "a caller of `create_shard` names a volume that its flow did not provision: the gate stays closed, "
                "and no caller of an ungated pairing write outside the zone loop's actuation ships",),
            ("Evidence", None): (
                "the commit of the proof, the names of the tests that hold the refusals, what became of "
                "`retire_judges_only_the_shard_it_is_given`",
                "for a caller of `create_shard` the lines that provision the volume it names"),
        }
        for (name, then), clauses in marks.items():
            for mark in clauses:
                with self.subTest(name, mark=mark):
                    self.assertIn(mark, field(name, then))
        acts = []
        drives = re.compile(r"`Reconciler::(?:retire(?:_spare)?|add_spare|create_shard)[`(]")
        for path in sorted({e["file"] for e in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}):
            if path.endswith("/RB-activation.md"):
                continue
            for found in re.finditer(r"^### Step (\w+)[^\n]*\n.*?(?=^#|\Z)", committed(path), re.M | re.S):
                action = found.group().partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
                if drives.search(action):
                    acts.append((Path(path).name, found.group(1), rd.TBD in action))
        for spelling in ("`Reconciler::retire`", "`Reconciler::retire(shard, volume)`", "`Reconciler::retire_spare`",
                         "`Reconciler::retire_spare(shard, request)`", "`Reconciler::add_spare`",
                         "`Reconciler::add_spare(shard, target, &attached)`", "`Reconciler::create_shard`",
                         "`Reconciler::create_shard(record)`"):
            with self.subTest("the sweep reads an act of each of the four steps", spelling=spelling):
                self.assertRegex(spelling, drives)
        with self.subTest("the runbook acts that drive one of the four steps: three drive `retire`, each blocked"):
            self.assertEqual(acts, [("RB-orphan-cleanup.md", "4", True), ("RB-retirement.md", "6", True),
                                    ("RB-volume-unnamed.md", "3", True)])
        for name, number, _ in acts:
            with self.subTest("the step names the act", act=(name, number)):
                self.assertIn(f"[{name.removesuffix('.md')} step {number}]({name}#step-{number}-",
                              field("Action", "Expected invariant"))
        with self.subTest("no runbook act drives `add_spare` or `create_shard`"):
            self.assertIn("No runbook act drives `add_spare` or `create_shard`.", field("Action", "Expected invariant"))
        for mark in ("`Reconciler::create_shard` takes the active volume of the shard record it creates on its "
                     "caller's word as well, and reads no volume record",
                     "its caller runs it under the shard-provisioning principal, which cannot read one, so no proof "
                     "from the records can stand inside it",
                     "it relies on its caller to name a newly provisioned volume (ONE-TENURE-PER-VOLUME)",
                     "Where the change gives it a caller, confirm in the change that the caller names active only a "
                     "volume that its own flow provisioned.",
                     "`provision` and `record_attach`, the other two writes that take no gate, write a volume's own "
                     "record and name no shard."):
            with self.subTest("the step on a shard's creation", mark=mark):
                self.assertIn(mark, field("Action", "Expected invariant"))
        with self.subTest("the invariant of a shard's creation"):
            self.assertIn("a caller of `create_shard` that the change adds names active only a volume that its own "
                          "flow provisioned", field("Expected invariant", "Timeout"))
        with self.subTest("the stranded volume's act names the issue the step names"):
            self.assertIn("#2588 asks the product for a proof of that pairing inside `retire`",
                          self.step("RB-volume-unnamed.md", 3).partition("**Action:**")[2])
        reach = " ".join(committed(f"{rd.RUNBOOKS}README.md").partition("\n## Production reach on this tree\n")[2]
                         .partition("\n## ")[0].split())
        for mark in ("Four of the six writes that take no gate pair a volume with a shard on their caller's word: "
                     "`retire`, `retire_spare`, `add_spare` and `create_shard`.",
                     "For a step that drives one of them it is any change that gives that write a caller outside "
                     "the zone loop's actuation, an operator's retire command among them, whether or not it opens "
                     "a gate.",
                     "[RB-activation](RB-activation.md) lists the conditions each of those changes must meet",
                     "[step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards) holds "
                     "each such caller.",
                     "No step here drives `add_spare` or `create_shard`."):
            with self.subTest("the README sends a caller of an ungated pairing write to the step", mark=mark):
                self.assertIn(mark, reach)
        text = committed(f"{rd.RUNBOOKS}RB-activation.md")
        rows = {
            "Outcome": "before the change that opens the production gate, or that gives an ungated pairing write "
                       "a caller outside the zone loop's actuation (step 8), ships; or the gate stays closed and no "
                       "such caller ships",
            "Applies to / excludes": "and a change that gives an ungated pairing write a caller outside the zone "
                                     "loop's actuation, an operator's retire command among them. The ungated "
                                     "pairing writes are the four that take no gate and pair a volume with a shard "
                                     "on their caller's word: `Reconciler::retire`, `Reconciler::retire_spare`, "
                                     "`Reconciler::add_spare` and `Reconciler::create_shard` (step 8)",
            "Entry conditions": "A change that opens one of the gates, or that gives an ungated pairing write a "
                                "caller outside the zone loop's actuation, is proposed.",
            "Global abort": "the gate stays closed, and no caller of an ungated pairing write outside the zone "
                            "loop's actuation ships",
            "Highest effect and overlays": "(step 11, the decision to open the gate)",
            "Entry points": "A proposed gate-opening change, or a proposed caller of an ungated pairing write "
                            "outside the zone loop's actuation, an operator's retire command among them.",
            "Evidence": "The record of steps 1 to 11",
        }
        for name, mark in rows.items():
            row = re.search(rf"^\| {re.escape(name)} \|.*$", text, re.M)
            assert row is not None, name
            with self.subTest("the header", row=name):
                self.assertIn(mark, row.group())
        with self.subTest("the steps that read and change nothing"):
            self.assertIn("Steps 1 to 10 are READ-ONLY", " ".join(text.split()))
        with self.subTest("the steps, the decision last"):
            self.assertEqual(re.findall(r"^### Step (\w+): ", text, re.M), [str(n) for n in range(1, 12)])
        with self.subTest("the decision waits for the step"):
            decision = self.step("RB-activation.md", 11)
            self.assertTrue(decision.startswith("### Step 11: Decide "), decision[:40])
            self.assertIn("**Precondition:** steps 1 to 10 hold with evidence.", decision)

        def flat(path):
            return " ".join(committed(path).replace("///", " ").split())

        reconcile = flat("crates/kestrike/src/failover/reconcile.rs")
        for code in ("Each step takes the shard and the volume it acts on as separate inputs and judges the volume "
                     "against that shard's record, so the caller supplies a volume the shard owns.",
                     "- SHARD-FROM-RECORDS: the shard a volume record names is one its writing step read from a "
                     "record.",
                     "pub fn retire(&mut self, shard: Shard, volume: VolumeId) -> Result<Retired, ReconcileError> {",
                     "pub fn retire_spare( &mut self, shard: Shard, request: &Retirement, ) -> "
                     "Result<Retired, ReconcileError> {",
                     "if named(record.value(), volume) { return Err(ReconcileError::Named); } "
                     "self.write_retired(&read)?; self.settle_on(&record, volume) }",
                     "} else { record }; self.write_retired(&read)?; self.settle_on(&record, volume) }"):
            with self.subTest("the reconciler's code the step is written from", code=code):
                self.assertEqual(reconcile.count(code), 1)
        with self.subTest("`add_spare` takes no gate and its shard from its caller"):
            self.assertEqual(reconcile.count("pub fn add_spare( &mut self, shard: Shard, target: Target, attached: "
                                             "&AttachRecorded, ) -> Result<Read<ShardRecord>, ReconcileError> {"), 1)
            self.assertEqual(reconcile.count("pub struct AttachRecorded { volume: VolumeId, host: Host, }"), 1)
        with self.subTest("`create_shard` takes no gate and names its caller's volume"):
            self.assertEqual(reconcile.count("pub fn create_shard( &mut self, record: ShardRecord, ) -> "
                                             "Result<Read<ShardRecord>, ReconcileError> {"), 1)
            for code in ("The caller runs it under the shard-provisioning principal;",
                         "The caller names a newly provisioned volume active, whose record the provisioning "
                         "principal cannot read.",
                         "[`Reconciler::create_shard`] //! relies on its caller to name a newly provisioned volume "
                         "active."):
                self.assertEqual(reconcile.count(code), 1, code)

        def uses(name):
            # Each use of the name `name` in the code outside the tests, by file: a method call, a path such as
            # `Reconciler::add_spare(...)` and a use as a function value all count, and a comment line does not.
            found = {}
            for path in sorted((ROOT / "crates").rglob("*.rs")):
                if any("tests" in part for part in path.relative_to(ROOT).parts):
                    continue
                code = "\n".join(line for line in path.read_text(encoding="utf-8").splitlines()
                                 if not line.lstrip().startswith("//"))
                count = len(re.findall(rf"\b{name}\b", code))
                if count:
                    found[path.relative_to(ROOT).as_posix()] = count
            return found

        replace = flat("crates/kestrike/src/failover/zone_loop/replace.rs")
        with self.subTest("the zone loop's naming step is the one use of `add_spare` beside its definition"):
            self.assertEqual(uses("add_spare"), {"crates/kestrike/src/failover/reconcile.rs": 1,
                                                 "crates/kestrike/src/failover/zone_loop/replace.rs": 1})
            self.assertEqual(replace.count("let named = (self.reconciler.record_attach(volume, host, era)) "
                                           ".and_then(|attached| self.reconciler.add_spare(shard, target, "
                                           "&attached));"), 1)
        with self.subTest("the zone loop holds the two uses of `retire_spare` beside its definition"):
            self.assertEqual(uses("retire_spare"), {"crates/kestrike/src/failover/reconcile.rs": 1,
                                                    "crates/kestrike/src/failover/zone_loop/replace.rs": 2})
            self.assertEqual(replace.count("self.reconciler.retire_spare(shard, &request)"), 2)
        pinned = flat("crates/kestrike/src/failover/reconcile_tests.rs")
        for code in ("fn retire_judges_only_the_shard_it_is_given() {",
                     'reconciler .retire(other, active) .expect("the given shard\'s record does not name the '
                     'volume"); assert_eq!(stored_volume(&store, active).state, VolumeState::Retired);'):
            with self.subTest("the test the step names", code=code):
                self.assertEqual(pinned.count(code), 1)

    def decide(self):
        """The number of RB-activation's last step, the decision, with the runbook's text."""
        text = (ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")
        steps = re.findall(r"^### Step (\d+): (.*)$", text, re.M)
        assert steps and steps[-1][1] == "Decide", steps
        assert [int(number) for number, _ in steps] == list(range(1, len(steps) + 1)), steps
        return len(steps), text

    def test_a_committed_activation_asks_all_three_builders_of_every_owner_and_no_sequence_arena_of_every_host(self):
        # Every deployed owner publishes checkpoints and rolls at a bound, and no code enforces the builders that
        # make it so: `Duties::new` sets neither a capture policy nor a roll, ROLL-START asks for a roll cap and a
        # capture policy, a request without a capture policy resumes `cut`, and one without the intake is dropped.
        # Two statements raise `roll_due` and none lowers it, so the gate's `roll` refusal stands for such a tenure.
        last, text = self.decide()
        owners = self.step("RB-activation.md", 9)
        with self.subTest("the step's name"):
            self.assertTrue(owners.startswith(
                "### Step 9: Serving duties hold a capture policy, a roll cap and the request intake - **Effect:** "
                "READ-ONLY"), owners[:120])
        action = owners.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("builds the duties through `Duties::capturing`, `Duties::rolling` and `Duties::requesting`",
                     "ends the tenure before it serves when `Duties::capturing` refuses the policy (`Uncaptured`, "
                     "`host/duties_capture.rs`)",
                     "Every deployed owner publishes checkpoints, and a tenure bound starts one cooperative "
                     "same-host restart where the record names a standby (R1 and D22 of #255)",
                     "`Duties::new` builds serving duties with none of the three, each builder is optional, and "
                     "duties without one serve"):
            with self.subTest("what the step confirms", mark=mark):
                self.assertIn(mark, action)
        policy = action.partition("- No capture policy:")[2].partition("- No roll cap:")[0]
        for mark in ("the tenure publishes no checkpoint and completes no planned exit",
                     "It starts no bound roll (ROLL-START)",
                     "a requested restart or transfer resumes `cut` before any drain stage (REQUEST-START)",
                     "At a suffix bound it sets `entries.roll_due` (`stepped` in `host/duties.rs`), refuses "
                     "mutations before their acknowledgment and serves hits",
                     "No turn of the tenure lowers the flag",
                     "A restart of the owner lowers the flag and leaves the bound",
                     "the next tenure reports the flag unavailable until a suffix step samples its log",
                     "only a Publish raises the floor its capacity counts from",
                     "A Publish by a tenure with a capture policy moves the bound",
                     "While the flag reads true the deploy gate refuses the restart of the standby's host with "
                     "`roll` (`Reason::Roll`, `failover/rollout/gate.rs`)"):
            with self.subTest("duties with no capture policy", mark=mark):
                self.assertIn(mark, policy)
        cap = action.partition("- No roll cap:")[2].partition("- No request intake:")[0]
        for mark in ("the tenure starts no bound roll, whatever its capture policy (`roll_starts`)",
                     "At a due handoff, a capture start with no free checkpoint slot or a stage refused for "
                     "placement it sets `entries.roll_due`",
                     "the gate refuses the restart of its standby's host with `roll` for as long as the flag "
                     "reads true"):
            with self.subTest("duties with no roll cap", mark=mark):
                self.assertIn(mark, cap)
        intake = action.partition("- No request intake:")[2]
        for mark in ("a planned request changes nothing on the tenure (`admit_request`)",
                     "it starts neither the deploy gate's restart nor a transfer"):
            with self.subTest("duties with no request intake", mark=mark):
                self.assertIn(mark, intake)
        holds = owners.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        with self.subTest("the expected invariant"):
            self.assertIn("every tenure of a deployed owner serves under duties built through all three builders",
                          holds)
        deviation = owners.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("a place builds serving duties without one of the three builders",
                     "lets a tenure serve after `Duties::capturing` refused its policy: the gate stays closed"):
            with self.subTest("the deviation", mark=mark):
                self.assertIn(mark, deviation)
        arena = self.step("RB-activation.md", 3)
        with self.subTest("step 3's name"):
            self.assertTrue(arena.startswith("### Step 3: Every host runs on storage with no sequence arena - "),
                            arena[:90])
        before = arena.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        anchor = "step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
        for mark in ("the change ships an owner process", "Every owner process publishes checkpoints",
                     f"([step 9](#{anchor}))", "the condition binds every host"):
            with self.subTest("step 3's precondition", mark=mark):
                self.assertIn(mark, before)
        with self.subTest("the step the precondition links"):
            self.assertIn(anchor, rd.anchors(text))
        layout = arena.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("confirm that every host runs on a storage with no sequence arena",
                     "a deployed host caches no object above `EXTENT_PAYLOAD` (253,952 bytes, "
                     "`storage/geometry.rs`) until a warm installer for multi-extent entries exists",
                     "`Duties::capturing` refuses a storage with a sequence arena (`CaptureRefusal::SequenceArena`, "
                     "`host/duties_capture.rs`) and returns the duties with no capture policy, which step 9 admits "
                     "to no deployed host",
                     "without an arena a FILL of a larger object refuses `Layout(MultipleExtents)`"):
            with self.subTest("step 3's action", mark=mark):
                self.assertIn(mark, layout)
        with self.subTest("step 3's deviation"):
            self.assertIn("a host runs on a storage with a sequence arena, or a workload needs larger objects on any "
                          "host: the gate stays closed",
                          arena.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])
        for gone in ("every host that publishes checkpoints", "A publishing host", "on a publishing host",
                     "the change enables checkpoint capture on a host", "no capturing tenure on a storage"):
            with self.subTest("the condition is no longer a publishing host's alone", gone=gone):
                self.assertNotIn(gone, arena)
        flat = " ".join(text.split())
        for mark in (f"TWO-PERSON-REQUIRED (step {last}, the decision to open the gate)",
                     f"The record of steps 1 to {last}, in `{{evidence_store}}`",
                     f"Steps 1 to {last - 1} are READ-ONLY",
                     f"- **Precondition:** steps 1 to {last - 1} hold with evidence."):
            with self.subTest("the header and the decision count the steps", mark=mark):
                self.assertIn(mark, flat)
        for number in range(1, last):
            with self.subTest("a step ahead of the decision reads and changes nothing", step=number):
                self.assertIn("- **Effect:** READ-ONLY - **Precondition:**", self.step("RB-activation.md", number))
        source = ROOT / "crates/kestrike/src"
        for path, code in (("host/duties.rs", "            capture: None,"),
                           ("host/duties.rs", "            rolling: None,"),
                           ("host/duties.rs", "            roll_due: false,"),
                           ("host/duties.rs",
                            "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                           ("host/duties_status.rs",
                            "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),"),
                           ("host/duties_roll.rs", "let bound = roll.roll_deadline.is_some();"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_roll.rs",
                            "Step::StopFills if !self.capture_runs() => Step::Resume(Resume::Cut),"),
                           ("host/duties_roll.rs",
                            "let Some((key, _)) = self.rolling.as_ref().and_then(|roll| roll.requests) else {"),
                           ("host/duties_capture.rs",
                            "None if self.lane.storage().has_sequence_arena() && !admit_arena => {"),
                           ("failover/rollout/gate.rs",
                            "if entry.roll_due == Some(true) || entry.roll_active == Some(true) {"),
                           ("storage/geometry.rs", "pub const EXTENT_PAYLOAD: u64 = 253_952;")):
            with self.subTest("the code the steps are written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        # Every line of code under `host/` that names the flag, whatever its form: a tuple assignment, a
        # `mem::take` or a struct update that lowered it would name it too. Two of the lines write the flag and both
        # raise it; a new line fails here until the runbooks' sentences on the flag are read again.
        named = [(path.name, line.strip()) for path in sorted((source / "host").glob("*.rs"))
                 if not path.name.endswith("_tests.rs")
                 for line in path.read_text(encoding="utf-8").splitlines()
                 if "roll_due" in line and not line.lstrip().startswith("//")]
        with self.subTest("each statement that writes the flag raises it"):
            self.assertEqual(named, [
                ("duties.rs", "roll_due: bool,"),
                ("duties.rs", "roll_due: false,"),
                ("duties.rs", "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                ("duties.rs", "pub fn roll_due(&self) -> bool {"),
                ("duties.rs", "self.roll_due"),
                ("duties_capture.rs", "self.roll_due |= bound;"),
                ("duties_roll.rs", "let Some(record) = roll.viewed.as_ref().filter(|_| bound && self.roll_due) else {"),
                ("duties_status.rs", "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),")])

    def test_a_committed_activation_blocks_on_the_rollout_of_a_report_schema_change(self):
        # The first report a production build seals freezes the schema, and a reader accepts its own schema alone:
        # `authenticated` refuses other bytes before it reads the writer. So a host that writes another schema reads
        # without a fresh report to its zone's loop, and no rule on this tree states how such a build rolls out.
        last, text = self.decide()
        named = {title: number for number, title in re.findall(r"^### Step (\d+): (.*)$", text, re.M)}
        number = named.get("A change of the report schema has a stated rollout")
        with self.subTest("the step's name and its place ahead of the decision"):
            self.assertIn(number, [str(at) for at in range(1, last)], sorted(named))
        schema = self.step("RB-activation.md", number) if number else ""
        with self.subTest("the step's effect and precondition"):
            self.assertIn("- **Effect:** READ-ONLY - **Precondition:** the change ships a production build that "
                          "seals a host report.", schema)
        action = schema.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("how a build that writes another report schema than a zone's readers accept rolls out",
                     "which side moves first, the hosts that write the reports or the loop that reads them",
                     "what a reader does with the other schema while builds of both run",
                     f"On this tree no rule states it: `{rd.TBD}`",
                     "the first report a production build seals freezes schema 3",
                     "an appended label included, uses a new schema (the module documentation of "
                     "`failover/report.rs`)",
                     "A reader accepts its own schema alone",
                     "`authenticated` refuses other bytes at the schema field, before it reads the writer or "
                     "verifies the tag",
                     "the zone's loop counts the refusal under `zones.events.refused.schema` and accepts no report "
                     "of a host that writes another schema",
                     "(the `report-schema` row of [RB-route-deploy](RB-route-deploy.md))",
                     "Once that host's last accepted report is older than the loop's fresh window, the deploy gate "
                     "reads the host without a fresh report (`Observation::report` in `failover/rollout/gate.rs`)",
                     "it refuses `stale` an admission that needs the report",
                     "grades the host's own restart `Inconclusive` (`failover/rollout/grade.rs`)",
                     "an action unverified past the progress bound halts the wave `progress-unverified` "
                     "(`Gate::action_halt`)",
                     "The same holds in the other direction, for a loop of the new build over hosts of the old "
                     "one"):
            with self.subTest("the action", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("the blocked line names the issue that decides the rule"):
            self.assertIn(f"On this tree no rule states it: `{rd.TBD}` (issue #2673).", action)
        for mark in ("The one rule this tree holds refuses the wave and states no rollout",
                     "a build reads and writes one report schema (`Family::Report` of `FormatSet::current` in "
                     "`failover/rollout/formats.rs`)",
                     "`compatible` there asks each of two builds to read every version the other writes",
                     "`Gate::start` refuses `incompatible` a start or a rollback whose target's format set fails "
                     "that against the set the release lists for the build of a host with a fresh report "
                     "(`failover/rollout/gate.rs`)",
                     "So where the release lists each build's own set, the deploy gate admits no wave between host "
                     "builds of two report schemas"):
            with self.subTest("the rule the gate holds between host builds", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("the expected invariant"):
            self.assertIn("a stated order of the two sides and a stated reader rule",
                          schema.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0])
        with self.subTest("the deviation"):
            self.assertIn("the change states no rule: the gate stays closed",
                          schema.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])
        source = ROOT / "crates/kestrike/src/failover"
        report = (source / "report.rs").read_text(encoding="utf-8")
        for path, code in (("report.rs", "pub const SCHEMA: u16 = 3;"),
                           ("report.rs", "A production build's first sealed report freezes them."),
                           ("report.rs", "a change to any of them, an appended label included, uses a new schema."),
                           ("report.rs", "return Err(ReportError::Schema { found });"),
                           ("report/status/events.rs", "ReportError::Schema { .. } => Refused::Schema,"),
                           ("zone_loop/deploy.rs", "&& silence.silent_us <= fresh_us"),
                           ("rollout/gate.rs", "self.host(host).filter(|fact| fact.fresh)?.report"),
                           ("rollout/gate.rs", "let report = observation.report(host).ok_or(Reason::Stale)?;"),
                           ("rollout/gate.rs", "return Some(Reason::ProgressUnverified);"),
                           ("rollout/grade.rs", "let (Some(record), Some(report)) = (fact.record, "
                                                "observation.report(serving)) else {"),
                           ("rollout/formats.rs", "Family::Report => Versions::one(version(report::SCHEMA)),"),
                           ("rollout/formats.rs", "self.reads.0 <= writer.writes.0 && writer.writes.1 <= self.reads.1"),
                           ("rollout/formats.rs", "return Err(FormatRefusal::PresentReads(family));"),
                           ("rollout/formats.rs", "return Err(FormatRefusal::TargetReads(family));"),
                           ("rollout/gate.rs", "sets.all(|(_, set)| set == first).then_some(first)"),
                           ("rollout/gate.rs", "let report = observation.report(fact.host);"),
                           ("rollout/gate.rs", "if let Err(reason) = formats(&release, &digest) {"),
                           ("rollout/gate.rs", "compatible(present, target).map_err(|_| Reason::Incompatible)"),
                           ("rollout/gate.rs", "} => self.start(release, authorization, observation, false),"),
                           ("rollout/gate.rs", "} => self.start(release, authorization, observation, true),")):
            with self.subTest("the code the step is written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        check = report.partition("pub(crate) fn authenticated<'a>(")[2]
        order = [check.find(code) for code in ("if found != schema {", "let writer = take_writer(", "ct_eq(tag)")]
        with self.subTest("the schema is checked ahead of the writer and the tag"):
            self.assertEqual(order, sorted(order))
            self.assertNotIn(-1, order)
        row = next(row for row in json.loads(committed(ALARMS))["rows"] if row["id"] == "report-schema")
        with self.subTest("the count the catalog's row reads"):
            self.assertEqual((row["signal"], row["runbook"]), ("zones.events.refused.schema", "RB-route-deploy"))

    def guide_row(self, name, alarm):
        """The cells of guide `name`'s one decision row for `alarm`: id, severity, meaning, first read, procedure."""
        lines = [line for found, line in table_lines((ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8"))
                 if found == alarm]
        assert len(lines) == 1, (name, alarm, len(lines))
        cells = [cell.strip() for cell in lines[0].strip().strip("|").split("|")]
        assert len(cells) == 5, (name, alarm, len(cells))
        return cells

    def test_a_committed_deploy_guide_reads_roll_due_as_a_bound_that_only_capturing_and_rolling_duties_end(self):
        # `roll_due` reports that the tenure stands at a bound. ROLL-START starts the roll only under a roll cap and
        # a capture policy, and nothing lowers the flag inside a tenure, so for other duties the flag stands and the
        # gate refuses the standby's host for as long. The row says which owner rolls and which does not.
        _, _, means, read, procedure = self.guide_row("RB-route-deploy.md", "handoff-due")
        for mark in ("a stage refused for placement, or, for duties with no capture policy, a due publication "
                     "(`stepped` in `host/duties.rs`)",
                     "The flag reports the bound and not a roll to come",
                     "only duties built through both `Duties::capturing` and `Duties::rolling` start that restart by "
                     "themselves (ROLL-START in `host/duties_roll.rs`)",
                     "no turn of a tenure lowers the flag"):
            with self.subTest("what the alarm means", mark=mark):
                self.assertIn(mark, means)
        with self.subTest("the read that tells duties with no capture policy"):
            self.assertIn("`entries.captures.refused`, which reads unavailable for duties with no capture policy "
                          "(`Duties::captures` in `host/duties_capture.rs`)", read)
        for mark in ("An owner whose duties hold a capture policy and a roll cap starts the bound roll itself once "
                     "its local checks hold, which need a named standby",
                     # The roll's local checks need an idle capture pass, and the gate refuses the standby's restart
                     # on either roll bit.
                     "an idle capture pass (`roll_starts` in `host/duties_roll.rs`)",
                     "while the owner's entry reads `entries.roll_due` or `entries.roll_active` true "
                     "(`owner_ready` in `failover/rollout/gate.rs`",
                     "An owner whose duties hold no capture policy or no roll cap starts no bound roll",
                     "`entries.roll_due` stays true for the rest of the tenure",
                     "the tenure refuses mutations at the bound and serves hits",
                     "the gate keeps refusing its standby's restart with `roll`",
                     "A restart of an owner with no capture policy lowers the flag and leaves the bound",
                     "the next tenure reports the flag unavailable until a suffix step samples its log",
                     "its log admits no record past the same bound",
                     "a flag that clears with no later checkpoint in `entries.checkpoint` shows no repair",
                     "Only a Publish by a tenure with a capture policy moves the bound",
                     "No deployed owner is built without a capture policy or a roll cap ([RB-activation]("
                     "RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
                     "))",
                     "name such an owner in the escalation with its `entries.captures.refused`",
                     "no report field shows a missing roll cap"):
            with self.subTest("what the operator does", mark=mark):
                self.assertIn(mark, procedure)
        for gone in ("The owner starts an eligible bound roll itself", "placement, or a due publication."):
            with self.subTest("no sentence gives every owner a roll", gone=gone):
                self.assertNotIn(gone, " ".join((means, procedure)))
        step = STEP_G1.search((ROOT / rd.RUNBOOKS / "RB-route-deploy.md").read_text(encoding="utf-8"))
        cleared = " ".join(STEP_DEVIATION.search(step.group()).group(1).split())
        for mark in ("the field no longer reads it: the condition ended; record it.",
                     "For `handoff-due`, an `entries.roll_due` that no longer reads true does not show by itself "
                     "that the bound ended",
                     "a restart of an owner with no capture policy lowers the flag and leaves the bound",
                     "each tenure starts with the flag down (`Duties::new` in `host/duties.rs`) and reports it "
                     "unavailable until a suffix step samples its log",
                     "Read `entries.checkpoint`: with no later checkpoint there the cleared flag shows no repair, "
                     "as the row says; go to step G2."):
            with self.subTest("step G1 reads a flag that cleared", mark=mark):
                self.assertIn(mark, cleared)
        with self.subTest("the step of RB-activation the row links"):
            self.assertIn("step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake",
                          rd.anchors((ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")))
        source = ROOT / "crates/kestrike/src"
        for path, code in (("host/duties.rs",
                            "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                           ("host/duties.rs", "roll_due: false,\n            sampled: false,"),
                           ("host/duties_roll.rs", "let bound = roll.roll_deadline.is_some();"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_capture.rs", "refused: counts.map(|capture| capture.refused),"),
                           ("host/duties_status.rs",
                            "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),"),
                           ("net/owner.rs", "captures: observed.captures,"),
                           ("failover/rollout/gate.rs",
                            "if entry.roll_due == Some(true) || entry.roll_active == Some(true) {")):
            with self.subTest("the code the row is written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        contract = json.loads((source / "failover/report/contract.json").read_text(encoding="utf-8"))
        with self.subTest("the report's fields the row reads"):
            self.assertEqual(sorted(field for field in contract["units"] if "roll" in field),
                             ["entries.roll_active", "entries.roll_due"])
            self.assertIn("entries.captures.refused", contract["nullable"])
            self.assertIn("entries.checkpoint", contract["units"])

    def test_a_committed_deploy_guide_reads_the_named_standby_behind_a_protected_row_from_a_waiting_entry(self):
        _, _, _, read, procedure = self.guide_row("RB-route-deploy.md", "handoff-due")
        with self.subTest("the row's state is no stand-in for the record's standby"):
            self.assertNotIn("the row's state stands in for it", read)
        for mark in ("A row that reads `Protected` does not decide it",
                     "a record of shared reach that names a standby with a live attach of the active volume whose "
                     "pair is enrolled",
                     "a record of `Instance` or `Attached` reach past `E = 0`, which names no standby",
                     "where no earlier rule of `assess` gives the row another state",
                     "(`Zone::protected` and `assess` in `failover/zone_loop/plan.rs`)",
                     "read whether a fresh report of another host holds an entry of the shard's active volume that "
                     "reads `entries.role` `standby` and `entries.named` true",
                     "(`standing` in `host/recover.rs`)"):
            with self.subTest("the read behind a `Protected` row", mark=mark):
                self.assertIn(mark, read)
        for mark in ("its row reads `Protected` past `E = 0` while no fresh report of another host holds a `standby` "
                     "entry of its active volume with `entries.named` true",
                     "Escalate a `Protected` row with no such entry to `{escalation_owner}` with the owner's entry "
                     "and the shard row",
                     "A host of the zone whose report is missing or stale leaves the entry unread: read a later "
                     "report first, for one fresh window at most.",
                     "A host whose report stays missing or stale past that window is read as giving no later report, "
                     "a host the directory lists retired among them where it no longer publishes: escalate to "
                     "`{escalation_owner}` with the "
                     "owner's entry, the shard row and the directory's entry of that host, which the operator reads "
                     "from the report, `status.json` and the directory file, and with the shard record where its "
                     "decoder reads it; while the record is unread, say so in the escalation."):
            with self.subTest("what the operator does", mark=mark):
                self.assertIn(mark, procedure)
        with self.subTest("the access the escalation's reads need"):
            self.assertIn("`{directory_file}` on `{reconciler_host}` for the directory's entry that the "
                          "`handoff-due` row's escalation carries",
                          access_row((ROOT / rd.RUNBOOKS / "RB-route-deploy.md").read_text(encoding="utf-8")))
        source = ROOT / "crates/kestrike/src"
        for path, code in (("host/recover.rs", "named: Some(active && record.standby == Some(holder.host)),"),
                           ("host/duties_roll.rs", "let named = record.standby.is_some();"),
                           ("failover/zone_loop/plan.rs",
                            "record.reach != Reach::Shared\n            || record.standby.is_some_and("),
                           ("failover/rollout/grade.rs", "&& entry.named == Some(true)")):
            with self.subTest("the code the row is written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        contract = json.loads((source / "failover/report/contract.json").read_text(encoding="utf-8"))
        with self.subTest("the report's fields the row reads"):
            self.assertIn("standby", contract["labels"]["role"])
            self.assertIn("entries.named", json.dumps(contract))

    def test_a_committed_handoff_runbook_reads_handoff_due_as_a_bound_and_gives_no_owner_a_roll_it_starts_not(self):
        # The header's entry points tell the planned handoff from the bound the deploy row `handoff-due` reads.
        # ROLL-START starts the bound roll only under a roll cap and a capture policy, so the header gives the roll
        # to that owner alone and sends the reader to the deploy row for the other.
        text = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        entry = dict(HEADER_ROW.findall(text))["Entry points"]
        for mark in ("The deploy rows `exit-restarting` and `exit-stuck` read this procedure's outcomes",
                     "`handoff-due` reads a bound of the owner's tenure and not this procedure",
                     "an owner whose duties hold a capture policy and a roll cap starts the bound roll itself once "
                     "its local checks hold (ROLL-START in `host/duties_roll.rs`)",
                     "an owner whose duties hold no capture policy or no roll cap starts none "
                     "([RB-route-deploy](RB-route-deploy.md))"):
            with self.subTest("the entry points", mark=mark):
                self.assertIn(mark, entry)
        with self.subTest("no sentence gives every owner a roll"):
            self.assertNotIn("reads a roll the owner starts itself", text)
        _, _, _, _, procedure = self.guide_row("RB-route-deploy.md", "handoff-due")
        for mark in ("An owner whose duties hold a capture policy and a roll cap starts the bound roll itself once "
                     "its local checks hold",
                     "An owner whose duties hold no capture policy or no roll cap starts no bound roll"):
            with self.subTest("the deploy row the entry points send the reader to", mark=mark):
                self.assertIn(mark, procedure)
        roll = (ROOT / "crates/kestrike/src/host/duties_roll.rs").read_text(encoding="utf-8")
        check = roll.partition("pub(super) fn roll_starts<")[2].partition("\n    }\n")[0]
        for code in ("let bound = roll.roll_deadline.is_some();",
                     "let Some(record) = roll.viewed.as_ref().filter(|_| bound && self.roll_due) else {",
                     "&& (self.capture.as_ref()).is_some_and(|capture| matches!(capture.pass, Pass::Idle))"):
            with self.subTest("the code the entry points are written from", code=code):
                self.assertIn(code, check)

    def test_a_committed_recovery_guide_gives_no_roll_and_no_publication_to_an_owner_with_no_capture_policy(self):
        # For duties with no capture policy a due publication sets `roll_due`, and ROLL-START starts no roll for
        # them, so the publication stays due: the row sends such an owner to no roll's conditions. An owner with a
        # capture policy and a roll cap publishes in its roll unless a placement condition suppressed that Publish.
        # The row also reads the suffix backlog and the ancestry gauge, which tell a refused suffix reservation's
        # closed log from an open one and the reservation's two causes apart.
        _, _, _, read, procedure = self.guide_row("RB-route-recovery.md", "publication-stuck")
        with self.subTest("the reads of the row"):
            self.assertEqual(read, "`entries.publication_due`, `entries.suffix.blocks`, `entries.pressure.ancestry`, "
                                   "`entries.checkpoint_age_us`, `entries.roll_due`, `entries.roll_active`, "
                                   "`entries.captures.refused`")
        due = procedure.partition("`entries.roll_due` true:")[2].partition("Both false:")[0]
        anchor = "step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
        for mark in ("the tenure also stands at a bound, which the deploy guide's `handoff-due` row reads "
                     "([RB-route-deploy](RB-route-deploy.md))",
                     "An owner whose duties hold a capture policy and a roll cap publishes in the roll it starts",
                     "unless a capture start with no free checkpoint slot or a stage refused for placement set the "
                     "flag (`Duties::rolling` in `host/duties_roll.rs`)",
                     "read that row's handoff and standby-capacity diagnosis for what the roll waits for",
                     "An owner with no capture policy, whose `entries.captures.refused` reads unavailable, publishes "
                     "nothing and starts no roll (ROLL-START)",
                     "for it a due publication sets the flag as a due handoff does (`stepped` in `host/duties.rs`)",
                     "the publication stays due for the rest of the tenure",
                     f"No deployed owner is built so ([RB-activation](RB-activation.md#{anchor}))",
                     "name it in the escalation"):
            with self.subTest("a publication due beside a roll due", mark=mark):
                self.assertIn(mark, due)
        for gone in ("publishes only through a planned same-host restart", "so the due publication sets the roll due",
                     "waits for that roll's conditions"):
            with self.subTest("no roll is promised to an owner with no capture policy", gone=gone):
                self.assertNotIn(gone, procedure)
        with self.subTest("the step of RB-activation the row links"):
            self.assertIn(anchor, rd.anchors((ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")))
        source = ROOT / "crates/kestrike/src"
        for path, code in (("host/duties.rs",
                            "self.roll_due |= due.handoff || (due.publication && self.capture.is_none());"),
                           ("host/duties.rs", "capture.publish_due |= due.publication;"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_capture.rs", "self.roll_unpublished |= bound;"),
                           ("host/duties_capture.rs", "refused: counts.map(|capture| capture.refused),")):
            with self.subTest("the code the row is written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))
        row = next(row for row in json.loads(committed(ALARMS))["rows"] if row["id"] == "publication-stuck")
        with self.subTest("the signal and the window the catalog's row reads"):
            self.assertEqual((row["signal"], row["window"], row["runbook"]),
                             ("entries.publication_due", {"reports": 6}, "RB-route-recovery"))

    def test_a_committed_wave_runbook_names_the_owner_whose_roll_refusal_does_not_clear_by_itself(self):
        # The gate refuses a standby's host `roll` while its owner's entry reads `roll_due` or `roll_active` true. A
        # roll clears that flag, and ROLL-START starts one only under a roll cap and a capture policy; for other
        # duties nothing lowers the flag inside the tenure, so step 4 names the owner whose hold stands.
        held = self.step("RB-wave.md", 4)
        action = held.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        roll = action.partition("clear by themselves once their input clears.")[2].partition("`rebuilding` from")[0]
        anchor = "step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake"
        for mark in ("The input of `roll` is the report of the owner that the candidate's host stands by for",
                     "whose entry reads `entries.roll_active` or `entries.roll_due` true",
                     "`entries.roll_active` reads true while a roll or a requested restart of that owner runs, and "
                     "clears when the exit restarts the tenure or resumes it in place",
                     "`entries.roll_due` clears by itself only where that owner's duties hold a capture policy and "
                     "a roll cap",
                     "the owner starts its bound roll, and the tenure the roll starts reports the flag unavailable "
                     "or false until it reaches a bound of its own",
                     "An owner built without `Duties::capturing` or `Duties::rolling` starts no roll",
                     "no turn of its tenure lowers `entries.roll_due` (ROLL-START in `host/duties_roll.rs`)",
                     "so a `roll` on that flag stands until the tenure ends",
                     "The `handoff-due` row of the deploy guide [RB-route-deploy](RB-route-deploy.md) tells an owner "
                     "with no capture policy by its `entries.captures.refused`, which reads unavailable",
                     "no report field shows a missing roll cap",
                     f"[RB-activation](RB-activation.md#{anchor}) admits no owner of the second kind to a deployed "
                     "host"):
            with self.subTest("the input of the roll refusal", mark=mark):
                self.assertIn(mark, roll)
        with self.subTest("no sentence has the report tell an owner with no roll cap"):
            self.assertNotIn("tells the two owners apart", held)
        contract = json.loads((ROOT / "crates/kestrike/src/failover/report/contract.json")
                              .read_text(encoding="utf-8"))
        with self.subTest("the report's fields on a roll and on the capture policy"):
            self.assertEqual(sorted(field for field in contract["units"] if "roll" in field),
                             ["entries.roll_active", "entries.roll_due"])
            self.assertIn("entries.captures.refused", contract["nullable"])
        with self.subTest("the refusal stays among those that call for no Resume"):
            self.assertIn("`placement`, `owner-not-serving`, `roll`), clear by themselves once their input clears.",
                          action)
            self.assertIn("None of these calls for `Resume`", action.partition("`rebuilding` from")[2])
        deviation = held.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("the deviation"):
            self.assertIn("For `roll`, name in the escalation the owner whose entry reads the flag, with what the "
                          "`handoff-due` row read on it", deviation)
        with self.subTest("the step of RB-activation the step links"):
            self.assertIn(anchor, rd.anchors((ROOT / rd.RUNBOOKS / "RB-activation.md").read_text(encoding="utf-8")))
        source = ROOT / "crates/kestrike/src"
        gate = (source / "failover/rollout/gate.rs").read_text(encoding="utf-8")
        ready = gate.partition("fn owner_ready(")[2].partition("\n}\n")[0]
        for code in ("let report = observation.report(record.owner).ok_or(Reason::Stale)?;",
                     "if entry.roll_due == Some(true) || entry.roll_active == Some(true) {",
                     "return Err(Reason::Roll);"):
            with self.subTest("the gate's check of the owner a candidate stands by for", code=code):
                self.assertIn(code, ready)
        for code in ("if record.standby == Some(host) {", "owner_ready(record, observation)?;"):
            with self.subTest("the caller that checks each shard the candidate stands by for", code=code):
                self.assertIn(code, gate)
        waits = gate.partition("fn waits(self) -> bool {")[2].partition("\n    }\n")[0]
        with self.subTest("the refusal holds the zone and is not waited out in Verifying"):
            self.assertNotIn("Self::Roll", waits)
            self.assertIn("Self::Busy | Self::HostCap | Self::HandoffCap | Self::Spacing | Self::Canary", waits)
        for path, code in (("host/duties_roll.rs", "let bound = roll.roll_deadline.is_some();"),
                           ("host/duties_roll.rs", "&& (self.capture.as_ref()).is_some_and(|capture| "
                                                   "matches!(capture.pass, Pass::Idle))"),
                           ("host/duties_roll.rs",
                            "matches!(kind, Some(ExitKind::Restart | ExitKind::Roll { .. }))"),
                           ("host/duties.rs", "            roll_due: false,"),
                           ("host/duties_status.rs",
                            "roll_due: (self.sampled || self.roll_due).then_some(self.roll_due),"),
                           ("host/duties_status.rs", "roll_active: Some(self.restart_active()),")):
            with self.subTest("the code the sentences are written from", path=path, code=code):
                self.assertIn(code, (source / path).read_text(encoding="utf-8"))

    def test_a_runbook_item_cites_an_index_entry(self):
        slug = SLUG
        record = edited(lambda r: item(r, "runbook-coverage").update(source=f"runbook:{slug}"))
        report = self.check(entry(), record=record)
        self.assertIn("runbook-coverage", report["domains"]["runbooks-and-training"])
        # A source names where the item's grade is read: the DRAFT entry is listed under its gate, and the item,
        # which names a source, is no gap.
        self.assertNotIn("runbook-coverage", report["gaps"])
        self.assertIn(f"runbook {slug} is DRAFT", report["open"]["runbooks"])

    def test_a_delegated_class_holds_a_floor_item_of_a_kind_outside_the_acceptance_record(self):
        rehearsed_safety = {**item(RECORD, "host-loss-safety"), "id": "host-loss-safety-rehearsal",
                            "kind": "rehearsal", "source": f"runbook:{SLUG}"}
        record = edited(lambda r: r["classes"]["host-loss"]["excluded"].pop("rehearsal"),
                        lambda r: r["items"].append(dict(rehearsed_safety)))
        self.assertIn("host-loss-safety-rehearsal", self.check(entry(), record=record)["floors"]["safety"])


def packages(*edits):
    """A context whose game-day catalog is the committed one after `edits`; the rest of the context is shared."""
    ctx = {**CTX, "gamedays": copy.deepcopy(CTX["gamedays"])}
    for edit in edits:
        edit(ctx["gamedays"])
    return ctx


def package(catalog, name):
    return next(e for e in catalog["entries"] if e["id"] == name)


def ready(c):
    """An edit that sets every budget and marks every prerequisite met: each stays listed without its marker."""
    for b in c["budgets"].values():
        b["value"] = 60
    for e in c["entries"]:
        e["prerequisites"] = [p.replace(rd.TBD, "named in the filled package") for p in e["prerequisites"]]


def without_catalog(record):
    """An edit that leaves the record valid with no game-day catalog: a null pin, a drill source of the cell's kind
    cited in place of each package citation, and no item citing a package."""
    record["pins"]["gamedays_sha256"] = None
    for kind in ("staging", "rehearsal"):
        source(f"{kind}-drill", kind)(record)
    for name, row in record["classes"].items():
        for kind, cites in row["evidence"].items():
            row["evidence"][kind] = [f"{kind}-drill:{name}" if c.startswith("gameday:") else c for c in cites]
    for i in record["items"]:
        if (i["source"] or "").startswith("gameday:"):
            i["source"] = None


def unbind(name, budget, graded):
    """An edit that nulls the bound `budget` of each clause of package `name` that grades `graded`."""
    def edit(c):
        for h in package(c, name)["hypothesis"]:
            if h["bound"] == budget and graded in h["items"]:
                h["bound"] = None
    return edit


HOST_STOPPING = ("GD-2", "GD-3", "GD-4", "GD-5", "GD-7", "GD-10", "GD-12", "GD-13")
GUARDS = ("any generation change", "any CreateVolume by the reconciler principal")
BUDGETS = {"planned-handoff-dark-time": "s", "fresh-host-recovery-time": "s", "re-enrollment-drain": "s",
           "origin-load": "requests/s", "alarm-delivery-time": "s"}
NO_STAGING = "has neither a staging citation nor a written staging exclusion"


GUIDE_LINE = re.compile(r"\| `([a-z0-9][a-z0-9-]*)` \|")
GUIDE_LINK = re.compile(r"\]\(([A-Za-z0-9_./-]+\.md)?(?:#([^)\s]*))?\)")
HEADER_ROW = re.compile(r"^\| (Status|Highest effect and overlays|Entry conditions|Entry points) \| (.*) \|$", re.M)
STEP_EFFECT = re.compile(r"- \*\*Effect(?::\*\*|\*\*:) (.+)")
STEP_G1 = re.compile(r"^### Step G1: .*?(?=^#|\Z)", re.M | re.S)
STEP_DEVIATION = re.compile(r"^- \*\*Deviation:\*\* (.*?)(?=^- \*\*|\Z)", re.M | re.S)
NAMED_ID = re.compile(r"`([a-z0-9][a-z0-9-]*)`")
LINK_TARGET = re.compile(r"\]\([^)]*\)")
CLOSING = r"""[\])*_"']"""
CELL_END = re.compile(r"(?<!\\)\|")
LEADING_MARKS = re.compile(r"^[^A-Za-z]+")


def table_lines(text):
    """Each line of `text` that `rd.visible` shows, outside fenced blocks and HTML comment blocks, and that leads with
    a table cell holding one alarm id, as (id, line). The fence rule is the one `rd.anchors` reads anchors by, so a
    row and the anchors its links name are read from the same lines."""
    return [(lead.group(1), line) for _, line in rd.visible(text) if (lead := GUIDE_LINE.match(line))]


def cells_of(line):
    """The cells of table line `line`, each stripped: the line without its outer pipes, cut at each pipe that no
    backslash stands before. The page reads `\\|` as a pipe inside a cell, and ends a cell at any other pipe, one
    inside a code span included. The count of backslashes before the pipe changes nothing: the page's table scanner
    (cmark-gfm) takes a pipe behind a backslash into the cell whatever stands before that backslash, so `\\\\|`
    ends no cell either."""
    return [cell.strip() for cell in CELL_END.split(line.strip().strip("|"))]


def linked_path(name, holder):
    """The repository path a link to the file `name` names from the file at repository path `holder`, with each `.`
    and `..` of `name` resolved as the page resolves them: from the directory `holder` lies in, which for a guide
    below a directory of the runbook directory is not the runbook directory."""
    return posixpath.normpath(posixpath.join(posixpath.dirname(holder), name))


def linked_files(text, holder):
    """The repository paths (`linked_path`) of the files `text`, a table cell or a sentence of one in the file at
    `holder`, links outside its code spans (`rd.SPAN`): the page shows a link inside a code span as code, and a
    link with no file names the guide itself."""
    return {linked_path(name, holder) for name, _ in GUIDE_LINK.findall(rd.SPAN.sub("", text)) if name}


def sentences(cell):
    """The sentences of a table cell: `cell` cut behind each period, question mark or exclamation mark that ends a
    sentence, outside code spans and link destinations, each part stripped and the empty ones dropped. A mark ends a
    sentence where a space follows it behind nothing but closing marks (`CLOSING`): a bracket with its destination,
    a parenthesis, emphasis, a quote. So `[Did it hold?](RB-x.md) Otherwise` is two sentences, as the page shows
    them; `v1.2` is none, and neither is `e.g., ` or `min.): `, where a comma or a colon follows the period. A code
    span is the one `linked_files` reads (`rd.SPAN`, which matches a span by the length of its backtick run), so a
    mark inside a span of two backticks cuts nothing; a span is masked as letters and a destination as closing
    marks."""
    masked = LINK_TARGET.sub(lambda found: ")" * len(found.group()),
                             rd.SPAN.sub(lambda found: "x" * len(found.group()), cell))
    cuts = [0, *(found.end() for found in re.finditer(rf"[.?!]{CLOSING}* ", masked)), len(cell)]
    parts = (cell[cuts[i]:cuts[i + 1]].strip() for i in range(len(cuts) - 1))
    return [part for part in parts if part]


ACCESS_ROW = re.compile(r"^\| Required access \|.*$", re.M)
STATUS_READ = ("`status.json`", "(README.md#reading-the-reconciler-status)", "{state_dir}")
REPORT_READ = ("(README.md#reading-a-host-report)",)
DIRECTORY_EDIT = ("(README.md#editing-the-directory-file)", "the operator hold with [RB-zone-hold]")
EC2_READ = ("aws ec2 ", "{ec2_read_profile}")
GUIDE_READS = (("{store_read_role}", ("(README.md#reading-a-store-record)", "shard record's standby")),
               ("{report_viewer}", REPORT_READ),
               ("{state_dir}", STATUS_READ),
               ("{ec2_read_role}", EC2_READ))
STEP_READS = (("{ec2_read_role}", EC2_READ),
              ("{store_read_role}", ("aws dynamodb ", "(README.md#reading-a-store-record)", "shard-record read",
                                     "read every shard record")),
              ("{directory_file}", ("{directory_file}", *DIRECTORY_EDIT)),
              ("{directory_lock}", ("{directory_lock}", *DIRECTORY_EDIT)),
              ("{state_dir}", STATUS_READ),
              ("{origin_rate_source}", ("{origin_rate_source}",)),
              ("{report_viewer}", REPORT_READ))
NO_STATUS_READ = "The shard rows of `status.json` are no such list"
GATE_STATES = ("Idle", "Admitting", "Verifying", "Held", "Halted", "Done")
SEALED_ONLY = ("absent",)
STATE_FIELD = re.compile(r"`(zones\.)?gate\.state`((?:[^`.]|`(?!(?:zones\.)?gate\.state`)[^`]*`)*)")


def short_spans(text):
    """`text` with each code span (`rd.SPAN`, which matches a span by the length of its backtick run) written as one
    backtick, its content without the blanks at its ends, one backtick: the form the patterns of
    `miswritten_gate_states` read. A backtick inside a span's content is written as an apostrophe, so a span that
    shows a span as a sample holds no span."""
    return rd.SPAN.sub(lambda found: "`" + found.group()[len(found.group(1)):-len(found.group(1))].strip()
                       .replace("`", "'") + "`", text)


def miswritten_gate_states(text):
    """Each value of the deploy gate's state that runbook `text` writes behind a status field in a form the field does
    not print, as (field, value). `status.json` prints `gate.state` as the variant name of `rollout::State`, one of
    `GATE_STATES`: `fn document` in crates/kestrike-reconciler/src/status.rs formats the state with `{:?}`. The
    sealed status reads `zones.gate.state` as that name in lower case, the `gate.state` labels of
    crates/kestrike/src/failover/report/status_contract.json, and as `absent` (`SEALED_ONLY`) while the deploy phase
    is closed, where `status.json` prints `gate` as `null` and no state: behind the sealed field `absent` is the form,
    and behind `gate.state` every spelling of it is a finding, since that field never prints it. A span is a state where
    it is one of its field's names in any letter case, and a state in any other spelling than its field's is a finding:
    the other field's form, and a third one such as upper case, which neither field prints. The values of a field are
    the state spans that follow it in its sentence, whatever text joins them, up to the first span that is no state: the
    rule holds no list of joining words, so a comma, `or`, a slash and a parenthesis read alike. A span that names the
    file the field stands in, `status.json` behind any path, ends no reading: `gate.state` in `status.json` reads its
    values behind the file's name. A span that names either field ends the reading of the field before it and is read as
    a field of its own. A state of another record that the sentence names behind no span of its own therefore reads as
    the field's; behind its own field (`entries.hold` `held`) it ends the reading. Each run of whitespace reads as one
    blank, a link is read without its destination, so a period inside a destination ends no sentence, and a code span is
    read the short way (`short_spans`), so a field or a value inside a longer run of backticks is read."""
    printed = {"gate.state": {**{name.lower(): name for name in GATE_STATES}, **dict.fromkeys(SEALED_ONLY)},
               "zones.gate.state": {name.lower(): name.lower() for name in (*GATE_STATES, *SEALED_ONLY)}}
    found = []
    for sealed, sentence in STATE_FIELD.findall(re.sub(r"\]\([^)]*\)", "]", short_spans(" ".join(text.split())))):
        forms = printed[f"{sealed}gate.state"]
        for value in re.findall(r"`([^`]*)`", sentence):
            if value.endswith("status.json"):
                continue
            if value.lower() not in forms:
                break
            if forms[value.lower()] != value:
                found.append((f"{sealed}gate.state", value))
    return found


def access_row(text):
    """The Required access row of a runbook's header."""
    row = ACCESS_ROW.search(text)
    assert row is not None, text.partition("\n")[0]
    return row.group()


def inherited_access(text, texts, files):
    """The Required access row of the runbook from which the row of runbook `text` takes its access (`As [<id>]`), or
    "" where it names none. The parent is the index entry of that id, and its row is read from the file the entry
    names (`files`: id to repository path; `texts`: path to text), whatever that file's directory and name."""
    parent = re.search(r"As \[(RB-[a-z-]+)\]", access_row(text))
    return access_row(texts[files[parent.group(1)]]) if parent else ""


LINK_MARK = re.compile(r"\(README\.md#([^)]+)\)")


def makes(mark, text, cited):
    """Whether `text` makes the read that `mark` names. `text` holds each run of whitespace as one blank, and `cited`
    is what `rd.cited_anchors` gives for it. A mark of the form `(README.md#anchor)` names a link to that section of
    the README: it holds where the mark stands as written, and where the anchor is cited in another spelling that
    `rd.cited_anchors` reads, behind `./`, in angle brackets or with a title. Every other mark is its own text."""
    link = LINK_MARK.fullmatch(mark)
    return mark in text or link is not None and link.group(1) in cited


def undeclared(text):
    """The read roles a guide's text uses and its Required access row omits, in the order of `GUIDE_READS`. The whole
    text is read, the decision table included, since a guide's rows name reads that no step repeats. A read is known
    by its mark (`makes`): the README section a link names, the parameter that holds what is read or the profile a
    read runs under, the command that makes the read, or the words of a record field no document prints. Each run of
    whitespace reads as one blank, so a mark that a line break splits counts."""
    read = " ".join(text.split())
    cited = rd.cited_anchors(read)
    return [role for role, marks in GUIDE_READS
            if any(makes(mark, read, cited) for mark in marks) and role not in access_row(text)]


def steps_of(text):
    """`text` as (lines, shown, titles, steps): its lines as `rd.LINE_END` splits them; the lines `rd.visible` shows,
    outside fenced blocks and HTML comment blocks, by line number; the numbers of the heading lines among them
    (`rd.HEADING`); and each step as (heading line, end line), the section from a level-three heading whose words
    start with `Step` to the next heading of level one to three, as `rd.section_spans` ends a section."""
    lines, shown = rd.LINE_END.split(text), dict(rd.visible(text))
    headings = [(at, found.group().count("#"), line[found.end():])
                for at, line in shown.items() if (found := rd.HEADING.match(line))]
    steps = [(at, next((later for later, level, _ in headings[place + 1:] if level <= 3), len(lines)))
             for place, (at, level, words) in enumerate(headings) if level == 3 and re.match(r"[ \t]+Step\b", words)]
    return lines, shown, {at for at, _, _ in headings}, steps


def not_read_only(text):
    """What keeps guide `text` from stating the effect READ-ONLY in every step and no other effect anywhere, as
    (where, values). An Effect field is a line that `STEP_EFFECT` matches whole, in either spelling of the field's
    name: `- **Effect:**`, as the runbooks write it, and `- **Effect**:`, as the README shows the field; its value
    is what follows the name. Each step (`steps_of`) whose fields, on the lines of its section that `rd.visible`
    shows, do not hold the one value READ-ONLY is listed under its heading: each step is read by itself, so a step
    with no field does not pass on the fields of its neighbours. The values other than READ-ONLY of the fields on
    every other line, outside the steps or inside a block of one, are listed under `elsewhere`. A text with no step
    gives `("### Step", [])`."""
    lines, shown, _, steps = steps_of(text)
    fields = {at: found.group(1) for at, line in enumerate(lines) if (found := STEP_EFFECT.fullmatch(line))}
    stepped = [(start, [at for at in range(start + 1, end) if at in shown and at in fields]) for start, end in steps]
    own = {at for _, held in stepped for at in held}
    other = [value for at, value in fields.items() if at not in own and value != "READ-ONLY"]
    return [*([] if steps else [("### Step", [])]),
            *((lines[start].strip(), values) for start, held in stepped
              if (values := [fields[at] for at in held]) != ["READ-ONLY"]),
            *([("elsewhere", other)] if other else [])]


def step_reads_undeclared(text, inherited=""):
    """What a runbook's steps lack: the read roles they use, in the order of `STEP_READS`, that neither its Required
    access row nor `inherited`, the row of the runbook its own row defers to, names.

    The headings are those `scripts/readiness.py` reads: a line that `rd.visible` shows, outside fenced blocks and
    HTML comment blocks, and that `rd.HEADING` matches. A step is the section from a level-three heading whose words
    start with `Step` to the next heading of level one to three, as `rd.section_spans` ends a section. A step has a
    body where a shown line of its section, no heading, holds text outside tags and comments (`rd.TAG`): neither a
    heading's title nor a block alone is a body, a fenced command included. A text in which no step has a body has
    no step to judge and lacks `### Step`. Text is what `rd.TAG` leaves: a line that the page shows as nothing for
    another reason, a link reference definition, a rule or an empty list marker among them, counts as a body.

    The reads are those of the text from the first step's heading on, lines inside blocks included, with a line
    that ends in a backslash joined to the next as the shell joins it and each run of whitespace one blank. A read is
    known by its mark as in `undeclared`, a link to a README section in any spelling `rd.cited_anchors` reads. The
    sentence `NO_STATUS_READ` denies a read of the status and counts as none.

    The rule sees a runbook's blocks as `rd.visible` does and no further. The docstring of `rd.anchors` states what
    that scan leaves unmodelled: a quote, a list item, a raw HTML block and indented code. So a step heading behind a
    quote or list marker opens no step here, and `Runbooks.step`, which ends a step at a heading of any level and
    asks for the first column, can differ from this rule on a heading of level four or an indented one."""
    lines, shown, titles, steps = steps_of(text)
    if not any(rd.TAG.sub("", shown[at]).strip()
               for start, end in steps for at in range(start + 1, end) if at in shown and at not in titles):
        return ["### Step"]
    reads = " ".join("\n".join(lines[steps[0][0]:]).replace("\\\n", "").split()).replace(NO_STATUS_READ, "")
    cited, declared = rd.cited_anchors(reads), access_row(text) + inherited
    return [role for role, marks in STEP_READS
            if any(makes(mark, reads, cited) for mark in marks) and role not in declared]


def unrouted(rows, entries, read):
    """Each alarm row, as (id, why), that its runbook index entry does not route: a row whose slug has no entry; a row
    whose entry is an investigation guide and whose id leads no line, or more than one, of that guide's decision table
    (a table line that `table_lines` gives starts `| `<id>` |`, its cells, as `cells_of` cuts them, id, severity,
    meaning, first read and procedure); a line whose severity cell differs from the row's; a link on the line, outside
    its code spans (`rd.SPAN`), to a file `read` cannot give or to an anchor its target lacks (`rd.anchors`; a link with
    no file names the guide itself, a link behind a directory names the path `linked_path` gives, and a path that is
    absolute or leaves the repository is no file and is never handed to `read`); a paging row whose procedure cell
    starts with the word observation in any letter case, or holds a sentence (`sentences`) that links no file of a
    procedure entry (`linked_files`); and a paging row whose procedure cell holds `rd.TBD`, since a blocked act is a
    step of a procedure and a guide's line ends no branch at one. The page shows link-shaped text inside a code span as
    code, so both link rules pass it by: it names no file to open and links no procedure. The cell's first word is read
    behind every leading character that is no letter, since the page shows `**Observation:**` as that word. The link
    rule holds for each sentence, so a branch of a page that waits and watches is a read-only step of a procedure, with
    its timeout and escalation, and not the end of the line. It does not reach inside a sentence: two conditions joined
    in one linked sentence pass together. A row whose own entry is a procedure is routed. `read` maps a repository path
    to its text, or raises OSError or KeyError."""
    by_id = {e["id"]: e for e in entries}
    procedure_files = {e["file"] for e in entries if e["kind"] == "procedure"}
    texts = {}

    def text(path):
        if path not in texts:
            texts[path] = read(path)
        return texts[path]

    found = []
    for row in rows:
        entry = by_id.get(row["runbook"])
        if entry is None:
            found.append((row["id"], f"runbook {row['runbook']} has no index entry"))
            continue
        if entry["kind"] != "investigation":
            continue
        lines = [line for alarm, line in table_lines(text(entry["file"])) if alarm == row["id"]]
        if len(lines) != 1:
            found.append((row["id"], f"{entry['file']} holds {len(lines)} decision table lines for it"))
            continue
        cells = cells_of(lines[0])
        if len(cells) != 5 or cells[1] != row["severity"]:
            found.append((row["id"], f"{entry['file']} reads no severity {row['severity']} in a five-cell line"))
            continue
        for name, anchor in GUIDE_LINK.findall(rd.SPAN.sub("", lines[0])):
            path = linked_path(name, entry["file"]) if name else entry["file"]
            try:
                if posixpath.isabs(path) or path.split("/")[0] == "..":
                    raise KeyError(path)
                target = text(path)
            except (OSError, KeyError):
                found.append((row["id"], f"{entry['file']} links {name}, which is no file"))
                continue
            if anchor and anchor not in rd.anchors(target):
                found.append((row["id"], f"{entry['file']} links {name}#{anchor}, which is no anchor of it"))
        unlinked = [part for part in sentences(cells[4]) or [""]
                    if not linked_files(part, entry["file"]) & procedure_files]
        watched = LEADING_MARKS.sub("", cells[4]).casefold().startswith("observation")
        if row["severity"] == "page" and (watched or unlinked):
            found.append((row["id"], f"{entry['file']} links no procedure entry for it"))
        if row["severity"] == "page" and rd.TBD in cells[4]:
            found.append((row["id"], f"{entry['file']} ends a branch of it at a blocked act"))
    return found


def still_counts(rows, entries, read):
    """Each alarm row, as (id, file), that fires on a rise of a count (its condition's `op` is `delta`), whose index
    entry is an investigation guide, and whose id the Deviation field of that guide's step G1 does not name. A count
    that stands still shows no new event while its cause can stand, so the field states what a still count means for
    each such row. `read` maps a guide's repository path to its text."""
    guides = {e["id"]: e["file"] for e in entries if e["kind"] == "investigation"}
    found = []
    for row in rows:
        path = guides.get(row["runbook"])
        if path is None or row["condition"]["op"] != "delta":
            continue
        step = STEP_G1.search(read(path))
        deviation = step and STEP_DEVIATION.search(step.group())
        if not deviation or row["id"] not in NAMED_ID.findall(deviation.group(1)):
            found.append((row["id"], path))
    return found


STORE_ALARM = "zones.store.alarm"
JOURNAL_LINE = "`ClientWithdrawn`"
CODE_SPAN = re.compile(r"`[^`]*`")


def decision_cells(text, alarm):
    """The cells of the one decision-table line of `text` that leads with `alarm` (`table_lines`), each stripped: its
    id, severity, meaning, first read and procedure. None where no line leads with it, or more than one."""
    lines = [line for found, line in table_lines(text) if found == alarm]
    return [cell.strip() for cell in lines[0].strip().strip("|").split("|")] if len(lines) == 1 else None


LONE_LOSS = "[a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone), whose escalation applies."
PAGE_END = re.compile(r"\bended\b|\bcondition ends\b|\brecord it\b|\brecord the condition\b|\bclose the page\b|"
                      r"\bresolv\w*|\bdone\b|\bstop here\b|\bover\b|\bfinished\b|\bclosed\b", re.I)
TABLE_ROW = re.compile(r"^  \| (\d+) \| (.*?) \| (.*?) \|$", re.M)


def g1_step(text):
    """Step G1 of a guide's `text`, as written."""
    found = re.search(r"^### Step G1: .*?(?=^#|\Z)", text, re.M | re.S)
    assert found is not None
    return found.group()


def g1_table(text):
    """The rows of the table in step G1's Deviation: each row's number, what it reads and what the operator does."""
    return [(int(number), shown.strip(), act.strip()) for number, shown, act in TABLE_ROW.findall(g1_step(text))]


def g1_outside_table(text):
    """Step G1's Deviation without the lines of its table, each run of whitespace as one blank."""
    field = re.search(r"^- \*\*Deviation:\*\* (.*?)(?=^- \*\*|\Z)", g1_step(text), re.M | re.S)
    assert field is not None
    return " ".join(" ".join(line for line in field.group(1).split("\n") if not line.startswith("  |")).split())


def step_field(text, step, field):
    """The field `field` of step `step` in a runbook's `text`, each run of whitespace as one blank: what follows the
    field's mark, up to the step's next field or the step's end."""
    found = re.search(rf"^### Step {step}: .*?(?=^#|\Z)", text, re.M | re.S)
    assert found is not None, step
    part = re.search(rf"^- \*\*{re.escape(field)}:\*\* (.*?)(?=^- \*\*|\Z)", found.group(), re.M | re.S)
    assert part is not None, (step, field)
    return " ".join(part.group(1).split())


def header_row(text, name):
    """The content cell of the row `name` in a runbook's header table."""
    row = re.search(rf"^\| {re.escape(name)} \| (.*) \|$", text, re.M)
    assert row is not None, name
    return row.group(1)


ESCALATION = re.compile(r"\{escalation_[a-z_]+\}")


def unescalated(text):
    """The escalation parameters a runbook's `text` names and the Escalation row of its header omits, sorted. The row
    says where to go when a step deviates, as parameters, so each contact a decision row or a step sends the operator
    to is one the row declares."""
    return sorted(set(ESCALATION.findall(text)) - set(ESCALATION.findall(header_row(text, "Escalation"))))


SEALED_LABEL = re.compile(r"`(zones\.[a-z0-9_.*-]+)`")
PRINTED_LABELS = ("zones.gate.",)


def sealed_unmarked(rows, entries, read):
    """Each alarm row, as (id, file), whose index entry is an investigation guide and whose decision-table line names
    in its first-read cell a label of the sealed status (`zones.` and the field's path) that `status.json` prints
    under no name of its own, where that cell lacks the words `status.sealed` or the mark `rd.TBD`. `status.json`
    prints the gate (PRINTED_LABELS), so a cell that names the gate's labels alone owes neither. No command shows an
    operator a field of the sealed status, so a first read of one says where the field lives and that its read is
    blocked. `read` maps a guide's repository path to its text."""
    guides = {e["id"]: e["file"] for e in entries if e["kind"] == "investigation"}
    found = []
    for row in rows:
        path = guides.get(row["runbook"])
        if path is None:
            continue
        first = "".join((decision_cells(read(path), row["id"]) or [])[3:4])
        sealed = [label for label in SEALED_LABEL.findall(first) if not label.startswith(PRINTED_LABELS)]
        if sealed and not ("`status.sealed`" in first and rd.TBD in first):
            found.append((row["id"], path))
    return found


def journal_unread(rows, entries, read):
    """Each alarm row, as (id, file), that reads the reconciler's own store alarm (its `signal` is STORE_ALARM), whose
    index entry is an investigation guide, and whose decision-table line does not name the journal's
    `ClientWithdrawn` line ahead of every other name in its first-read cell: the cell's first code span is another
    one, or the cell or the line is absent. The service ends its run on every such alarm. A publish that fails on
    the withdrawing tick can replace `status.sealed`, which the alarm reads, and leave `status.json` at the tick
    before, so the journal line is the read that decides, and a cell that names a status field ahead of it sends
    the reader to the stale document first. `read` maps a guide's repository path to its text."""
    guides = {e["id"]: e["file"] for e in entries if e["kind"] == "investigation"}
    found = []
    for row in rows:
        path = guides.get(row["runbook"])
        if path is None or row["signal"] != STORE_ALARM:
            continue
        first = CODE_SPAN.search("".join((decision_cells(read(path), row["id"]) or [])[3:4]))
        if first is None or first.group() != JOURNAL_LINE:
            found.append((row["id"], path))
    return found


WARM_UP_FLAG = "zones.flags.warm-up"


def passages(text):
    """The passages of a guide's `text`, each with its runs of whitespace as one blank: a line that leads with `|`,
    by itself, and each run of other lines up to an empty line or a table line."""
    found, run = [], []
    for line in [*text.splitlines(), ""]:
        if line.strip() and not line.startswith("|"):
            run.append(line)
            continue
        if run:
            found.append(" ".join(" ".join(run).split()))
            run = []
        if line.strip():
            found.append(" ".join(line.split()))
    return found


def unheld(rows, entries, read):
    """Each alarm row, as (id, file), whose guard names the warm-up hold (WARM_UP_FLAG), whose index entry is an
    investigation guide, and which that guide leaves untold or tells without the hold: no passage of the guide
    (`passages`) names the row's id beside the words `this tree`, or one that does has no sentence (`sentences`)
    that holds the word `warm-up` and the word `quiet`. On this tree's service the report source answers for no
    host, so the hold stays on for a run whose every admitted directory listed a host in the zone, and the hold
    keeps every record of such a row from its series. So the guide says what the row does on this tree, which is
    to stay quiet, and names the hold in the sentence that says so: a passage that names the hold and says the row
    fires under it tells the reader the opposite. `read` maps a guide's repository path to its text."""
    guides = {e["id"]: e["file"] for e in entries if e["kind"] == "investigation"}
    found = []
    for row in rows:
        path = guides.get(row["runbook"])
        if path is None or not any(guard["field"] == WARM_UP_FLAG for guard in row["guard"]):
            continue
        told = [passage for passage in passages(read(path))
                if "this tree" in passage and row["id"] in NAMED_ID.findall(passage)]
        if not told or not all(any("warm-up" in part and "quiet" in part for part in sentences(passage))
                               for passage in told):
            found.append((row["id"], path))
    return found


def committed(path):
    """The committed bytes of repository `path`, decoded as UTF-8."""
    return (ROOT / path).read_text(encoding="utf-8")


def indexed_files():
    """The repository path of the file each entry of the committed runbook index names, by the entry's id."""
    return {entry["id"]: entry["file"] for entry in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}


def root_version(source, name):
    """The value of the `u16` constant `name` in the root block's source text `source`."""
    found = re.search(rf"^pub\(crate\) const {name}: u16 = 0x([0-9a-fA-F]{{4}});$", source, re.M)
    assert found is not None, name
    return int(found.group(1), 16)


def stray_root_versions(source, runbooks):
    """Each `(file, literal)` of `runbooks`, a mapping of path to text, whose four-digit hexadecimal literal lies
    above the root block's `VERSION` in `source` and differs from its `SECTORED`, in file order."""
    version, sealed = root_version(source, "VERSION"), root_version(source, "SECTORED")
    stray = []
    for file, text in runbooks.items():
        for literal in sorted(set(re.findall(r"0x[0-9a-fA-F]{4}\b", text))):
            if int(literal, 16) > version and int(literal, 16) != sealed:
                stray.append((file, literal))
    return stray


def indexed_runbooks():
    """The committed text of each file an entry of the runbook index names, by its repository path. The index admits
    a runbook at any path below the runbook directory and under any name (`rd.runbook_file`), so a pattern over the
    directory's own files could leave an indexed runbook unread by a rule that holds for every runbook."""
    return {file: committed(file) for file in sorted(set(indexed_files().values()))}


class RouteGuides(unittest.TestCase):
    def test_every_committed_alarm_row_is_routed_and_every_paging_row_reaches_a_procedure(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(unrouted(catalog["rows"], entries, committed), [])
        guides = {f"RB-route-{route}": f"{rd.RUNBOOKS}RB-route-{route}.md" for route in catalog["routes"]}
        self.assertEqual({e["id"]: e["file"] for e in entries if e["kind"] == "investigation"}, guides)
        self.assertEqual([e["id"] for e in entries if e["kind"] != "investigation" and e["file"] in guides.values()],
                         [])
        self.assertTrue(any(r["severity"] == "page" and r["runbook"] in guides for r in catalog["rows"]))

    def test_each_committed_guide_declares_the_read_role_of_each_read_its_text_makes(self):
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        guides = [e["file"] for e in entries if e["kind"] == "investigation"]
        self.assertEqual({file: lacks for file in guides if (lacks := undeclared(committed(file)))}, {})
        self.assertTrue(any("(README.md#reading-a-store-record)" in committed(file).partition("### Step")[0]
                            for file in guides))
        table = ("| Required access | `{report_viewer}`; `{state_dir}`. |\n| `handoff-due` | ticket | x | "
                 "`entries.roll_due`, the shard record's standby | Observation |\n### Step G1\n")
        self.assertEqual(undeclared(table), ["{store_read_role}"])
        linked = table.replace("the shard record's standby", "[a record](README.md#reading-a-store-record)")
        self.assertEqual(undeclared(linked), ["{store_read_role}"])
        for spelled in ("(./README.md#reading-a-store-record)", "(<README.md#reading-a-store-record>)",
                        '(README.md#reading-a-store-record "a record")'):
            with self.subTest(spelled):
                self.assertEqual(undeclared(linked.replace("(README.md#reading-a-store-record)", spelled)),
                                 ["{store_read_role}"])
        self.assertEqual(undeclared(table.replace("`{state_dir}`.", "`{state_dir}`; `{store_read_role}`.")), [])
        self.assertEqual(undeclared(table.replace("`{report_viewer}`; ", "").replace("x", "`status.json`")
                                    .replace("### Step G1", "([a report](README.md#reading-a-host-report))")),
                         ["{store_read_role}", "{report_viewer}"])
        wrapped = table.replace("the shard record's standby |", "x |") + "It reads the shard record's\nstandby.\n"
        self.assertEqual(undeclared(wrapped), ["{store_read_role}"])
        for mark in ("`status.json`", "[the status](README.md#reading-the-reconciler-status)",
                     "the journal under `{state_dir}`"):
            status = table.replace("; `{state_dir}`", "").replace("the shard record's standby", mark)
            self.assertEqual(undeclared(status), ["{state_dir}"], mark)
            self.assertEqual(undeclared(status.replace("`{report_viewer}`.", "`{report_viewer}`; `{state_dir}`.")), [],
                             mark)
        for mark in ("`aws ec2 describe-volumes --volume-ids <volume>`", "`--profile {ec2_read_profile}`"):
            listed = table.replace("the shard record's standby", mark)
            self.assertEqual(undeclared(listed), ["{ec2_read_role}"], mark)
            self.assertEqual(undeclared(listed.replace("`{state_dir}`.", "`{state_dir}`; `{ec2_read_role}`.")), [],
                             mark)

    def test_the_committed_fire_drill_walks_no_runbook_and_lists_none(self):
        drill = package(LIVE["gamedays"], "GD-14")
        self.assertIn("the response of a person", drill["not_claimed"])
        self.assertEqual(drill["runbooks"], [])
        self.assertIn("links the runbook its catalog row names", " ".join(h["clause"] for h in drill["hypothesis"]))
        self.assertIn("every runbook a drilled alarm's catalog row names", " ".join(drill["prerequisites"]))

    def test_each_committed_guide_names_its_counter_rows_in_the_deviation_of_step_g1(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(still_counts(catalog["rows"], entries, committed), [])
        guides = {e["id"] for e in entries if e["kind"] == "investigation"}
        self.assertTrue(any(r["condition"]["op"] == "delta" and r["runbook"] in guides for r in catalog["rows"]))

    def test_a_guide_whose_step_g1_deviation_omits_a_counter_row_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-telemetry.md"
        entries = [{"id": "RB-route-telemetry", "file": guide, "kind": "investigation"},
                   {"id": "RB-attach-slots", "file": f"{rd.RUNBOOKS}RB-attach-slots.md", "kind": "procedure"}]
        rows = [{"id": a, "runbook": slug, "condition": {"op": op}} for a, slug, op in (
            ("report-forged", "RB-route-telemetry", "delta"), ("host-silent", "RB-route-telemetry", "positive"),
            ("attach-failed", "RB-attach-slots", "delta"))]
        steps = ("### Step G1: Read\n\n- **Effect:** READ-ONLY\n- **Deviation:** {}\n- **Evidence:** {}\n\n"
                 "### Step G2: Open\n\n- **Deviation:** {}\n")
        named = "the condition ended.\n  `report-forged`: a still count does not end it."
        self.assertEqual(still_counts(rows, entries, lambda path: steps.format(named, "the field", "none")), [])
        for text in (steps.format("the condition ended.", "`report-forged`", "none"),
                     steps.format("the condition ended.", "the field", "`report-forged`"),
                     steps.format("`report-forgeds`", "the field", "none"),
                     "### Step G1: Read\n\n- **Evidence:** the field\n\n### Step G2: Open\n\n- **Deviation:** "
                     "`report-forged`\n",
                     "`report-forged`\n"):
            self.assertEqual(still_counts(rows, entries, lambda path, t=text: t), [("report-forged", guide)], text)

    def test_each_committed_guide_reads_the_journal_first_for_a_row_on_the_reconcilers_store_alarm(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(journal_unread(catalog["rows"], entries, committed), [])
        guides = {e["id"] for e in entries if e["kind"] == "investigation"}
        judged = {r["id"] for r in catalog["rows"] if r["signal"] == STORE_ALARM and r["runbook"] in guides}
        self.assertLessEqual({"store-regression-reconciler", "store-instance-change-reconciler"}, judged)

    def test_a_guide_whose_row_on_the_reconcilers_store_alarm_reads_the_status_first_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-store.md"
        entries = [{"id": "RB-route-store", "file": guide, "kind": "investigation"},
                   {"id": "RB-store-degraded", "file": f"{rd.RUNBOOKS}RB-store-degraded.md", "kind": "procedure"}]
        rows = [{"id": a, "runbook": slug, "signal": signal} for a, slug, signal in (
            ("store-instance-change-reconciler", "RB-route-store", STORE_ALARM),
            ("store-instance-change", "RB-route-store", "entries.watermark"),
            ("store-unknown-rate-reconciler", "RB-store-degraded", STORE_ALARM))]
        line = "| `{}` | page | x | {} | [RB-store-degraded](RB-store-degraded.md#store-restore) |\n"
        host = line.format("store-instance-change", "`entries.watermark`")
        journal = "the journal's last `ClientWithdrawn` line, then `store_alarm`"
        named = line.format("store-instance-change-reconciler", journal)
        self.assertEqual(journal_unread(rows, entries, lambda path: named + host), [])
        # The status alone, the status ahead of the journal line, the journal line named in another cell, no line
        # and a line of another shape each leave the row's first read at a document that can hold the tick before.
        for text in (line.format("store-instance-change-reconciler", "`store_alarm`"),
                     line.format("store-instance-change-reconciler",
                                 "`store_alarm`, then the journal's last `ClientWithdrawn` line"),
                     line.format("store-instance-change-reconciler",
                                 "`status.json`, whose `store_alarm` the journal's last `ClientWithdrawn` line confirms"),
                     named.replace("| x |", f"| {journal} |").replace(f"| {journal} | [", "| `store_alarm` | ["),
                     "",
                     f"| `store-instance-change-reconciler` | page | {journal} |\n"):
            self.assertEqual(journal_unread(rows, entries, lambda path, t=text: t + host),
                             [("store-instance-change-reconciler", guide)], text)

    def test_the_committed_store_guide_sends_a_host_log_withdrawal_that_reads_clear_again_to_the_step_that_escalates_it(
            self):
        # A host owner's client that withdrew under `log` ends with its incarnation, and the next incarnation's
        # client starts admitted over the watermark log as it stands. So `clear` on a later report shows no repair,
        # and step G1 sends that read to step L1 of the store runbook, whose Deviation records it and escalates.
        step = STEP_G1.search(committed(f"{rd.RUNBOOKS}RB-route-store.md"))
        deviation = step and STEP_DEVIATION.search(step.group())
        assert deviation is not None
        text = " ".join(deviation.group(1).split())
        with self.subTest("the read that is no end of the condition"):
            self.assertIn("`store-regression` on an entry that read `log` and reads `clear` on a later report", text)
        with self.subTest("the entry that left the report is no end of the condition either"):
            self.assertIn("or that a later report no longer holds", text)
        with self.subTest("the code that starts the next client admitted"):
            self.assertIn("`Client::open` in `storage/store/client.rs`", text)
        sent = [part for part in sentences(text)
                if ("RB-store-degraded.md", "step-l1-read-the-withdrawal") in GUIDE_LINK.findall(part)]
        with self.subTest("the step that records the entry and escalates"):
            self.assertEqual(["shows no repair of the log" in part for part in sent], [True])

    def test_each_committed_guide_says_what_a_row_under_the_warm_up_hold_does_on_this_tree_and_names_the_hold(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(unheld(catalog["rows"], entries, committed), [])
        guides = {e["id"] for e in entries if e["kind"] == "investigation"}
        self.assertTrue(any(guard["field"] == WARM_UP_FLAG for r in catalog["rows"] if r["runbook"] in guides
                            for guard in r["guard"]))

    def test_the_committed_standby_capacity_guide_ends_the_warm_up_hold_for_a_run_that_admitted_a_hostless_directory(
            self):
        # The survey's flag for the reports latches: one tick whose admitted directory lists no host in the zone
        # sets it for the rest of the run. So the four guarded rows can fire in a run that admitted such a
        # directory at some tick, also once a later directory lists a host.
        closing = passages(committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md"))[-1]
        for mark in ("in a run that admitted a directory with no host in the zone at some tick", "latches",
                     "`survey` in `failover/zone_loop/plan.rs`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, closing.partition("A row of the four fires on this tree only")[2])
        with self.subTest("the hold's end is not tied to the directory of the tick that ended it"):
            self.assertNotIn("whose warm-up hold ended on an admitted directory", closing)

    def test_a_guide_that_leaves_a_row_under_the_warm_up_hold_untold_or_tells_it_without_the_hold_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-standby-capacity.md"
        entries = [{"id": "RB-route-standby-capacity", "file": guide, "kind": "investigation"},
                   {"id": "RB-census", "file": f"{rd.RUNBOOKS}RB-census.md", "kind": "procedure"}]
        held = [{"field": WARM_UP_FLAG, "in": [True]}, {"field": "zones.flags.store", "in": [False]}]
        rows = [{"id": a, "runbook": slug, "guard": guard} for a, slug, guard in (
            ("fresh-held-zone-host", "RB-route-standby-capacity", held),
            ("need-fresh", "RB-route-standby-capacity", held[1:]),
            ("census-refused-full", "RB-census", held))]
        fires = ("On the service of this\ntree `fresh-held-zone-host` fires with any fresh need, as `need-fresh` and\n"
                 "`census-refused-full` do.\n")
        quiet = fires.replace("fires with", "stays quiet under the warm-up hold with")
        line = "| `fresh-held-zone-host` | ticket | It fires on this tree. | `holds.zone_host` | Observation. |\n"
        other = "| `need-fresh` | ticket | The row guards on no `zones.flags.warm-up`. | x | Observation. |\n"
        # The hold is named in each passage that says what the row does on this tree, in a table line as outside one;
        # a passage that names the row and says nothing of this tree owes no word of the hold.
        for text in (quiet, quiet + "\n`fresh-held-zone-host` counts a fresh need.\n",
                     line.replace("It fires", "The row guards on `zones.flags.warm-up` and stays quiet") + other):
            self.assertEqual(unheld(rows, entries, lambda path, t=text: t), [], text)
        # Told without the hold, to fire and to stay quiet, in a paragraph, in a table line whose neighbor names the
        # hold, and in one passage of two; told to fire under the hold, in a paragraph, beside a sentence that is
        # quiet about another thing, and in a table line; and untold: named in no passage, in a passage that says
        # nothing of this tree, and in another passage than the words.
        contrary = fires.replace("fires with", "fires while the warm-up hold stays on with")
        for text in (fires, fires.replace("fires with", "stays quiet with"), line + other, quiet + "\n" + fires,
                     contrary,
                     contrary.rstrip() + " The page stays quiet at night.\n",
                     line.replace("It fires", "The row guards on `zones.flags.warm-up` and fires"), "",
                     fires.replace("of this\ntree", "of a\nwired tree"),
                     "On the service of this tree the warm-up hold stays on.\n\n`fresh-held-zone-host` is quiet.\n",
                     quiet.replace("`fresh-held-zone-host`", "`fresh-held-zone-hosts`")):
            self.assertEqual(unheld(rows, entries, lambda path, t=text: t), [("fresh-held-zone-host", guide)], text)

    def test_the_committed_deploy_guide_sends_each_restart_label_to_the_procedure_of_the_request_it_ends(self):
        # The planned-exit machine restarts `planned` only for a requested same-host restart or a roll, and a
        # transfer only `transfer-refused` or `transfer-unknown`. So the label names the request that ended: a wave's
        # restart is watched in RB-wave, and a handoff's transfer in RB-handoff after the record read an unknown
        # write asks for.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-deploy.md"), "exit-restarting")
        assert cells is not None
        with self.subTest("Means"):
            self.assertIn("`Planned::withdrawn` in `failover/planned/machine.rs`", cells[2])
        wave, handoff = ("RB-wave.md", "step-3-watch-the-wave"), ("RB-handoff.md", "step-3-watch-the-exit")
        for label, links in (("restarting-planned", [wave]), ("restarting-transfer-refused", [handoff]),
                             ("restarting-transfer-unknown", [("RB-unknown-write.md", ""), handoff])):
            with self.subTest("Procedure", label=label):
                self.assertEqual([GUIDE_LINK.findall(part) for part in sentences(cells[4]) if f"`{label}`" in part],
                                 [links])

    def test_the_committed_telemetry_guide_reads_a_missing_producer_by_the_agents_seal_and_health_rules(self):
        # The gauge counts each owned role with no sealed entry of a phase other than `Standby`, a held restart's
        # among them. The health bit falls with no wait for a held process, a parked or closing one included; the
        # restart grace bounds silence alone.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-telemetry.md"), "producer-missing")
        assert cells is not None
        with self.subTest("Means"):
            self.assertIn("`Agent::seal` in `host/agent.rs`", cells[2])
        for mark in ("`Agent::healthy`", "phase `held`", "parked and closing included"):
            with self.subTest("Procedure, the held case ahead of the grace", mark=mark):
                self.assertIn(mark, cells[4].partition("`RESTART_GRACE_US`")[0])
        with self.subTest("Procedure, the bit falls for more than a process silent past the grace"):
            self.assertNotIn("Any other missing producer does not lower the health bit", cells[4])
        # The host has one health bit, which any of its roles whose record names a standby on another host can
        # lower. A record that names no such standby adds nothing to it and does not hold it up.
        for mark in ("adds nothing to the host's health bit", "another shard of the host can still lower"):
            with self.subTest("Procedure, a record that names no standby on another host", mark=mark):
                self.assertIn(mark, cells[4])
        with self.subTest("Procedure, one such record does not keep the host's bit up"):
            self.assertNotIn("the bit does not fall", cells[4])

    def test_the_committed_telemetry_guide_classes_a_silent_shard_as_the_builder_does_and_blocks_the_sealed_read(self):
        # The builder reads a shard `Blocked` on a held restart's diagnostic entry in the owner's fresh report, and
        # reads the owner's entry only for the shard's active volume. The count and the rows the row reads first are
        # fields of the sealed status alone, whose read is blocked.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-telemetry.md"), "shard-silent")
        assert cells is not None
        for mark in ("`held_entry` in `failover/zone_loop/observe.rs`", "`2E - 2`", "active volume"):
            with self.subTest("Read first, the builder's rule", mark=mark):
                self.assertIn(mark, cells[3])
        with self.subTest("Read first, the sealed status's fields"):
            self.assertIn(rd.TBD, cells[3].partition("ONE-CLASSIFICATION")[0])
        with self.subTest("Procedure, the count while the sealed read is blocked"):
            self.assertIn("record the alarm record in its place and escalate with it", cells[4])

    def test_the_committed_recovery_guide_says_which_row_reports_a_chain_that_stays_at_its_cap(self):
        # A full chain refuses the next tenure's suffix reservation. A tenure with a capture policy then holds a
        # closed log and owes the Publish that reopens it, which its entry reports, so `publication-stuck` follows it;
        # an owner with no capture policy stops and this row alone reports it; and an open log raises the field from
        # its own capacity, so no row follows a full chain under it. The row names the fields to compare across
        # reports, and its escalation.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-recovery.md"), "chain-at-cap")
        assert cells is not None
        with self.subTest("Procedure, no promise that `publication-stuck` follows every chain that does not shorten"):
            self.assertNotIn("`publication-stuck` if it does not", cells[4])
        for mark in ("`publication_due` in `storage/recovery/suffix.rs`", "`settle` in `host/duties.rs`",
                     "`{escalation_owner}`",
                     "`publication-stuck` fires when the state lasts six reports",
                     "this row alone reports it",
                     "no row reports a chain that stays at its cap under an open log"):
            with self.subTest("Procedure", mark=mark):
                self.assertIn(mark, cells[4])
        for field in ("`entries.checkpoint_age_us`", "`entries.publication_due`", "`entries.suffix.blocks`"):
            with self.subTest("Read first, whether a publication is owed and can run", field=field):
                self.assertIn(field, cells[3])

    def test_the_committed_device_guide_routes_a_lost_volume_that_stands_behind_a_retirement_request(self):
        # The status counts each read shard's active volume by its health whatever the row's state, and the plan
        # reads a retirement request ahead of the receipt and of the volume's health. So `volume-lost` can page for a
        # volume whose row reads `RetirementRequested`: the row reads that state, routes it, and no step records the
        # page as ended on the four loss states alone.
        text = committed(f"{rd.RUNBOOKS}RB-route-device.md")
        cells = decision_cells(text, "volume-lost")
        assert cells is not None
        for mark in ("`Builder::shard` in `failover/report/status/build.rs`", "`assess` in `failover/zone_loop/plan.rs`",
                     "`replacements`"):
            with self.subTest("Means", mark=mark):
                self.assertIn(mark, cells[2])
        with self.subTest("Read first"):
            self.assertIn("`RetirementRequested`", cells[3])
        retired = cells[4].partition("A row that reads `RetirementRequested`:")[2]
        with self.subTest("Procedure, the request goes to RB-retirement and the list to step 1 of RB-correlated-hold"):
            self.assertEqual([GUIDE_LINK.findall(part) for part in sentences(retired)],
                             [[("RB-retirement.md", "")], [("RB-correlated-hold.md", "")], [("RB-retirement.md", "")]])
        # Step 1 of RB-correlated-hold expects two impaired or lost volumes, and its Deviation for one volume speaks
        # of a held replacement. A lone loss behind a retirement request meets neither, so the row ends that
        # procedure there and sends the request to RB-retirement, whose Entry conditions admit the row's state.
        for mark in ("which its Entry conditions admit by the row's state", "reads `replacement#<shard>` behind it",
                     "with two or more volumes in that list, or with a receipt that reads `held: true`",
                     "With the row's volume alone in the list and no held receipt",
                     "stop that procedure there and follow [RB-retirement](RB-retirement.md) alone"):
            with self.subTest("Procedure, a loss alone behind the request", mark=mark):
                self.assertIn(mark, retired)
        with self.subTest("Procedure, the request step 3 holds"):
            self.assertIn("whose step 3 first holds a `foreign-format` request with a root version of `0x8005` or "
                          "unread, or a newer build's root while a rollback is open, at no exit, whatever the list "
                          "reads", retired)
        for mark in ("for a request that step 3's first decision holds, that procedure's steps 1 and 2 read and "
                     "record only, release nothing and escalate, and its step 4 leaves the shard's receipt held",
                     "for every other request, with two or more volumes in that list, or with a receipt that reads "
                     "`held: true`, that procedure goes on from its step 1 beside the retirement"):
            with self.subTest("Procedure, the hold ahead of the correlated-hold continuation", mark=mark):
                self.assertIn(mark, retired)
        release = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        for field, mark in (
                ("Deviation", "The shard's row reads `RetirementRequested` and step 3 of "
                              "[RB-retirement](RB-retirement.md#step-3-choose-the-exit) holds its request at its first "
                              "decision"),
                ("Deviation", "steps 1 and 2 read and record for that shard, release nothing, and escalate to "
                              "`{escalation_owner}`"),
                ("Deviation", "The hold of one shard stops no release of another shard's receipt"),
                ("Deviation", "An owner entry that is missing or unread does not show the hold resolved")):
            with self.subTest("RB-correlated-hold step 2 stops at a request step 3 holds", mark=mark):
                self.assertIn(mark, step_field(release, "2", field))
        for mark in ("One more read applies only to a shard whose row reads `RetirementRequested`, or last read it, "
                     "with a `foreign-format` request that step 3 of "
                     "[RB-retirement](RB-retirement.md#step-3-choose-the-exit) holds at its first decision",
                     "read its owner entry again now, before this attempt and before every retry, release nothing "
                     "while the entry still raises that request, and escalate to `{escalation_owner}`",
                     "a missing or unread owner entry of such a shard keeps its receipt held",
                     "For every other shard this target proof is the list above alone"):
            with self.subTest("RB-correlated-hold step 4, the target proof", mark=mark):
                self.assertIn(mark, step_field(release, "4", "Target proof"))
        hold = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        with self.subTest("the invariant the row states"):
            self.assertEqual(step_field(hold, "1", "Expected invariant"),
                             "at least two volumes read impaired or lost.")
        retirement = committed(f"{rd.RUNBOOKS}RB-retirement.md")
        with self.subTest("the state RB-retirement admits"):
            self.assertIn("a shard row whose state reads `RetirementRequested`",
                          header_row(retirement, "Entry conditions"))
        # RB-retirement leaves a loss the reconciler judged to RB-correlated-hold. A request whose active volume
        # also reads lost is the request's to serve, so the Applies to row admits it and excludes the loss only
        # where no request stands beside it.
        applies = header_row(retirement, "Applies to / excludes")
        for mark in ("A request whose active volume also reads lost is served here",
                     "except a `foreign-format` request whose root version reads `0x8005` or is unread, or a newer "
                     "build's root while a rollback is open, which step 3 holds at no exit with the volume retained",
                     "`assess` in `failover/zone_loop/plan.rs`",
                     "a loss the reconciler judged from EC2 evidence with no retirement request beside it"):
            with self.subTest("RB-retirement, Applies to / excludes", mark=mark):
                self.assertIn(mark, applies)
        # Step 3 chooses its exit from the entry's labels and reads no EC2 state. For a lost active volume it
        # names the exit by the zone's list: exit B for a loss alone, since exit A restarts the owner on the same
        # volume, and neither exit before the zone's diagnosis where another volume reads impaired or lost.
        exit_of = step_field(retirement, "3", "Action")
        # A `RetirementRequested` row beside a volume in `error` shows no match of the two: the row prints no
        # volume. So the rule for a lost active volume applies only to a request whose volume id, read in the
        # shard record, the zone's list reads lost, and step G1 of the device guide records the match as unread.
        for mark in ("This rule applies only where the request's volume id, which step 1 read in the shard record, "
                     "is a volume that list holds in state `error`, impaired or lost",
                     "one pass of the list is one observation, on which a volume in `error` reads impaired",
                     "A request whose volume the list does not show in state `error` takes the rules above",
                     "While the match is unread, take neither exit and escalate to `{escalation_owner}`"):
            with self.subTest("RB-retirement step 3, the match of the request's volume", mark=mark):
                self.assertIn(mark, exit_of)
        for mark in ("the two reads together do not show that it is", "record the match as unread",
                     "applies its rule for a lost active volume only to a request whose volume the zone's list "
                     "holds in state `error`",
                     "holds first a `foreign-format` request whose root version reads `0x8005` or is unread, or a "
                     "newer build's root while a rollback is open"):
            with self.subTest("step G1 Deviation, the match of the row's volume", mark=mark):
                self.assertIn(mark, step_field(text, "G1", "Deviation"))
        # The match on state `error` keeps the request off exit A. Exit B needs the loss itself: the list reads
        # the volume lost only on `loss_ticks` complete observations in a row, and until then neither exit is taken.
        for mark in ("Exit B waits for the loss itself",
                     "take it only once the list reads that volume lost, in state `error` on `loss_ticks` complete "
                     "observations in a row",
                     "Until then the volume reads impaired: take neither exit and read the list again"):
            with self.subTest("RB-retirement step 3, the loss before exit B", mark=mark):
                self.assertIn(mark, exit_of)
        for mark in ("A request whose active volume the loop reads lost",
                     "whatever cause step 2 read, unless the first decision holds it",
                     "With that volume alone in the list and no held receipt behind the row: exit B",
                     "exit A's restart reads the same volume active (step 5)",
                     "With another impaired or lost volume in the list, or a held receipt: take neither exit yet",
                     "find this volume lost on its own evidence",
                     # RB-correlated-hold stops at its step 2 where no receipt stands behind the row, so the
                     # diagnosis of that case is step 3's own: the provider's case and the escalation.
                     "Where that procedure stops at its step 2 short of step 3, it reaches no diagnosis",
                     'with no receipt ("No item", the case on this tree)', "a receipt that reads `held: false`",
                     "one whose request's generation is not one above the shard record's",
                     "Make the diagnosis here in each of the three",
                     "open a case with `{escalation_provider}` that names every impaired or lost volume of the list",
                     "escalate to `{escalation_owner}` with the list, the request and the case id",
                     "Take exit B once the provider's diagnosis and `{approver}` find this volume lost"):
            with self.subTest("RB-retirement step 3, a lost active volume", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("RB-retirement step 3, the loss rule names no exit for a held request"):
            self.assertNotRegex(exit_of, r"whatever cause step 2 read(?!, unless the first decision holds it)")
        # Exit B's flip passes every receipt but a held one at `Created` with its target, and a later replacement
        # refuses over a receipt left at `Issued` or at `Created` with a volume the record does not name. So
        # exit B is gated on the receipt's phase.
        for mark in ("`unheld` in `failover/reconcile.rs`", "`prior` in the same file",
                     "take exit B only with no receipt, with one at `Open`, or with one at `Created` whose volume "
                     "the shard record names active or spare or whose volume's record reads retired",
                     "With a receipt at `Issued`, or at `Created` with another volume whose record is short of "
                     "retired, take neither exit and escalate to `{escalation_owner}` with the receipt",
                     "A held receipt at `Created` with the spare makes the flip refuse `Held` until",
                     "exit B follows the release"):
            with self.subTest("RB-retirement step 3, the receipt behind the row", mark=mark):
                self.assertIn(mark, exit_of)
        with self.subTest("RB-correlated-hold step 2 stops where no receipt stands"):
            self.assertIn("No item: no receipt exists", step_field(hold, "2", "Deviation"))
        for mark in ("the receipt reads `held: false`: nothing to release; stop",
                     "The request's generation is more than one above the record's",
                     "The request's generation is at or below the shard record's"):
            with self.subTest("RB-correlated-hold step 2 stops short of step 3", mark=mark):
                self.assertIn(mark, step_field(hold, "2", "Deviation"))
        with self.subTest("RB-retirement declares the provider for step 3"):
            self.assertIn("`{escalation_provider}` for the zone's diagnosis of a lost active volume (step 3)",
                          header_row(retirement, "Escalation"))
        for anchor in ("step-1-list-the-zones-impaired-and-lost-volumes", "step-3-diagnose-the-zone",
                       "step-4-release-the-hold"):
            with self.subTest("RB-retirement step 3, the steps of RB-correlated-hold it names", anchor=anchor):
                self.assertIn(("RB-correlated-hold.md", anchor), GUIDE_LINK.findall(exit_of))
                self.assertIn(anchor, rd.anchors(hold))
        ended = step_field(text, "G1", "Deviation")
        for mark in ("`RetirementRequested`", "no volume in state `error`"):
            with self.subTest("step G1 Deviation", mark=mark):
                self.assertIn(mark, ended)
        with self.subTest("step G2 Deviation"):
            self.assertEqual(step_field(text, "G2", "Deviation"),
                             'the row reads "Observation": record the reading and escalate as it says.')

    def test_the_committed_device_guide_decides_a_lost_volume_page_by_one_table_with_one_end(self):
        text = committed(f"{rd.RUNBOOKS}RB-route-device.md")
        rows = g1_table(text)
        with self.subTest("the table holds rows 1 to 12, in order"):
            self.assertEqual([number for number, _, _ in rows], list(range(1, 13)))
        closing = [number for number, _, act in rows if PAGE_END.search(act)]
        with self.subTest("one row's act records the end, and it is the last"):
            self.assertEqual(closing, [12])
            self.assertEqual(rows[-1][2], "Record the condition as ended.")
        outside = g1_outside_table(text)
        lone = ("\"lone loss\" means: keep the page open and take the volume, with its shard row where one is known, "
                f"to {LONE_LOSS}")
        reads = "\"Two further reads\" means `loss_ticks` (2) further reads in a row that show the same."
        for mark in (lone, reads):
            with self.subTest("the table's two terms, a route and a count of reads", mark=mark):
                self.assertIn(mark, outside)
        for number, _, act in rows[:9]:
            with self.subTest("the act names a bounded next read or a route", row=number):
                self.assertTrue("two further reads" in act or "lone loss" in act or GUIDE_LINK.search(act), act)
        for number, _, act in rows[9:11]:
            with self.subTest("the act changes S and nothing else", row=number):
                self.assertTrue(re.search(r"\bleaves S\b|\bplace in S\b", act) and not GUIDE_LINK.search(act), act)
        cells = decision_cells(text, "volume-lost")
        assert cells is not None
        scanned = [("the decision table's cell", cell) for cell in cells]
        scanned += [("step G1 Action", part) for part in sentences(step_field(text, "G1", "Action"))]
        scanned += [("step G1 Deviation outside the table", part) for part in sentences(outside)]
        for place, part in scanned:
            with self.subTest("no closing instruction outside the table's last row", place=place, part=part[:60]):
                self.assertIsNone(PAGE_END.search(part))
        for mark in ("the field no longer reads it. For `volume-lost`, the table below decides what the operator "
                     "does, and row 12 alone gives the page's last act.",
                     "S is the set of volumes this page recorded in state `error` and, once the decoder reads the "
                     "shard records, the active volume of each record, the device of a record of `Instance` reach "
                     "among them only where the listing shows it.",
                     "Read rows 1 to 4 first, in order: a row that holds is acted on, and under row 3 the rows "
                     "behind it still apply.",
                     "Then apply row 11, so that a record's completed replacement is judged in the old volume's "
                     "place, then row 10, then rows 5 to 8 for each volume of S and row 9, and take row 12 only "
                     "where it holds.",
                     "Row 12 is this page's one end.",
                     "While the decoder is blocked, no page reaches row 12: a volume in state `error` goes by row 5 "
                     "and a listing with none goes by row 9, each to the escalation.",
                     "Row 12 speaks of the volumes the listings show: the device of a record of `Instance` reach "
                     "that no listing shows is not judged by this page, and where the decoder reads such a record "
                     "on a `volume-lost` page the operator notes it as unjudged beside row 12's record."):
            with self.subTest("the field around the table", mark=mark):
                self.assertIn(mark, outside)
        bound = ("Where six reads of this step in all have passed since the page opened without row 12 or an "
                 f"escalation, take the page to {LONE_LOSS[:-1]}, with what each read showed; the count does not "
                 "start again when the reading changes.")
        with self.subTest("one bound for the whole page, under the table and behind the blocked decoder's sentence"):
            under = outside.partition("Row 12 is this page's one end.")[2]
            self.assertTrue(0 <= under.find("no page reaches row 12") < under.find(bound))
        with self.subTest("the field opens with the table and gives no rule ahead of it"):
            self.assertTrue(outside.startswith("the field no longer reads it. For `volume-lost`, the table below"))
        with self.subTest("Read first names the table"):
            self.assertIn("the rows of the table in step G1's Deviation, which judge each recorded volume", cells[3])
        with self.subTest("Procedure sends each recorded volume by the table, behind the row's procedure"):
            self.assertIn("Each recorded volume goes by the table in step G1's Deviation, behind the row's "
                          "procedure: where a row of that table says lone loss, "
                          "[RB-correlated-hold](RB-correlated-hold.md#a-volume-lost-alone), whose escalation "
                          "applies.", cells[4])
            self.assertIn("follow [RB-retirement](RB-retirement.md) alone, beside the rows of step G1's table for "
                          "the volume.", cells[4])
        with self.subTest("Means states the row a retained loss reads before and behind the decision"):
            self.assertIn("its row reads `LossUnconfirmed` until the loss is decided and then `Protected`, or "
                          "`Initial` at `E = 0`.", cells[2])

    def test_the_committed_device_guide_escalates_a_volume_that_left_the_listing_while_the_decoder_is_blocked(self):
        text = committed(f"{rd.RUNBOOKS}RB-route-device.md")
        rows = {number: (shown, act) for number, shown, act in g1_table(text)}
        outside = g1_outside_table(text)
        with self.subTest("a recorded volume the joined listing no longer shows is a lone loss"):
            self.assertEqual(rows[8], ("A volume of S that the joined listing does not show, which row 11 does not "
                                       "cover", "Record the volume as unlisted and unmatched; lone loss."))
        with self.subTest("with the decoder blocked, a listing with no volume in `error` is a lone loss"):
            self.assertEqual(rows[9], ("The decoder is blocked, so the page cannot match each volume of S to the "
                                       "record that names it active, and the joined listing shows no volume in "
                                       "state `error`", "Record that the counted volume was not seen; lone loss."))
        with self.subTest("row 12 holds on neither listing"):
            self.assertEqual(rows[12][0], "None of rows 1, 2, 4 and 9 holds, and every volume of S is listed in "
                                          "state `in-use` or `available` with a status of `ok`, or has left S by "
                                          "row 10 or 11")
        section = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md").partition("\n## A volume lost alone\n")[2]
        opening = " ".join(section.partition("\n### Step A1")[0].split())
        with self.subTest("step A1 of the section admits a row in one of three states"):
            self.assertEqual(step_field(section, "A1", "Precondition"),
                             "a shard row reads `Replacing`, `LossUnconfirmed` or `ReplacementHeld`.")
        with self.subTest("the section's one escalation ahead of its step covers a retained single-reach loss"):
            self.assertEqual(opening.count("{escalation_owner}"), 1)
            self.assertIn("retains every record of single reach, whatever the other volumes and the generation read: "
                          "such a shard's row then reads `Protected`", opening)
            self.assertIn("so the absence of a loss row does not end the incident; escalate to `{escalation_owner}` "
                          "with the row and the volume.", opening)
        with self.subTest("the reach that escalation speaks of is in the shard record, which the page does not read"):
            self.assertIn("The id of the volume it lost is in the shard record, and the command that decodes a record "
                          "reads `TBD - BLOCKS EXECUTION`", step_field(section, "A1", "Target proof"))
        fallback = ("Where that section's step A1 does not admit the row and its escalation does not cover the case, "
                    "keep the page open and escalate to `{escalation_owner}` with the recorded volume, the listing "
                    "and its read history, and the shard row where one is known, with the match marked unread where "
                    "it is.")
        lone = ("\"lone loss\" means: keep the page open and take the volume, with its shard row where one is known, "
                f"to {LONE_LOSS}")
        bound = ("Where six reads of this step in all have passed since the page opened without row 12 or an "
                 f"escalation, take the page to {LONE_LOSS[:-1]}, with what each read showed; the count does not "
                 "start again when the reading changes.")
        for place, route in (("the definition of a lone loss", lone), ("the bound of six reads", bound)):
            with self.subTest("the fallback stands directly behind the route to the section", place=place):
                self.assertIn(f"{route} {fallback}", outside)
        with self.subTest("the step sends the operator to the owner by the fallback's two sentences alone"):
            self.assertEqual([part for part in sentences(outside) if "{escalation_owner}" in part], [fallback] * 2)
        with self.subTest("the header's Escalation row declares the owner for this case"):
            self.assertEqual(header_row(text, "Escalation"),
                             "`{escalation_provider}`; `{escalation_owner}` for a lone loss that step A1 of "
                             "RB-correlated-hold does not admit and its section's escalation does not cover.")

    def test_the_committed_device_guide_table_takes_each_class_of_input_in_exactly_one_row(self):
        text = committed(f"{rd.RUNBOOKS}RB-route-device.md")
        rows = {number: shown for number, shown, _ in g1_table(text)}
        classes = (
            ("a status with an incomplete store read or volume listing", 1,
             ("`complete.store` or `complete.volumes` reads false",)),
            ("a listing of the operator's that fails", 2, ("listing fails or is cut short",)),
            ("a row in a loss state or with a retirement request", 3,
             ("A shard row reads `Replacing`, `LossUnconfirmed`, `ReplacementHeld`, `ReplacementExhausted` or "
              "`RetirementRequested`",)),
            ("a row the tick did not read", 4, ("A shard row reads `Unobserved`",)),
            ("no match and no volume in error", 9,
             ("The decoder is blocked, so the page cannot match each volume of S to the record that names it active",
              "the joined listing shows no volume in state `error`")),
            ("a volume no record names active, once the records are read", 10,
             ("Once the decoder reads the shard records, a volume in state `error` with a status value that no "
              "record names active",)),
            ("a record that names a completed replacement", 11,
             ("names a completed replacement as its active volume",)),
            ("the end", 12, ("None of rows 1, 2, 4 and 9 holds", "or has left S by row 10 or 11")),
        )
        for name, row, marks in classes:
            for mark in marks:
                with self.subTest("the class lands in its row and in no other", name=name, mark=mark):
                    self.assertEqual([number for number, shown in rows.items() if mark in shown], [row])
        with self.subTest("row 10 holds its one form, on a read of the records, and no count"):
            self.assertEqual(rows[10], "Once the decoder reads the shard records, a volume in state `error` with a "
                                       "status value that no record names active")
            self.assertEqual([number for number, shown in rows.items() if re.search(r"\bcount\b", shown)], [])
        states = ("error", "creating", "deleting", "deleted", "in-use", "available")
        statuses = ("ok", "warning", "impaired", "insufficient-data", "missing")

        def listed(found):
            return re.findall(r"`([a-z-]+)`", found)

        clause = re.compile(r"in state ((?:`[a-z-]+`(?:, | or )?)+) with a status of ((?:`[a-z-]+`(?:, | or )?)+)")
        takes = {}
        for number, shown in rows.items():
            readings = {(state, status) for held, read in clause.findall(shown)
                        for state in listed(held) for status in listed(read)}
            if "in any state, whose status row is missing or reads `insufficient-data`" in shown:
                readings |= {(state, status) for state in states for status in ("insufficient-data", "missing")}
            if "that the joined listing does not show" in shown:
                readings.add((None, None))
            takes[number] = readings

        def by_the_loop(state, status):
            if state is None:
                return 8
            if status in ("insufficient-data", "missing"):
                return 6
            if state == "error":
                return 5
            return 12 if state in ("in-use", "available") and status == "ok" else 7

        grid = [(state, status) for state in states for status in statuses] + [(None, None)]
        for reading in grid:
            with self.subTest("a volume's reading lands in one row, the one the loop's reading gives", reading=reading):
                self.assertEqual([number for number, readings in takes.items() if reading in readings],
                                 [by_the_loop(*reading)])
        with self.subTest("the rows hold no reading outside the grid"):
            self.assertEqual(set().union(*takes.values()) - set(grid), set())
        evidence = committed("crates/kestrike/src/failover/zone_loop/evidence.rs")
        health = evidence.partition("pub fn volume_health(")[2].partition("\n}\n")[0]
        for code in ("let ok = status_ok(condition.status)?;",
                     "ListedVolumeState::Error if errors >= loss_run(loss_ticks) => Health::Lost,",
                     "ListedVolumeState::Available | ListedVolumeState::InUse if ok => Health::Available,",
                     "| ListedVolumeState::Creating\n        | ListedVolumeState::Deleting\n"
                     "        | ListedVolumeState::Deleted => Health::Impaired,"):
            with self.subTest("the loop's reading of a listed volume", code=code):
                self.assertIn(code, health)
        for code in ("VolumeStatus::InsufficientData => None,", "VolumeStatus::Ok => Some(true),",
                     "VolumeStatus::Warning | VolumeStatus::Impaired => Some(false),"):
            with self.subTest("the loop's reading of a status", code=code):
                self.assertIn(code, evidence)
        looked = evidence.partition("pub fn health(&self, volume: VolumeId, tick: u64) -> Option<Health> {")[2]
        with self.subTest("a volume the tick's listing leaves out gives no health"):
            self.assertTrue(looked.partition("\n    }\n")[0].strip().startswith(
                "let &entry = self.current(tick)?.get(&volume)?;"))
        with self.subTest("a volume with no status row reads `insufficient-data`"):
            self.assertIn("status: status.unwrap_or(VolumeStatus::InsufficientData),",
                          committed("crates/kestrike-aws/src/ec2/volumes.rs"))

    def test_the_committed_device_guide_reads_the_lost_count_from_the_sealed_status_alone(self):
        text = committed(f"{rd.RUNBOOKS}RB-route-device.md")
        row = next(row for row in json.loads(committed(ALARMS))["rows"] if row["id"] == "volume-lost")
        with self.subTest("the page's signal, condition and guard, whole"):
            self.assertEqual((row["signal"], row["condition"], row["where"], row["guard"]),
                             ("zones.volumes.lost", {"op": "positive"}, [],
                              [{"field": "zones.flags.store", "in": [False]}]))
        document = committed("crates/kestrike-reconciler/src/status.rs").partition("pub fn document(")[2]
        document = document.partition("\n}\n")[0]
        with self.subTest("`status.json` prints the listing's completeness and no count of volumes by health"):
            self.assertIn('"volumes": complete.volumes,', document)
            self.assertNotIn("lost", document.replace('"lost": verdicts.lost,', "", 1))
        outside = g1_outside_table(text)
        for mark in ("Only `status.sealed` holds the count: `status.json` prints no count of volumes by health, the "
                     f"alarm record carries none, and the read of the sealed status is `{rd.TBD}` "
                     "([reading the reconciler status](README.md#reading-the-reconciler-status)).",
                     "(`Builder::shard` in `failover/report/status/build.rs`): only a lost volume raises it, and it "
                     "leaves out a replaced volume and the volume of a shard whose row reads `Unobserved` (`plan` in "
                     "`failover/zone_loop/plan.rs`).",
                     "on a record whose store read was incomplete the row's guard on `zones.flags.store` leaves the "
                     "alarm's series as it stood (`failover/report/alarms.json`).",
                     "(`volume_health` and `VolumeMemory::health` in `failover/zone_loop/evidence.rs`)",
                     "(`assess` and `Zone::protected` in the same file)"):
            with self.subTest("step G1 Deviation, under the table", mark=mark):
                self.assertIn(mark, outside)
        cells = decision_cells(text, "volume-lost")
        assert cells is not None
        for mark in ("`zones.volumes.lost`, which only `status.sealed` holds",
                     "`status.json` prints no count of volumes by health",
                     f"the read of the sealed status is `{rd.TBD}`"):
            with self.subTest("Read first", mark=mark):
                self.assertIn(mark, cells[3])
        with self.subTest("the page's procedure ends no branch at the blocked read"):
            self.assertNotIn(rd.TBD, cells[4])

    def test_the_committed_loss_guide_takes_a_lost_volume_to_the_device_guides_table(self):
        text = committed(f"{rd.RUNBOOKS}RB-correlated-hold.md")
        device = "[step G1 of the device guide](RB-route-device.md#step-g1-read-the-alarms-series)"
        with self.subTest("the step the sentences open"):
            self.assertIn("step-g1-read-the-alarms-series", rd.anchors(committed(f"{rd.RUNBOOKS}RB-route-device.md")))
        proof = step_field(text, "A1", "Target proof")
        for mark in ("are read as a set, and the set does not say which volume each shard lost.",
                     "One such row beside one such volume is a pair only where the row's shard record names that "
                     "volume active; the row can belong to another shard, and a volume the record names its spare is "
                     "recorded as that record's spare and goes by the table as unmatched.",
                     f"While that match is unread, say so in the record and take the volume by the table of {device}: "
                     "the row's procedure first (its row 3), the volume by its rows 5 to 11."):
            with self.subTest("step A1 Target proof", mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("step A1 Target proof reads no pair from the counts alone"):
            self.assertNotIn("make the pair plain", proof)
        action = step_field(text, "A1", "Action")
        for mark in ("A row that goes from `LossUnconfirmed` to `Protected`, or to `Initial` at `E = 0`, with no "
                     "replacement state between reads so behind a retained loss, which the decision gives a shard of "
                     "single reach, and behind a volume that reads healthy again.",
                     "The step reads no record's reach, and the row does not tell the two apart.",
                     "List the zone's volumes again as step 1 does, joined with their status checks, and take the "
                     f"listing to the table in the Deviation of {device}: its rows 5 to 11 judge the volume and name "
                     "the escalation, and its row 12 alone gives the page's last act."):
            with self.subTest("step A1 Action", mark=mark):
                self.assertIn(mark, action)
        with self.subTest("step A1 Action carries no closing instruction of its own"):
            self.assertEqual([part for part in sentences(action) if PAGE_END.search(part)], [])
        with self.subTest("step 1 Deviation bounds the reads of a volume with no value"):
            self.assertIn("do not count it, and read a later tick before any further step. Where `loss_ticks` (2) "
                          "further reads in a row still show the volume with no value, take it to "
                          "[a volume lost alone](#a-volume-lost-alone), whose escalation applies.",
                          step_field(text, "1", "Deviation"))
        with self.subTest("step 1 Deviation bounds the reads of a count that reads null"):
            self.assertIn("`unnamed_volumes` reads null: the tick's count is incomplete; read a later tick before "
                          "any further step, and where `loss_ticks` (2) further reads in a row still read null, "
                          "escalate to `{escalation_owner}` with `complete` as each read showed it.",
                          step_field(text, "1", "Deviation"))
        with self.subTest("the Outcome row carries the retained end of a shard of single reach"):
            self.assertIn("For a shard of single reach the loss is retained and no replacement comes: its row reads "
                          "`Protected`, or `Initial` at `E = 0`, the escalation is recorded, and the page stays with "
                          "the table of the device guide's step G1.", header_row(text, "Outcome"))
        with self.subTest("the Verification row carries it"):
            self.assertIn("A retained loss of a shard of single reach: the row reads `Protected`, or `Initial` at "
                          "`E = 0`, with no replacement state behind `LossUnconfirmed`, the escalation to "
                          "`{escalation_owner}` is acknowledged with the row and the volume, and the `volume-lost` "
                          "page is left to the table of the device guide's step G1.",
                          header_row(text, "Verification"))

    def test_the_committed_cleanup_stops_on_a_volume_a_single_reach_receipt_records_and_nominates_it(self):
        text = committed(f"{rd.RUNBOOKS}RB-orphan-cleanup.md")
        plan = committed("crates/kestrike/src/failover/zone_loop/plan.rs")
        pending = plan.partition("pub(crate) fn pending(records: &ShardRecords) -> Option<&Receipt> {")[2]
        with self.subTest("the loop acts on a receipt only beside a record of shared reach, above its generation"):
            self.assertIn("records.record.reach == Reach::Shared\n"
                          "            && receipt.request.generation > records.record.generation",
                          pending.partition("\n}\n")[0])
        stop = ("A candidate that a receipt of a later generation than its shard record records as created, where "
                "that record states single reach (`Reach::Instance` or `Reach::Attached`): the receipt is neither "
                "pending nor superseded, and no step of the loop settles it. Stop for that volume, leave it and its "
                "records as they are, and escalate to `{escalation_owner}` with the receipt, the shard record and "
                "the volume record")
        with self.subTest("step 2 Deviation, the stop"):
            self.assertIn(stop, step_field(text, "2", "Deviation"))
            self.assertIn("The repeated scan of step 4 and of step 5 stops on the same case.",
                          step_field(text, "2", "Deviation"))
        with self.subTest("step 1 Action reads the two records the nomination turns on"):
            self.assertIn("For each token value, with one volume under it or more, read the receipt "
                          "`replacement#<shard>` and the shard record `shard#<shard>` of the token's shard",
                          step_field(text, "1", "Action"))
        nominated = step_field(text, "1", "Deviation")
        for mark in ("A volume, alone under its token or beside a duplicate, is a candidate as well where, by the two "
                     "records the Action reads, the receipt of its token's shard records it as created at a "
                     "generation above the shard "
                     "record's and that record states single reach (`Reach::Instance` or `Reach::Attached`): no "
                     "step of the loop settles that receipt, and step 2 stops for the volume and escalates.",
                     "Where either record cannot be read, the step names no such candidate and its evidence says "
                     "which volumes stayed unread."):
            with self.subTest("step 1 Deviation, the nomination", mark=mark):
                self.assertIn(mark, nominated)

    def test_the_committed_ownership_guide_routes_a_foreign_enumeration_by_the_flip_request(self):
        # The entry carries the listing's check whatever the poll decided, and the alarm reads no `entries.flip`. A
        # poll that deposes the holder first, a successor observation and a planned exit each leave the label beside
        # a clear flip bit, a tenure RB-retirement does not admit. So the row branches on the bit, as the
        # `registrant-foreign` row does.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-ownership.md"), "enumeration-foreign")
        assert cells is not None
        for mark in ("`owner_listing` in `failover/poll.rs`", "`owner_poll` in `storage/volume/authority.rs`",
                     "`flip_open` in `failover/serving.rs`"):
            with self.subTest("Means", mark=mark):
                self.assertIn(mark, cells[2])
        with self.subTest("Read first"):
            self.assertIn("`entries.withdrawal`", cells[3])
        # A hold whose flip closed behind it keeps its label beside `entries.flip` false, and steps R1, U1 and L1
        # admit such an entry by `entries.withdrawal`. So the row routes those three labels to the held sections,
        # as the `registrant-foreign` row does, and every other withdrawal to the section on a withdrawn tenure.
        held = [("RB-blocker.md", "a-recorded-holder-hold"), ("RB-blocker.md", "a-restart-that-finds-nobody-holding"),
                ("RB-blocker.md", "a-tenure-withdrawn-on-an-unverified-registrant")]
        section = ("RB-blocker.md", "a-tenure-withdrawn-with-no-flip-request-and-no-hold")
        for branch, links in (("`entries.flip` true", [("RB-retirement.md", "")]), ("`entries.flip` false", held),
                              ("Any other withdrawal", [section])):
            with self.subTest("Procedure", branch=branch):
                self.assertEqual([GUIDE_LINK.findall(part) for part in sentences(cells[4]) if branch in part],
                                 [links])
        blocker = committed(f"{rd.RUNBOOKS}RB-blocker.md")
        for step, label in (("R1", "recorded-holder"), ("U1", "unheld"), ("L1", "unverified")):
            with self.subTest("the held sections admit the entry by its withdrawal", step=step):
                self.assertRegex(step_field(blocker, step, "Precondition"),
                                 rf"`entries\.withdrawal` `{label}` with `entries\.flip` false")

    def test_the_committed_blocker_runbook_admits_a_foreign_enumeration_with_no_flip_request_to_step_w1(self):
        # The ownership guide sends an `enumeration-foreign` entry with `entries.flip` false to the section on a
        # tenure withdrawn with no flip request and no hold. The entry's registrant label can read clean, so the
        # section, its step W1 and the header admit the entry by its `entries.enumeration` label.
        text = committed(f"{rd.RUNBOOKS}RB-blocker.md")
        with self.subTest("step W1 Precondition"):
            self.assertIn("or the entry reads `entries.enumeration` `foreign` or `duplicate`, `entries.flip` false and "
                          "an `entries.withdrawal` other than those three", step_field(text, "W1", "Precondition"))
        with self.subTest("Entry points"):
            self.assertIn("`enumeration-foreign` with `entries.flip` false (page), through the ownership guide, by its "
                          "`entries.withdrawal` as the three `registrant-foreign` entries before it",
                          header_row(text, "Entry points"))
        with self.subTest("Applies to / excludes"):
            self.assertIn("or under an attachment listing that reads `foreign` or `duplicate`",
                          header_row(text, "Applies to / excludes"))
        section = text.partition("## A tenure withdrawn with no flip request and no hold")[2]
        section = " ".join(section.partition("### Step W1")[0].split())
        for mark in ("`enumeration-foreign` (page), from the ownership guide, with `entries.flip` false and an "
                     "`entries.withdrawal` other than those three",
                     "`owner_listing` in `failover/poll.rs`", "`Machine::flip_open` in `failover/serving.rs`"):
            with self.subTest("the section's opening", mark=mark):
                self.assertIn(mark, section)
        row = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-ownership.md"), "enumeration-foreign")
        assert row is not None
        with self.subTest("the row links the section the entry is admitted to"):
            self.assertIn(("RB-blocker.md", "a-tenure-withdrawn-with-no-flip-request-and-no-hold"),
                          GUIDE_LINK.findall(row[4]))

    def test_the_committed_deploy_guide_blocks_the_sealed_schema_count_and_the_return_of_a_host_outside_the_format_set(
            self):
        # `status.json` prints no refusal count, so the row's first read is a field of the sealed status alone, whose
        # read is blocked. A rollback is refused while a fresh report names a build outside the release's format
        # sets, and a host whose reports the loop refuses leaves the gate held, so RB-rollback returns no such host:
        # the row links it only where it states the refusal. The gate's state is read from `status.json` too.
        text = committed(f"{rd.RUNBOOKS}RB-route-deploy.md")
        cells = decision_cells(text, "report-schema")
        assert cells is not None
        count = cells[3].partition("`gate`")[0]
        for mark in ("`status.sealed`", rd.TBD, "carries no count"):
            with self.subTest("Read first, the count", mark=mark):
                self.assertIn(mark, count)
        with self.subTest("Read first, the gate"):
            self.assertIn("`gate.state`", cells[3].partition("`gate`")[2])
        rollback = [part for part in sentences(cells[4]) if ("RB-rollback.md", "") in GUIDE_LINK.findall(part)]
        with self.subTest("Procedure, the one sentence that links RB-rollback"):
            self.assertEqual(len(rollback), 1)
        for mark in ("`digest` or `incompatible`", "`Gate::start` in `failover/rollout/gate.rs`", "Global abort",
                     "`Gate::unknown_build`", "`stale`"):
            with self.subTest("Procedure, the refusal", mark=mark):
                self.assertIn(mark, "".join(rollback))
        # A report refused for its schema replaces no accepted report, so the gate reads the host by its last
        # accepted report while that one is fresh: the build the host ran before, for which it refuses nothing and
        # holds no `stale`. The row states that window between the refusal and the `stale` hold.
        for mark in ("`ZoneLoop::intake` in `failover/zone_loop/observe.rs`",
                     "while the host's last accepted report, from the build it ran before, is still fresh",
                     "holds no `stale` for it", "`Gate::candidates`", "while it holds no restart of that host"):
            with self.subTest("Procedure, the window of the retained report", mark=mark):
                self.assertIn(mark, "".join(rollback))
        with self.subTest("Procedure, no rollback is ruled out for every case"):
            self.assertNotIn("A rollback does not return it", cells[4])
        for mark in ("`ZoneLoop::gate_view` in `failover/zone_loop/deploy.rs`", "one fresh window",
                     "name the three cases in the escalation"):
            with self.subTest("Procedure, the window's end", mark=mark):
                self.assertIn(mark, cells[4])
        returned = [part for part in sentences(cells[4]) if "outside the format set" in part]
        for mark in (rd.TBD, "`{escalation_owner}`"):
            with self.subTest("Procedure, the host's return", mark=mark):
                self.assertIn(mark, "".join(returned))
        halted = decision_cells(text, "wave-halted")
        assert halted is not None
        for mark in ("`status.json`", "`gate.state`", "`gate.reason`"):
            with self.subTest("`wave-halted`, Read first", mark=mark):
                self.assertIn(mark, halted[3])
        with self.subTest("step G1 Deviation"):
            self.assertIn("an alarm record carries none", step_field(text, "G1", "Deviation"))

    def test_the_committed_control_plane_guide_reads_a_null_directory_version_and_an_instance_listing_short_beside_others(
            self):
        # `status.json` prints the version of the directory the tick admitted, so it reads null on every tick whose
        # directory read failed or was refused, and the loop fills the shard rows of such a tick from the directory
        # it last admitted: before the first admission there is no row to read a source from. On this tree `reports`
        # reads false beside every incomplete instance listing while the directory lists a host in the zone.
        action = step_field(committed(f"{rd.RUNBOOKS}RB-route-control-plane.md"), "G1", "Action")
        with self.subTest("the instance listing, not alone"):
            self.assertNotIn("`instances` false alone", action)
        for mark in ("`instances` false, alone or beside `reports` or `volumes` and short of all four",
                     "`directory_version` null", "`Context::of` in `crates/kestrike-reconciler/src/status.rs`",
                     "has admitted no directory in this run",
                     "`read_directory` in `crates/kestrike-reconciler/src/run.rs`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, action)

    def test_the_committed_network_guide_blocks_the_sealed_count_and_the_partition_read_and_ends_at_an_observation(
            self):
        # `status.json` prints no count of self-suspecting hosts, so the zone row's first read is a field of the
        # sealed status alone, whose read is blocked. A host's partition is a field of the directory, which the read
        # role cannot read, so the step that lists a host's partition marks that read blocked for both rows. The zone
        # row ends at an observation, which the header's Outcome and Verification rows admit.
        text = committed(f"{rd.RUNBOOKS}RB-route-network.md")
        cells = decision_cells(text, "self-suspect-zone")
        assert cells is not None
        for mark in ("`status.sealed`", rd.TBD, "carries no count"):
            with self.subTest("Read first", mark=mark):
                self.assertIn(mark, cells[3])
        action = step_field(text, "G1", "Action")
        with self.subTest("step G1 Action, the listing of the zone's hosts and the partition of each"):
            self.assertEqual(action.count(rd.TBD), 2)
        with self.subTest("step G1 Action"):
            self.assertIn("record that the partitions were not read", action)
        with self.subTest("step G1 Deviation"):
            self.assertIn("While the partitions are unread", step_field(text, "G1", "Deviation"))
        # The zone row's count is unread while the sealed read is blocked, so the step's target proof for the row
        # is the zone of the alarm's series and no status that names a count.
        proof = step_field(text, "G1", "Target proof")
        for mark in ("`self-suspect-zone`: the zone of the alarm's series",
                     "The count is the sealed status's and is unread while that read is blocked"):
            with self.subTest("step G1 Target proof", mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("step G1 Target proof, no status that names a count"):
            self.assertNotIn("the status names the zone and a count", proof)
        for row in ("Outcome", "Verification"):
            with self.subTest(row):
                self.assertIn("observation", header_row(text, row))
        note = " ".join(text.rpartition("### Step G2")[2].split())
        with self.subTest("the closing note names the gauge that reads 0"):
            self.assertIn("`zones.hosts.self_suspect` reads 0 there and `self-suspect-zone` stays quiet", note)

    def test_the_committed_ownership_guide_blocks_the_sealed_budget_gauges_and_escalates_with_the_alarm_record(self):
        # `status.json` prints no budget field, so each budget row's gauge is a field of the sealed status alone,
        # whose read is blocked beside the decoder that would name the shard. The alarm record holds no value, so
        # the escalation carries the record itself and waits for neither read.
        text = committed(f"{rd.RUNBOOKS}RB-route-ownership.md")
        for alarm in ("budget-attempts", "budget-generation"):
            cells = decision_cells(text, alarm)
            assert cells is not None
            with self.subTest("Read first, the gauge is sealed", alarm=alarm):
                self.assertIn("which only `status.sealed` holds", cells[3])
            with self.subTest("Read first, the sealed read and the decoder are blocked", alarm=alarm):
                self.assertEqual(cells[3].count(rd.TBD), 2)
            with self.subTest("Procedure", alarm=alarm):
                self.assertIn("with the alarm record, which waits neither for the gauge's value nor for", cells[4])
                self.assertNotIn("with the gauge", cells[4])

    def test_the_committed_ownership_guide_states_which_listed_ended_pair_the_owner_drops(self):
        # Beside the ended entry, the owner drops a recorded pair only when it saw that entry ended before it
        # submitted the Report that shows the pair's key absent, and the shard record its view read names the pair's
        # host neither owner nor standby. A named host's pair stays recorded, and so does every pair while that
        # shard read fails.
        text = committed(f"{rd.RUNBOOKS}RB-route-ownership.md")
        listed = " ".join(text.partition("- **Listed:**")[2].partition("- **Not listed:**")[0].split())
        for mark in ("saw the entry ended before it submitted that Report",
                     "EndOrder, `owner_reclaim` in `storage/volume/authority.rs`",
                     "NAMED-PAIR-KEPT, `droppable` in `host/duties.rs`",
                     "a pair of a host the record names owner or standby, and every pair while that shard read fails, "
                     "stay recorded"):
            with self.subTest(mark=mark):
                self.assertIn(mark, listed)

    def test_the_committed_telemetry_guide_counts_a_host_with_no_report_advance_silent_and_blocks_the_sealed_gauge(
            self):
        # The loop reads a host silent while its memory holds no report advance, and a host's first accepted report
        # sets a baseline and stamps none, so a host with one accepted report counts. `status.json` prints no such
        # gauge: it is a field of the sealed status alone, whose read is blocked beside the host listing.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-telemetry.md"), "host-silent")
        assert cells is not None
        for mark in ("that have no report advance", "`ReportMemory::advance` in `failover/zone_loop/evidence.rs`",
                     "a host with one accepted report counts", "which only `status.sealed` holds"):
            with self.subTest("Read first", mark=mark):
                self.assertIn(mark, cells[3])
        with self.subTest("Read first, the sealed read and the host listing are blocked"):
            self.assertEqual(cells[3].count(rd.TBD), 2)
        with self.subTest("Read first, a host with a report can count"):
            self.assertFalse(cells[3].endswith("or that have no report"))

    def test_the_committed_telemetry_guide_states_when_each_silent_row_fires_once_the_warm_up_hold_ends(self):
        # The end of the warm-up hold lifts a guard and fires nothing by itself. `shard-silent` needs a silent class
        # on six statuses. `host-silent` needs a host the directory does not retire: with none the gauge has no
        # population and reads null, which the row's `missing` reads quiet.
        text = committed(f"{rd.RUNBOOKS}RB-route-telemetry.md")
        note = " ".join(text.rpartition("### Step G2")[2].split())
        with self.subTest("no fire promised at the hold's end"):
            self.assertNotIn("the two rows then fire", note)
        for mark in ("`zones.classes.silent` is above 0 on six statuses in a row",
                     "lists a host in the zone that it does not retire",
                     "`Builder::host` in `failover/report/status/build.rs`", "`missing` is `quiet`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, note)

    def test_the_committed_standby_capacity_guide_reads_the_fresh_need_count_as_sealed_and_over_every_read_shard(self):
        # The status counts a fresh need for every shard the tick read, with no test of the row's state, and the plan
        # returns six states before it reads the need. So the count covers rows of those states, and the bound it
        # gives on the undecided rows includes them. `status.json` prints no need count: the field is the sealed
        # status's alone, whose read is blocked.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md"), "need-fresh")
        assert cells is not None
        count = sentences(cells[3])[0]
        for mark in ("`zones.needs.fresh`, which only `status.sealed` holds", rd.TBD, "carries no count"):
            with self.subTest("Read first, the sentence that names the count", mark=mark):
                self.assertIn(mark, count)
        with self.subTest("Read first, the bound rests on a count that is unread"):
            self.assertIn("That bound is unread while the read of the sealed status is blocked: record each "
                          "undecided row as undecided, and take no number of fresh rows from it", cells[3])
        for state in ("RetirementRequested", "Replacing", "ReplacementHeld", "ReplacementExhausted", "LossUnconfirmed",
                      "VolumeImpaired"):
            with self.subTest("Read first, a state the plan returns before the need", state=state):
                self.assertIn(f"`{state}`", cells[3])
        for mark in ("`Builder::shard` in `failover/report/status/build.rs`", "`assess`",
                     "is an upper bound on the fresh rows among all the undecided rows"):
            with self.subTest("Read first", mark=mark):
                self.assertIn(mark, cells[3])

    def test_the_committed_standby_capacity_guide_states_the_need_rule_beside_an_ended_owner_attach(self):
        # `need` returns no need at `E = 0`, and none for a named standby that the evidence does not show lost. The
        # status builder reads a host lost only on a lost verdict. So an ended owner attach fires `need-fresh` only
        # past `E = 0` and only without such a standby, whatever that standby's host reads.
        text = committed(f"{rd.RUNBOOKS}RB-route-standby-capacity.md")
        section = text.partition("## Reading `need-fresh` beside `owner-attach-ended`")[2]
        section = " ".join(section.partition("On the reconciler service of this tree")[0].split())
        with self.subTest("the rule is not a standby that reads live"):
            self.assertNotIn("names no live standby", section)
        for mark in ("while `E` is above 0", "`need` in `failover/standbys.rs`", "live, unknown or in conflict",
                     "At `E = 0`", "`Initial`", "`{escalation_owner}`"):
            with self.subTest(mark=mark):
                self.assertIn(mark, section)

    def test_each_committed_guide_declares_in_its_escalation_row_each_escalation_parameter_its_text_names(self):
        # README: the Escalation row says where to go when a step deviates, for every runbook. So the rule holds
        # each file of the index, the procedures beside the investigation guides.
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        guides = sorted({e["file"] for e in entries})
        self.assertEqual({file: lacks for file in guides if (lacks := unescalated(committed(file)))}, {})
        self.assertTrue(any(len(set(ESCALATION.findall(committed(file)))) > 1 for file in guides))
        self.assertLess({e["file"] for e in entries if e["kind"] == "investigation"}, set(guides))

    def test_a_guide_whose_text_names_an_escalation_parameter_that_its_escalation_row_omits_is_reported(self):
        declared = ("| Escalation | `{escalation_store}`; `{escalation_owner}` for `coverage-saturated`. |\n"
                    "| `coverage-saturated` | ticket | x | y | Observation; escalate to `{escalation_owner}`. |\n"
                    "- **Deviation:** escalate to `{escalation_store}`.\n")
        self.assertEqual(unescalated(declared), [])
        # A contact named by a decision row alone, by a step alone, and by both, each beside a row that omits it.
        row = declared.replace("; `{escalation_owner}` for `coverage-saturated`", "")
        self.assertEqual(unescalated(row), ["{escalation_owner}"])
        step = declared.replace("`{escalation_store}`; ", "")
        self.assertEqual(unescalated(step), ["{escalation_store}"])
        self.assertEqual(unescalated(declared.replace("| Escalation | `{escalation_store}`; `{escalation_owner}` for",
                                                      "| Escalation | `{oncall}` for")),
                         ["{escalation_owner}", "{escalation_store}"])

    def test_the_committed_store_guide_reads_a_record_that_does_not_decode_as_the_observation_does(self):
        # The observation reads the volume record of a later-generation receipt's created replacement with the
        # shard's own records, so that record leaves its shard unread too. A lookup or a reread that does not decode
        # leaves every shard read and every listed volume's membership unknown, so no lone loss is decided while
        # `store-unread` stays quiet. The volume keys need ids from decoded records, whose decoder is blocked.
        text = committed(f"{rd.RUNBOOKS}RB-route-store.md")
        cells = decision_cells(text, "store-unread")
        assert cells is not None
        with self.subTest("`store-unread`, Means"):
            self.assertIn("or a shard whose active, spare or later-generation replacement volume has no record",
                          cells[2])
        section = " ".join(text.partition("## A record that does not decode")[2].split())
        for mark in ("or the volume record of the replacement that a later-generation receipt records as created",
                     "`shard_records` in `failover/zone_loop/observe.rs`",
                     "`Lookup::unknown` in `failover/zone_loop/observe.rs`", "`store-unread` stays quiet",
                     "`volume#<volume id>` of the volume that a later-generation receipt records as created"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)
        with self.subTest("the section, the decoder and the repair are blocked"):
            self.assertEqual(section.partition("To find the record:")[2].count(rd.TBD), 2)
        with self.subTest("the section names no change that brought the rule"):
            self.assertNotIn("from #", section)

    def test_no_committed_runbook_states_what_a_branch_of_the_repository_does(self):
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        files = sorted({e["file"] for e in entries})
        self.assertEqual([file for file in files if "on this branch" in " ".join(committed(file).split())], [])
        self.assertGreater(len(files), 9)

    def test_the_committed_recovery_guide_marks_the_generation_gauge_of_an_exhausted_shard_sealed_and_zone_wide(self):
        # `status.json` prints no budget field. The gauge is one maximum over the zone's read shards, names no shard
        # and lives in the sealed status alone, whose read is blocked, as step X1 of the row's procedure states.
        cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-recovery.md"), "replacement-exhausted")
        assert cells is not None
        state, _, gauge = cells[3].partition("`zones.budgets.generation`")
        with self.subTest("Read first, the state"):
            self.assertIn("`ReplacementExhausted`", state)
        for mark in ("names no shard", "only `status.sealed` holds", rd.TBD, "step X1"):
            with self.subTest("Read first, the gauge", mark=mark):
                self.assertIn(mark, gauge)

    def test_the_committed_recovery_guide_reads_an_ended_owner_attach_by_the_sealed_count_and_the_need_rule(self):
        # `zones.owners_ended` is a field of the sealed status alone, whose read is blocked beside the decoder that
        # would name the shards. `status.json` prints `need` on `Enrolling` rows alone, so the rows to record beside
        # the count include the `Initial` ones. `need` returns no need for a named standby the evidence does not show
        # lost, whatever verdict its host reads short of lost.
        text = committed(f"{rd.RUNBOOKS}RB-route-recovery.md")
        cells = decision_cells(text, "owner-attach-ended")
        assert cells is not None
        with self.subTest("Read first, the count is sealed"):
            self.assertIn("that only `status.sealed` holds", cells[3])
        with self.subTest("Read first, the sealed read and the decoder are blocked"):
            self.assertEqual(cells[3].count(rd.TBD), 2)
        for mark in ("the `Initial` rows", "prints `need` on `Enrolling` rows alone"):
            with self.subTest("Procedure, the rows beside the count", mark=mark):
                self.assertIn(mark, cells[4])
        # At `E = 0` `need` returns no need, so no `need-fresh` fires beside the row: the fallback records the
        # companion alarm where one fired and its absence where none did.
        for mark in ("the `need-fresh` alarm where one fired beside it and its absence where none did",
                     "at `E = 0` none fires"):
            with self.subTest("Procedure, the companion alarm", mark=mark):
                self.assertIn(mark, cells[4])
        with self.subTest("Procedure, the companion alarm is no condition of the record"):
            self.assertNotIn("with the `need-fresh` alarm beside it", cells[4])
        # The count has no test of the row's state, so a counted shard can stand behind a row of the fresh need,
        # an `Initial` row, a row of the six states the plan returns ahead of both, or a `Protected` or
        # `StandbyUnknown` row whose named standby gives no need. The fallback records the first three groups and
        # names the last in the escalation.
        for mark in ("`Builder::shard` in `failover/report/status/build.rs`",
                     "the rows where the need is fresh, which read `Enrolling` with `need` `Fresh`;",
                     # `NoCandidate` and `Closed` stand under either need, so the fallback keeps them undecided.
                     "the rows that read `NoCandidate` or `Closed`, which stand for a fresh need or a standby need "
                     "and stay undecided between the two", "`failover/zone_loop/plan.rs`",
                     "`Protected` or `StandbyUnknown`", "say so in the escalation",
                     # Under a displaced census entry the plan takes a standby need where `need` gives none, so
                     # a counted shard can read `OwnerUnknown` or `Enrolling` with `need` `Standby`.
                     "`OwnerUnknown` or `Enrolling` with `need` `Standby`", "`displaced` in the same file",
                     "With no displaced entry that shard reads `Protected` or `StandbyUnknown`",
                     "not every row a counted shard can read"):
            with self.subTest("Procedure, the rows a counted shard can stand behind", mark=mark):
                self.assertIn(mark, cells[4])
        for state in ("RetirementRequested", "Replacing", "ReplacementHeld", "ReplacementExhausted", "LossUnconfirmed",
                      "VolumeImpaired"):
            with self.subTest("Procedure, a state the plan returns ahead of `Initial` and the need", state=state):
                self.assertIn(f"`{state}`", cells[4].partition("Until the decoder exists")[2])
        with self.subTest("Procedure, the rule is not a standby that reads live"):
            self.assertNotIn("no live standby with an enrolled pair is named", cells[4])
        section = text.partition("## Reading `owner-attach-ended` beside `need-fresh`")[2]
        section = " ".join(section.partition("\n## ")[0].split())
        for gone in ("names no live standby", "With a live named standby"):
            with self.subTest("the section, the rule is not a standby that reads live", gone=gone):
                self.assertNotIn(gone, section)
        for mark in ("`live`, `unknown` or `conflict`", "`need` in `failover/standbys.rs`"):
            with self.subTest("the section", mark=mark):
                self.assertIn(mark, section)

    def test_the_committed_guides_take_no_count_from_an_alarm_record_and_name_the_sealed_status_as_its_one_home(self):
        # The reference evaluator's firing holds the row, the series, the time and the severity, and no reading of
        # the signal. So a row whose count lives in the sealed status alone names that status as the count's one
        # home, says that the alarm record carries none, and escalates with the record. The rows name the
        # reference evaluator, since `Fired` is test code and the deployed evaluator stands outside the tree.
        fired = re.search(r"^pub\(crate\) struct Fired \{\n(.*?)^\}", committed(FIRED), re.M | re.S)
        assert fired is not None
        with self.subTest("the fields of a firing"):
            self.assertEqual(re.findall(r"^\s*pub\(crate\) (\w+):", fired.group(1), re.M),
                             ["row", "series", "at_us", "severity"])
        rows = (("deploy", "report-schema", "count"), ("network", "self-suspect-zone", "count"),
                ("ownership", "budget-attempts", "value"), ("ownership", "budget-generation", "value"),
                ("recovery", "owner-attach-ended", "count"), ("standby-capacity", "need-fresh", "count"),
                ("telemetry", "report-forged", "count"), ("telemetry", "host-silent", "count"),
                ("telemetry", "shard-silent", "count"), ("ownership", "stale-serving", "count"))
        for guide, alarm, what in rows:
            cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md"), alarm)
            assert cells is not None
            for mark in (f"the {what} is read nowhere else", f"and carries no {what}",
                         "names the row, the series, the time and the severity",
                         "`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`",
                         "record the alarm record and that the"):
                with self.subTest("Read first", alarm=alarm, mark=mark):
                    self.assertIn(mark, cells[3])
            for cell in cells[3:]:
                with self.subTest("no reading taken from the alarm record", alarm=alarm):
                    self.assertIsNone(re.search(r"the (count|value) (the|each) alarm record carries", cell))
        for guide in ("deploy", "telemetry"):
            ended = step_field(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md"), "G1", "Deviation")
            with self.subTest("step G1 Deviation", guide=guide):
                self.assertIn("an alarm record carries none (`Fired` of the reference evaluator in "
                              "`failover/report/alarm_tests/mod.rs`)", ended)
                self.assertIn("each record of the series shows a rise at its time", ended)
                self.assertNotIn("the count each alarm record carries", ended)
        for alarm, mark in (("report-schema", "with the alarm record and the gate's state"),
                            ("owner-attach-ended", "stop at the alarm: record the alarm record, the `need-fresh`"),
                            ("owner-attach-ended", "is read only in `status.sealed`")):
            guide = "deploy" if alarm == "report-schema" else "recovery"
            cells = decision_cells(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md"), alarm)
            assert cells is not None
            with self.subTest("Procedure", alarm=alarm, mark=mark):
                self.assertIn(mark, cells[4])
        for guide in ("standby-capacity", "recovery"):
            section = " ".join(committed(f"{rd.RUNBOOKS}RB-route-{guide}.md").split())
            with self.subTest("the section on `owner-attach-ended` beside `need-fresh`", guide=guide):
                self.assertIn("with the alarm record of `owner-attach-ended` and the `Initial` rows", section)
                self.assertNotIn("with the count and the `Initial` rows", section)
        # Step V1 of RB-blocker finds the stale pairs behind `stale-serving`. Its count is the sealed status's, so
        # while that read is blocked the step takes no count from the page and leaves its bound unchecked.
        blocker = committed(f"{rd.RUNBOOKS}RB-blocker.md")
        proof = step_field(blocker, "V1", "Target proof")
        for mark in ("the count and `stale_oldest_us` are unread", "the page carries no count",
                     "`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`"):
            with self.subTest("RB-blocker step V1, Target proof", mark=mark):
                self.assertIn(mark, proof)
        with self.subTest("RB-blocker step V1, no count from the page"):
            self.assertNotIn("the count is the page's", proof)
        with self.subTest("RB-blocker step V1, Expected invariant"):
            self.assertIn("that count is unread and this bound is unchecked",
                          step_field(blocker, "V1", "Expected invariant"))
        with self.subTest("RB-blocker step V1, Deviation"):
            self.assertIn("no read shows the count, at the page or after it", step_field(blocker, "V1", "Deviation"))
        for path in sorted({e["file"] for e in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}):
            with self.subTest("no runbook of the index takes a reading from the alarm record or the page", path=path):
                self.assertIsNone(re.search(r"the (count|value) (the|each) (alarm record|page) carries|"
                                            r"the count is the page's", " ".join(committed(path).split())))

    def test_each_committed_guide_marks_a_first_read_of_a_sealed_status_field_blocked(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        self.assertEqual(sealed_unmarked(catalog["rows"], entries, committed), [])
        # With the words that say where the field lives taken out, each row whose first read names a sealed label is
        # reported: the rows the rule judges, pages and tickets on counts, gauges and events.
        judged = {alarm for alarm, _ in sealed_unmarked(
            catalog["rows"], entries, lambda path: committed(path).replace("`status.sealed`", ""))}
        self.assertLessEqual({"report-forged", "stale-serving", "need-fresh", "owner-attach-ended", "host-silent",
                              "budget-generation", "self-suspect-zone", "report-schema"}, judged)
        self.assertNotIn("wave-halted", judged)

    def test_a_guide_that_reads_a_sealed_status_field_first_with_no_block_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-ownership.md"
        entries = [{"id": "RB-route-ownership", "file": guide, "kind": "investigation"},
                   {"id": "RB-retirement", "file": f"{rd.RUNBOOKS}RB-retirement.md", "kind": "procedure"}]
        rows = [{"id": a, "runbook": slug} for a, slug in (("budget-attempts", "RB-route-ownership"),
                                                          ("retirement-requested", "RB-retirement"))]
        line = "| `budget-attempts` | ticket | The highest `E` is at 90 %. | {} | Observation. |\n"
        sealed = "which only `status.sealed` holds; its read is `TBD - BLOCKS EXECUTION`"
        marked = line.format(f"`zones.budgets.attempts`, {sealed}")
        gate = "`gate` in `status.json`, which the sealed status holds as `zones.gate.state`"
        # A marked first read; the gate's labels alone, which `status.json` prints; a sealed label that another cell
        # names beside a first read of a report field; and a line that names no label.
        for text in (marked, line.format(gate), line.format("`entries.flip`").replace("`E`", "`zones.budgets.attempts`"),
                     line.format("the shard rows' `state`")):
            self.assertEqual(sealed_unmarked(rows, entries, lambda path, t=text: t), [], text)
        # No mark of the block, no word of where the field lives, neither, and a sealed label beside the gate's.
        for text in (marked.replace("`TBD - BLOCKS EXECUTION`", "blocked"), marked.replace("`status.sealed`", "x"),
                     line.format("`zones.budgets.attempts`"), line.format(f"`zones.owners_ended`, then {gate}")):
            self.assertEqual(sealed_unmarked(rows, entries, lambda path, t=text: t), [("budget-attempts", guide)],
                             text)

    def test_each_committed_runbook_header_agrees_with_its_index_entries(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        severities = {r["id"]: r["severity"] for r in catalog["rows"]}
        by_file = {}
        for e in entries:
            by_file.setdefault(e["file"], []).append(e)
        for path, group in by_file.items():
            text = committed(path)
            header = dict(HEADER_ROW.findall(text))
            self.assertEqual({header["Status"]}, {e["status"] for e in group}, path)
            named = set(NAMED_ID.findall(header["Entry points"]))
            self.assertLessEqual({a for e in group for a in e["alarms"]}, named, path)
            admitted = set(NAMED_ID.findall(header["Entry conditions"])) & set(severities)
            if admitted:
                self.assertLessEqual({a for a in named if severities.get(a) == "page"}, admitted, path)
            if all(e["kind"] == "investigation" for e in group):
                self.assertEqual(header["Highest effect and overlays"], "READ-ONLY", path)
                self.assertEqual(not_read_only(text), [], path)

    def test_a_guide_step_that_states_no_effect_or_another_than_read_only_is_reported(self):
        guide = ("### Step G1: Read\n\n- **Effect:** READ-ONLY\n\n### Step G2: Open\n\n{}- **Action:** open it.\n\n"
                 "## After the steps\n\n{}\n")
        stated, other, step = "- **Effect:** READ-ONLY\n", "- **Effect**: READ-ONLY\n", "### Step G2: Open"
        for field in (stated, other):
            self.assertEqual(not_read_only(guide.format(field, "")), [], field)
            self.assertEqual(not_read_only(guide.format(field, field)), [], field)
        for field, values in (
                ("", []),
                ("- **Effect**: IRREVERSIBLE\n", ["IRREVERSIBLE"]),
                ("- **Effect:** REVERSIBLE\n", ["REVERSIBLE"]),
                ("- **Effect**: READ-ONLY, HIGH-BLAST-RADIUS\n", ["READ-ONLY, HIGH-BLAST-RADIUS"]),
                (stated + other, ["READ-ONLY", "READ-ONLY"]),
                (f"```\n{stated}```\n", []),
                (f"<!--\n{stated}-->\n", [])):
            with self.subTest(field):
                self.assertEqual(not_read_only(guide.format(field, "")), [(step, values)])
        # A field behind the steps is no field of the last step, and one inside a block of a step is none of the step.
        self.assertEqual(not_read_only(guide.format("", stated)), [(step, [])])
        self.assertEqual(not_read_only(guide.format(stated, "- **Effect**: REVERSIBLE")),
                         [("elsewhere", ["REVERSIBLE"])])
        self.assertEqual(not_read_only(guide.format(f"{stated}```\n- **Effect:** IRREVERSIBLE\n```\n", "")),
                         [("elsewhere", ["IRREVERSIBLE"])])
        self.assertEqual(not_read_only(guide.replace("### Step", "#### Step").format(stated, "")), [("### Step", [])])
        self.assertEqual(not_read_only(guide.replace("### Step", "#### Step").format(stated, "- **Effect:** x")),
                         [("### Step", []), ("elsewhere", ["x"])])

    def test_a_guide_that_drops_a_row_or_links_no_procedure_is_reported(self):
        guide = f"{rd.RUNBOOKS}RB-route-store.md"
        entries = [{"id": "RB-route-store", "file": guide, "kind": "investigation"},
                   {"id": "RB-store-degraded", "file": f"{rd.RUNBOOKS}RB-store-degraded.md", "kind": "procedure"},
                   {"id": "RB-hold-store", "file": f"{rd.RUNBOOKS}RB-blocker.md", "kind": "procedure"}]
        rows = [{"id": a, "severity": s, "runbook": slug} for a, s, slug in (
            ("store-regression", "page", "RB-route-store"), ("store-unread", "ticket", "RB-route-store"),
            ("hold-store", "page", "RB-hold-store"), ("store-orphan", "page", "RB-missing"))]
        routed = ("| `store-regression` | page | x | y | [RB-store-degraded](RB-store-degraded.md#store-restore) |\n"
                  "| `store-unread` | ticket | x | y | Observation |\n")
        files = {f"{rd.RUNBOOKS}RB-store-degraded.md": "# Store\n\n## Store restore\n",
                 f"{rd.RUNBOOKS}RB-blocker.md": "# Blocker\n", "docs/agents/guide.md": "# Guide\n\n## Status\n"}

        def reader(table, extra=None):
            pages = {**files, **(extra or {}), guide: table}
            return lambda path: pages[path]

        self.assertEqual(unrouted(rows, entries, reader(routed)), [
            ("store-orphan", "runbook RB-missing has no index entry")])
        renamed = {f"{rd.RUNBOOKS}RB-store-degraded.md": "# Store\n\n## Restoring the store\n"}
        self.assertEqual(unrouted(rows[:2], entries, reader(routed, renamed)), [
            ("store-regression", f"{guide} links RB-store-degraded.md#store-restore, which is no anchor of it")])
        for table, why in (
                ("| `store-unread` | ticket | x | y | Observation |\n", "holds 0 decision table lines"),
                (routed + "| `store-regression` | page | again | y | z |\n", "holds 2 decision table lines"),
                ("```\n" + routed.splitlines()[0] + "\n```\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                ("````\n```\n" + routed.splitlines()[0] + "\n```\n````\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                ("```\n~~~\n" + routed.splitlines()[0] + "\n```\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                ("<!--\n" + routed.splitlines()[0] + "\n-->\n" + routed.splitlines()[1] + "\n",
                 "holds 0 decision table lines"),
                (routed.replace("| page |", "| ticket |"), "reads no severity page"),
                (routed.replace("| page | x |", "| page | `a | b` |"), "reads no severity page"),
                (routed.replace("RB-store-degraded](RB-store-degraded", "RB-route-store](RB-route-store"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "Observation; [RB-store-degraded](RB-store-degraded.md) |"), "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "observation; [RB-store-degraded](RB-store-degraded.md) |"), "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "**Observation:** watch [RB-store-degraded](RB-store-degraded.md). |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "_`OBSERVATION`_ of [RB-store-degraded](RB-store-degraded.md) |"),
                 "links no procedure entry"),
                (routed.replace("| y | [RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "| [RB-store-degraded](RB-store-degraded.md) | Escalate |"), "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                f"`a`: [RB-store-degraded](RB-store-degraded.md#store-restore). `b`: `{rd.TBD}`; "
                                "escalate. |"), "ends a branch of it at a blocked act"),
                (routed.replace("#store-restore) |", "#store-restore). `b`: observation. |"),
                 "links no procedure entry"),
                (routed.replace("#store-restore) |", "#store-restore). `b`: escalate to the owner. |"),
                 "links no procedure entry"),
                (routed.replace("#store-restore) |", "#store-restore). `b`: [RB-route-store](RB-route-store.md). |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "Open [RB-store-degraded](RB-store-degraded.md) and ask whether it recovered? "
                                "Otherwise escalate. |"), "links no procedure entry"),
                (routed.replace("#store-restore) |", "#store-restore) now! Then escalate. |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "[Did it recover?](RB-store-degraded.md) Otherwise escalate. |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "Open [RB-store-degraded](RB-store-degraded.md) (*if it holds.*) Otherwise escalate. |"),
                 "links no procedure entry"),
                (routed.replace("RB-store-degraded.md#store-restore", "RB-gone.md"), "links RB-gone.md, which is no file"),
                (routed.replace("RB-store-degraded.md#store-restore", "RB-store-degraded.md) [x](#missing"),
                 "links #missing, which is no anchor of it"),
                (routed.replace("| y | [RB-store-degraded]", "| y [x](../gone/RB-gone.md) | [RB-store-degraded]"),
                 "links ../gone/RB-gone.md, which is no file"),
                (routed.replace("| y | [RB-store-degraded]",
                                "| y [x](../../agents/guide.md#gone) | [RB-store-degraded]"),
                 "links ../../agents/guide.md#gone, which is no anchor of it"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "`[RB-store-degraded](RB-store-degraded.md#store-restore)` |"),
                 "links no procedure entry"),
                (routed.replace("[RB-store-degraded](RB-store-degraded.md#store-restore) |",
                                "``[RB-store-degraded](RB-store-degraded.md#store-restore) ` `` |"),
                 "links no procedure entry")):
            found = "; ".join(w for a, w in unrouted(rows[:2], entries, reader(table)) if a == "store-regression")
            self.assertIn(why, found, table)
        served = routed.replace("RB-store-degraded.md#store-restore", "RB-blocker.md")
        self.assertEqual(unrouted(rows[:2], entries, reader(served)), [])
        nested = f"{rd.RUNBOOKS}routes/RB-route-store.md"
        below = [{**entries[0], "file": nested}, *entries[1:]]
        up = routed.replace("](RB-store-degraded.md#", "](../RB-store-degraded.md#")
        self.assertEqual(unrouted(rows[:2], below, lambda path: {**files, nested: up}[path]), [])
        self.assertEqual(unrouted(rows[:2], below, lambda path: {**files, nested: routed}[path]), [
            ("store-regression", f"{nested} links RB-store-degraded.md, which is no file"),
            ("store-regression", f"{nested} links no procedure entry for it")])
        # A link that leaves the repository is read from nowhere, also where the reader could give its path.
        outside = {"/tmp/notes.md": "# Notes\n", "../notes.md": "# Notes\n", "notes.md": "# Notes\n"}
        for link in ("/tmp/notes.md", "../../../../notes.md"):
            table = routed.replace("| y | [RB-store-degraded]", f"| y [x]({link}) | [RB-store-degraded]")
            self.assertEqual(unrouted(rows[:2], entries, reader(table, outside)),
                             [("store-regression", f"{guide} links {link}, which is no file")])
        inside = routed.replace("| y | [RB-store-degraded]", "| y [x](../../../notes.md) | [RB-store-degraded]")
        self.assertEqual(unrouted(rows[:2], entries, reader(inside, outside)), [])
        for elsewhere in (routed.replace("| y | [RB-store-degraded]", f"| `{rd.TBD}` | [RB-store-degraded]"),
                          routed.replace("| Observation |", f"| `{rd.TBD}`; escalate |"),
                          routed.replace("#store-restore) |", "#store-restore). `b`: [RB-hold-store](RB-blocker.md). |"),
                          routed.replace("[RB-store-degraded](", "`a. b`: [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "After the observation, [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "When needed, e.g., after a retry open [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "On a hold (5 min.): or a halt.; open [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "`a? b! c`: [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "Open ``recovered? no. yes`` then [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "Open `` `recovered`? no `` then [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "Recovered?No!Then [RB-store-degraded]("),
                          routed.replace("| page | x |", "| page | a \\| b |"),
                          routed.replace("| page | x |", "| page | a \\\\| b |"),
                          routed.replace("| page | x |", "| page | a \\\\\\| b |"),
                          routed.replace("](RB-store-degraded.md#", "](./RB-store-degraded.md#"),
                          routed.replace("](RB-store-degraded.md#", "](../failover/RB-store-degraded.md#"),
                          routed.replace("| y | [RB-store-degraded]",
                                         "| y [x](../../agents/guide.md#status) | [RB-store-degraded]"),
                          routed.replace("[RB-store-degraded](", "`[x](RB-route-store.md)` [RB-store-degraded]("),
                          routed.replace("[RB-store-degraded](", "`[old](gone.md)` [RB-store-degraded]("),
                          routed.replace("| y | [RB-store-degraded]", "| y ``[x](#missing) ` `` | [RB-store-degraded]")):
            self.assertEqual(unrouted(rows[:2], entries, reader(elsewhere)), [], elsewhere)
        self.assertEqual(sentences("`a. b`: [x](RB-x.md#a. b). Two. Three"),
                         ["`a. b`: [x](RB-x.md#a. b).", "Two.", "Three"])
        self.assertEqual(sentences("`a? b`: [x](RB-x.md#a! b)? Two! Three?! Four"),
                         ["`a? b`: [x](RB-x.md#a! b)?", "Two!", "Three?!", "Four"])
        self.assertEqual(sentences('[One?](RB-x.md) Two.) **Three!** "Four?" v1.2 holds. `a.` b'),
                         ["[One?](RB-x.md)", "Two.)", "**Three!**", '"Four?"', "v1.2 holds.", "`a.` b"])
        dropped = "| `store-regression` | page | x | y | [RB-store-degraded](RB-store-degraded.md) |\n"
        self.assertEqual(unrouted(rows[:2], entries, reader(dropped)), [
            ("store-unread", f"{guide} holds 0 decision table lines for it")])


READ_TOOLS = ("the operator's read tools its runbooks' steps use, as the runbook README names them (the store-record "
              "decoder, the host-report viewer, the sealed-status reader)")
READ_TOOLS_EXEMPT = {"GD-7": "the steps its run walks read status.json, the journal and the EC2 CLI, which no README "
                             "section marks blocked"}


class Gamedays(unittest.TestCase):
    refused = Check.refused

    def test_the_committed_catalog_holds_gd_1_to_gd_14_each_with_mode_oracle_guardrail_and_restoration(self):
        catalog = CTX["gamedays"]
        self.assertEqual([e["id"] for e in catalog["entries"]], [f"GD-{n}" for n in range(1, 15)])
        self.assertEqual([e["mode"] for e in catalog["entries"]],
                         ["rehearsal", "causal", "causal", "causal", "rehearsal", "causal", "causal", "causal",
                          "causal", "causal", "tabletop", "rehearsal", "rehearsal", "rehearsal"])
        self.assertEqual(rd.HOST_STOPS, HOST_STOPPING)
        for e in catalog["entries"]:
            self.assertTrue(e["oracle"]["reach"] and e["oracle"]["expected"] and e["guardrail"], e["id"])
            self.assertIn(e["restoration"]["class"], rd.RESTORATIONS)
            if e["id"] in HOST_STOPPING:
                self.assertTrue(set(GUARDS) <= set(e["guardrail"]), e["id"])
                self.assertNotEqual(e["restoration"]["class"], "automatic", e["id"])
            self.assertEqual({i for h in e["hypothesis"] for i in h["items"]}, set(e["items"]), e["id"])
        self.assertEqual(package(catalog, "GD-8")["injection"]["profile"], "fis-pause")
        self.assertTrue(rd.filled(catalog.get("run_rule")))
        self.assertEqual({k: b["unit"] for k, b in catalog["budgets"].items()}, BUDGETS)
        self.assertEqual(list(catalog["budgets"]), list(BUDGETS))
        self.assertTrue(all(b["value"] is None for b in catalog["budgets"].values()))
        report = rd.check(BASE, CTX)
        self.assertEqual(report["gamedays"]["GD-11"]["kind"], "rehearsal")
        self.assertEqual(report["gamedays"]["GD-2"]["kind"], "staging")
        self.assertEqual({name: g["mode"] for name, g in report["gamedays"].items()},
                         {e["id"]: e["mode"] for e in catalog["entries"]})
        for e in catalog["entries"]:
            self.assertTrue(any(rd.TBD in p for p in e["prerequisites"]), e["id"])
            self.assertTrue(report["gamedays"][e["id"]]["blocked"], e["id"])
        staged = [i for i in RECORD["items"] if i["id"].endswith("-staging-safety")]
        self.assertEqual({i["floor"] for i in staged}, {"safety"})
        self.assertIn("GD-1 is blocked: budget planned-handoff-dark-time is null", report["open"]["gamedays"])
        self.assertEqual(report["open"]["budgets"], [f"budget {b} is null" for b in BUDGETS])

    def test_each_package_digest_covers_its_entry_its_budgets_and_its_profile_only(self):
        digests = {name: g["digest"] for name, g in rd.check(BASE, CTX)["gamedays"].items()}
        self.assertEqual(len(set(digests.values())), 14)
        catalog, fis = CTX["gamedays"], CTX["fis"]
        gd2 = {k: v for k, v in package(catalog, "GD-2").items() if k != "judge"}
        self.assertEqual(digests["GD-2"], mf.canonical({"entry": gd2, "run_rule": catalog["run_rule"], "budgets": {
            b: catalog["budgets"][b] for b in ("origin-load", "re-enrollment-drain")}, "profile": None}))
        pause = fis["profiles"]["fis-pause"]
        gd8 = {k: v for k, v in package(catalog, "GD-8").items() if k != "judge"}
        self.assertEqual(digests["GD-8"], mf.canonical({
            "entry": gd8, "run_rule": catalog["run_rule"], "budgets": {}, "profile": {
                "row": pause, "eligible_types": fis["eligible_types"][pause["action"]],
                "production_timeout_io_us": fis["production_timeout_io_us"], "bounds": fis["bounds"]}}))
        judged_drill = {**package(catalog, "GD-14"), "judge": "scripts/stand-in-judge.py"}
        self.assertEqual(rd.package_digest(judged_drill, catalog["run_rule"], catalog["budgets"], fis),
                         digests["GD-14"])

        def changed(ctx):
            return {n for n, g in rd.check(BASE, ctx)["gamedays"].items() if g["digest"] != digests[n]}
        self.assertEqual(changed(packages(lambda c: package(c, "GD-9")["guardrail"].append("a new abort"))), {"GD-9"})
        self.assertEqual(changed(packages(lambda c: c["budgets"]["origin-load"].update(value=50))), {"GD-2", "GD-5"})
        self.assertEqual(changed(packages(lambda c: c.update(run_rule="another rule"))), set(digests))
        for edit in (lambda f: f["profiles"]["fis-pause"].update(duration_seconds=90),
                     lambda f: f["eligible_types"]["aws:ebs:pause-volume-io"].remove("io2"),
                     lambda f: f.update(production_timeout_io_us=1)):
            edited_fis = copy.deepcopy(fis)
            edit(edited_fis)
            self.assertEqual(changed({**CTX, "fis": edited_fis}), {"GD-8"})
        unnamed = copy.deepcopy(fis)
        unnamed["profiles"]["fis-read-latency"]["duration_seconds"] = 90
        self.assertEqual(changed({**CTX, "fis": unnamed}), set())

    def test_every_class_row_names_its_staging_evidence_or_exclusion(self):
        def hardware_instead(r):
            r["classes"]["census-full"]["evidence"].pop("staging")
            r["classes"]["census-full"]["excluded"]["hardware"] = {"reason": "none", "owner": "#290"}
        for label, edit, name in (
                ("cited row uncited", lambda r: r["classes"]["census-full"]["evidence"].pop("staging"), "census-full"),
                ("excluded row unexcluded", lambda r: r["classes"]["successor-death"]["excluded"].pop("staging"),
                 "successor-death"),
                ("delegated row unexcluded", lambda r: r["classes"]["host-loss"]["excluded"].pop("staging"),
                 "host-loss"),
                ("another kind excluded", hardware_instead, "census-full"),
                ("a rehearsal citation alone", lambda r: r["classes"]["unknown-write"]["excluded"].pop("staging"),
                 "unknown-write")):
            with self.subTest(label):
                self.refused(edited(edit), f"class {name} {NO_STAGING}")

    def test_a_package_grades_exactly_the_items_citing_it(self):
        self.refused(BASE, "package GD-9 grades no item", packages(lambda c: package(c, "GD-9").update(items=[])))
        moved = edited(lambda r: item(r, "census-full-staging").update(source="gameday:GD-10"))
        self.refused(moved, "package GD-9 grades ['census-full-staging'], but the items citing it are []")
        self.refused(BASE, "GD-9 hypothesis is no clause list", packages(
            lambda c: package(c, "GD-9")["items"].append("support-model")))

        def extra(r):
            r["items"].append({**item(r, "census-full-staging"), "id": "census-full-staging-again"})
        self.refused(edited(extra), "package GD-9 grades ['census-full-staging'], but the items citing it are "
                     "['census-full-staging', 'census-full-staging-again']")
        self.refused(edited(lambda r: item(r, "census-full-staging").update(source="gameday:GD-99")),
                     "item census-full-staging cites gameday:GD-99, which names no package of the game-day catalog")

    def test_a_package_and_the_classes_it_grades_name_each_other(self):
        self.refused(edited(lambda r: r["classes"]["census-full"]["evidence"].update(staging=["gameday:GD-2"])),
                     "class census-full cites gameday:GD-2, which grades items of ['host-loss-multi-shard'] only")

        def drilled_instead(cls):
            return lambda r: r["classes"][cls]["evidence"].update(staging=["drill:run-1"])
        self.refused(edited(source("drill", "staging"), drilled_instead("census-full")), "class census-full holds "
                     "items GD-9 grades and cites it under no staging cell")
        self.refused(edited(source("drill", "staging"), drilled_instead("reconciler-stop")), "class reconciler-stop "
                     "holds items GD-7 grades and cites it under no staging cell")
        for cls, graded in (("store-outage", "['census-full']"), (None, "['census-full']")):
            self.refused(BASE, f"GD-9 names class {cls}, but its items grade the classes {graded}",
                         packages(lambda c, cls=cls: package(c, "GD-9").update({"class": cls})))
        self.refused(BASE, "GD-14 names class census-full, but its items grade the classes []",
                     packages(lambda c: package(c, "GD-14").update({"class": "census-full"})))

    def test_only_the_gameday_source_cites_a_package_id(self):
        for item_id in ("GD-11", "gd-11"):
            with self.subTest(item_id):
                self.refused(edited(source("drill", "staging"), cite("census-full", "staging", f"drill:{item_id}")),
                             f"class census-full cites drill:{item_id}: only gameday:<GD-n> cites a game-day package")
        self.refused(edited(source("gameday", "staging")), "source gameday names the game-day catalog")
        record = edited(source("drill", "staging"), cite("successor-death", "staging", "drill:run-10"))
        self.assertNotIn("staging", rd.check(record, CTX)["classes"]["successor-death"]["excluded"])

    def test_a_malformed_item_is_refused_before_a_package_reads_it(self):
        self.refused(edited(lambda r: item(r, "census-full-staging").pop("id")), "items are no list of")
        self.refused(edited(lambda r: item(r, "census-full-staging").update({"class": ["census-full"]})),
                     "item census-full-staging names no class row")

    def test_a_tabletop_result_never_grades_a_staging_or_floor_item(self):
        self.assertEqual(BASE["classes"]["unknown-write"]["evidence"], {"rehearsal": ["gameday:GD-11"]})
        tabletop = edited(lambda r: item(r, "census-full-staging").update(source="gameday:GD-11"))
        self.refused(tabletop, "item census-full-staging cites gameday:GD-11: a game-day item is of the evidence kind")
        cited = edited(lambda r: r["classes"]["unknown-write"]["excluded"].pop("staging"),
                       lambda r: r["classes"]["unknown-write"]["evidence"].update(staging=["gameday:GD-11"]))
        self.refused(cited, "class unknown-write cites rehearsal source gameday under staging")
        self.refused(edited(lambda r: r["classes"]["census-full"]["evidence"].update(staging=["gameday:GD-15"])),
                     "class census-full cites gameday:GD-15, which names no package of the game-day catalog")
        staged = edited(lambda r: item(r, "unknown-write-tabletop").update(source="gameday:GD-2"))
        self.refused(staged, "item unknown-write-tabletop cites gameday:GD-2: a game-day item is of the evidence kind")
        self.refused(edited(lambda r: item(r, "unknown-write-tabletop").update(floor="safety")),
                     "GD-11 is a tabletop and grades a floor item")
        second = {**item(RECORD, "unknown-write-tabletop"), "id": "unknown-write-tabletop-safety", "floor": "safety"}

        def graded(c):
            package(c, "GD-11")["items"].append(second["id"])
            package(c, "GD-11")["hypothesis"][0]["items"].append(second["id"])
        self.refused(edited(lambda r: r["items"].append(dict(second))), "GD-11 is a tabletop and grades a floor item",
                     packages(graded))

    def test_a_tabletop_injects_no_fault_and_changes_no_state(self):
        self.refused(BASE, "GD-11 injection is no action with a null profile", packages(
            lambda c: package(c, "GD-11")["injection"].update(profile="fis-pause")))
        for restoration in ("destructive", "persistent-manual"):
            with self.subTest(restoration):
                self.refused(BASE, "GD-11 is a tabletop, which injects no fault", packages(
                    lambda c, r=restoration: package(c, "GD-11")["restoration"].update({"class": r})))
        self.refused(BASE, "GD-11 mode is not tabletop", packages(lambda c: package(c, "GD-11").update(
            mode="rehearsal")))
        self.refused(BASE, "GD-11 binds the budgets [('alarm-delivery-time', 'unknown-write-tabletop')]", packages(
            lambda c: package(c, "GD-11")["hypothesis"][0].update(bound="alarm-delivery-time")))

    def test_a_committed_wave_abort_sends_its_abandon_only_after_the_authorization_lapsed_and_actuation_started(self):
        """A restart is delivered and retried only under a current authorization of its release, so a wave's abort
        starts actuation again once the authorization has lapsed and abandons after; a handoff's abort has no such
        guard and takes the order of the next test."""
        stop, again, command = "stops the reconciler's actuation", "actuation starts again", "`Abandon`"
        aborts = {e["id"]: e["restoration"]["steps"].partition("On an abort")[2] for e in CTX["gamedays"]["entries"]}
        commanded = sorted(name for name, abort in aborts.items() if command in abort)
        self.assertEqual(commanded, ["GD-1", "GD-12", "GD-13"])
        for name in commanded:
            if name != "GD-1":
                order = [aborts[name].find(mark) for mark in (
                    stop, again, "after the wave's authorization has lapsed with dispatch still stopped", command)]
                self.assertEqual(order, sorted(set(order) - {-1}), name)
            self.assertIn("is accounted for by its verification, read on the gate's record, before dispatch starts "
                          "again", aborts[name], name)
            self.assertTrue(aborts[name].endswith(
                "Deploy dispatch in the zone stays stopped until each abandoned action is accounted for "
                "(RB-emergency-stop step 4)."), name)

    def test_a_committed_handoff_abort_queues_every_abandon_in_one_batch_before_actuation_starts_again(self):
        """A handoff needs no authorization, so no authorization's end stops a handoff in GD-1's abort: the gate sends
        or retries an unreleased handoff on any tick that finds it deliverable. The marks stand in the order the abort
        runs, and the catalog holds no sentence that starts actuation before the batch is queued."""
        abort = package(CTX["gamedays"], "GD-1")["restoration"]["steps"].partition("On an abort")[2]
        marks = ("stops the reconciler's actuation",
                 "an operator queues `Abandon` for every handoff the gate holds unreleased, by the ids its readback "
                 "lists (`Gate::unreleased`), in one batch",
                 "`ZoneLoop::command` queues the batch while the gate does not tick",
                 "The batch names no handoff that already verified",
                 "the loop's queue takes 64 commands (`COMMANDS_MAX`)",
                 "leaves at most two unreleased, so the batch fits the queue",
                 "Where the gate is new, as after a restart of the reconciler's process or a reopened deploy phase",
                 "the batch is queued only after that gate's rebuild from the controller's action log",
                 "a tick that decides an `Abandon` before the rebuild finds no action and refuses it",
                 "The reconciler's actuation starts again only once the batch is queued",
                 "a handoff needs no authorization",
                 "an unreleased transfer keeps its deliveries and its one retry until it verifies or is abandoned",
                 "That tick grades before it takes commands and sends only after them",
                 "an `Abandon` leaves it as it is",
                 "each other handoff of the batch is abandoned on that tick, before the phase can send or retry it")
        order = [abort.find(mark) for mark in marks]
        self.assertNotIn(-1, order, [mark for mark, at in zip(marks, order) if at == -1])
        self.assertEqual(order, sorted(order))
        self.assertEqual(abort.count("actuation starts again"), 1)
        self.assertNotIn("then abandons", abort)
        self.assertNotIn("for every admitted handoff", abort)

    def test_a_committed_handoff_abort_waits_for_an_installed_waves_authorization_before_actuation_starts(self):
        """A handoff needs no authorization, but a wave the gate holds beside it does. `Gate::tick` takes the batch
        and then calls `Gate::advance`, which admits a wave candidate while the installed authorization is current,
        and `ZoneLoop::deploy` sends an admitted action from the tick after its admission. So where a wave is
        installed, GD-1's abort lets its authorization lapse, with dispatch stopped, before the one start of
        actuation."""
        abort = package(CTX["gamedays"], "GD-1")["restoration"]["steps"].partition("On an abort")[2]
        marks = ("the rebuild then restores the handoff unreleased.",
                 "Where the gate holds an installed wave, the operator also waits, with dispatch still stopped so "
                 "that the controller renews none, until that wave's authorization has lapsed",
                 "RB-emergency-stop step 1 reads the wave in flight and its `until_us`",
                 "while the authorization is current `Gate::advance` admits a wave candidate after the tick's "
                 "commands, so a first tick under it could admit a restart, which the tick after delivers",
                 "past the authorization's end the gate admits no wave action and delivers no restart of that "
                 "release (`Gate::deliverable`)",
                 "The reconciler's actuation starts again only once the batch is queued and any such authorization "
                 "has lapsed: a handoff needs no authorization",
                 "That tick grades before it takes commands and sends only after them")
        order = [abort.find(mark) for mark in marks]
        self.assertNotIn(-1, order, [mark for mark, at in zip(marks, order) if at == -1])
        self.assertEqual(order, sorted(order))
        self.assertEqual(abort.count("actuation starts again"), 1)

    def test_a_committed_abort_stops_the_controllers_dispatch_first_and_accounts_for_each_command_sent(self):
        aborts = {e["id"]: e["restoration"]["steps"].partition("On an abort")[2] for e in CTX["gamedays"]["entries"]}
        for name in ("GD-1", "GD-12", "GD-13"):
            dispatch = aborts[name].find("dispatch at the deployment controller")
            actuation = aborts[name].find("stops the reconciler's actuation")
            self.assertTrue(0 <= dispatch < actuation, name)
            for mark in ("with the decision read for it", "counts as queued", "left queued",
                         "a restart of the reconciler's process keeps no queue"):
                self.assertIn(mark, aborts[name], name)
            self.assertNotIn("takes no command", aborts[name], name)
            self.assertIn("decides no command", aborts[name], name)
        admitted = aborts["GD-1"]
        for mark in ("reads each admitted handoff's outcome on its owner's report",
                     "is outside the gate's reach and can still transfer ownership after that read",
                     "The admitted handoffs stay unreleased meanwhile"):
            self.assertIn(mark, admitted)

    def test_a_committed_abort_that_keeps_a_hold_starts_actuation_again_before_the_hold_is_cleared(self):
        abort = package(CTX["gamedays"], "GD-5")["restoration"]["steps"].partition("On an abort")[2]
        order = [abort.find(mark) for mark in (
            "reads the store's replacement receipts and shard records before any restart",
            "starts the reconciler's actuation again with the operator zone hold in place",
            "the hold the drill set while it still stands",
            "an abort before the drill set it or after it cleared it",
            "the hold the operator sets by RB-zone-hold's directory edit before that start",
            "The first status after the start reads `holds.operator` true",
            "RB-control-plane's checks after a restart",
            "RB-zone-hold's two-person step clears it", "`holds.operator` false in the next status")]
        self.assertEqual(order, sorted(order))
        self.assertNotIn(-1, order)

    def test_a_committed_package_whose_restoration_stops_actuation_names_the_restarts_approvals(self):
        restart = ("the effect class and the approvals of RB-control-plane step 3 for a reconciler that actuates: "
                   + rd.TBD)
        entries = CTX["gamedays"]["entries"]
        stopping = [e["id"] for e in entries if "stops the reconciler's actuation" in e["restoration"]["steps"]]
        self.assertEqual(stopping, ["GD-1", "GD-2", "GD-3", "GD-4", "GD-5", "GD-7", "GD-8", "GD-10", "GD-12",
                                    "GD-13"])
        self.assertEqual([e["id"] for e in entries if restart in e["prerequisites"]], stopping)
        for e in entries:
            if e["id"] in stopping and e["id"] != "GD-7":
                self.assertEqual(e["prerequisites"][-1], restart, e["id"])

        def alone(c):
            e = package(c, "GD-8")
            e["prerequisites"] = [q if q == restart else q.replace(rd.TBD, "named in the filled package")
                                  for q in e["prerequisites"]]
            for budget in c["budgets"].values():
                budget["value"] = 50
        self.assertEqual(rd.check(BASE, packages(alone))["gamedays"]["GD-8"]["blocked"], [restart])

    def test_a_committed_package_whose_abort_sends_abandon_names_each_blocked_capability_the_abort_uses(self):
        """An abort that sends `Abandon` runs a deploy phase opened under the wave values, sends a gate command, names
        its actions by the gate's unreleased ids and reads each command's decision. The runbooks mark each of the four
        blocked, so the package lists each among its blocked prerequisites, each in one text. GD-1's request command
        is the handoff's, so its abort names the `Abandon` path and the controller's dispatch stop apart."""
        wave = ("the wave values (O-3) that open the deploy phase's gate (`rollout::Bounds::new`: `{wave_hosts}`, "
                "`{wave_handoffs}`, `{wave_window_us}`, `{wave_progress_us}`, `{wave_hold_alarm_us}`, "
                "`{wave_retry_us}` and `{wave_spacing_us}`), named in the filled package: " + rd.TBD)
        abandoning = []
        for e in CTX["gamedays"]["entries"]:
            if "`Abandon`" not in e["restoration"]["steps"].partition("On an abort")[2]:
                continue
            abandoning.append(e["id"])
            blocked = [p for p in e["prerequisites"] if p.endswith(": " + rd.TBD)]
            self.assertIn(wave, blocked, e["id"])
            for capability in ("the deploy gate's command path", "the gate's unreleased action ids",
                               "command's decision"):
                self.assertEqual(len([p for p in blocked if capability in p]), 1, (e["id"], capability))
        self.assertEqual(abandoning, ["GD-1", "GD-12", "GD-13"])
        handoff = package(CTX["gamedays"], "GD-1")["prerequisites"]
        self.assertIn("the deploy gate's command path for `Abandon` with its authentication, and the controller's "
                      "dispatch stop, which the abort uses (O-12): " + rd.TBD, handoff)

    def test_a_committed_reach_observes_the_operator_hold_and_the_batches_its_injection_sets(self):
        held = []
        for e in CTX["gamedays"]["entries"]:
            action, reach = e["injection"]["action"], e["oracle"]["reach"]
            if "operator zone hold" in action:
                held.append(e["id"])
                self.assertIn("`holds.operator` true", reach, e["id"])
                self.assertIn("`holds.operator` false", reach, e["id"])
            if "in batches" in action:
                self.assertIn("batch", reach, e["id"])
                self.assertIn("failed to inject", reach.rpartition("batch")[2], e["id"])
        self.assertEqual(held, ["GD-5"])
        reach = package(CTX["gamedays"], "GD-5")["oracle"]["reach"]
        for mark in ("and so does the status read before the first start request of every later batch",
                     "no batch of a partition after a batch of a later one",
                     "after the last batch is verified shows `holds.operator` false",
                     "before the first start request of any batch", "those batches and that order"):
            self.assertIn(mark, reach)

    def test_a_committed_reach_reads_its_state_before_each_submission_and_binds_the_injections_order(self):
        handoffs = package(CTX["gamedays"], "GD-1")["oracle"]["reach"]
        for mark in ("read before each submission name its target as its shard's standby",
                     "the first phase's request before every request of the second"):
            self.assertIn(mark, handoffs)
        rollback = package(CTX["gamedays"], "GD-13")["oracle"]["reach"]
        self.assertTrue(rollback.startswith("before each submission the drill reads"), rollback[:60])
        self.assertIn("the incompatible wave before the compatible one", rollback)

    def test_the_committed_store_outage_drill_reads_a_refused_bump_outside_the_report_and_names_a_held_restarts_ends(
            self):
        """A restart whose attempt bump the store refuses ends `Exit::Held` and hands over no final status: the host
        code builds one for a bump whose reply is unknown alone. So GD-6's reach asks the report for the drop phase's
        hold and the store principal's denied calls for the deny phase's, and the package claims no entry and no page
        for the refused hold. A held restart ends in its rerun's bump or in the takeover of the standby its shard
        record names, and the hypothesis and the expected outcome name both ends."""
        drill = package(CTX["gamedays"], "GD-6")
        reach, expected = drill["oracle"]["reach"], drill["oracle"]["expected"]
        for mark in ("in the deny phase the read of the store principal's denied calls shows the attempt bump of "
                     "that restart refused",
                     "in the drop phase the owner's report shows the restart refused at `bump` with `next` `hold` "
                     "and store class `unknown`"):
            with self.subTest("the reach", mark=mark):
                self.assertIn(mark, reach)
        with self.subTest("the reach asks no report for the refused hold"):
            self.assertNotIn("store class `refused`", reach)
        with self.subTest("what the package does not claim"):
            self.assertIn("a host report entry for the deny phase's refused hold, or a `hold-store` page on it: the "
                          "host code builds a held restart's final status for a bump whose reply is unknown alone "
                          "(`held_status` in `host/recover.rs`)", drill["not_claimed"])
        for mark in ("the restart the drill drove, held in each phase, ends in its rerun's bump at the version that "
                     "rerun reads or, where its shard record names a standby on another host, in that standby's "
                     "takeover",
                     "which commits one attempt above the record it read by its own exact-version write",
                     "and leaves the former owner no restart of the shard",
                     "a write that committed with its reply lost is adopted only through a reread after the outage "
                     "ends, ends in a same-host restart or is left behind by that takeover, never by acknowledgment "
                     "during it"):
            with self.subTest("the expected outcome", mark=mark):
                self.assertIn(mark, expected)
        with self.subTest("the hypothesis"):
            self.assertIn("; a held restart ends in its rerun's bump at the version that rerun reads or, where the "
                          "shard record names a standby on another host, in that standby's takeover by its own "
                          "exact-version write", drill["hypothesis"][3]["clause"])
        # The deny phase's read is a prerequisite the package lists, and step S1 of the runbook it names uses it.
        denied = [p for p in drill["prerequisites"] if p.startswith("the read of a principal's denied calls")]
        with self.subTest("the read the deny phase rests on"):
            self.assertEqual(denied, ["the read of a principal's denied calls, which RB-blocker step S1 uses for a "
                                      "refused write: " + rd.TBD])
            self.assertEqual(len(drill["prerequisites"]), rd.GAMEDAY_PREREQUISITES["GD-6"])
            self.assertIn("RB-hold-store", package(LIVE["gamedays"], "GD-6")["runbooks"])
        host = ROOT / "crates/kestrike/src"
        for path, code in (("host/recover.rs", "entry.held_restart().then(|| Status {"),
                           ("failover/report.rs", "activated && self.recovery.unknown_bump_hold() && *self == "
                            "diagnostic"),
                           ("failover/report.rs", "Some(RecoveryNext::Hold),\n                Some(StoreClass::"
                            "Unknown),\n            )\n    }"),
                           ("failover/flip.rs", "consumed(read, successor, None)"),
                           ("host/recover.rs", "if shard.owner == holder.host {\n        return if shard.attempts > "
                            "0 {\n            Role::Restart")):
            with self.subTest("the code the package is written from", path=path, code=code):
                self.assertIn(code, (host / path).read_text(encoding="utf-8"))

    def test_the_committed_unknown_write_tabletop_disclaims_no_fleet_run_the_fleet_judges(self):
        """The simulated fleet delivers the repeated nomination after a takeover write that did not commit and judges
        the retake: the rule names the witness the standby's agent addressed, and its live control drops the
        nomination and fails at the missing takeover. So the tabletop's `not_claimed` holds no entry that says the
        fleet does not deliver it, while its expected outcome keeps the choice the nomination starts."""
        tabletop = package(CTX["gamedays"], "GD-11")
        with self.subTest("what the tabletop does not claim"):
            self.assertEqual(tabletop["not_claimed"], ["a live unknown write, which staging cannot produce on purpose",
                                                       "how the system behaves, which the fleet world judges"])
        for stale in ("does not deliver the repeated nomination", "a fleet run of the writer's return"):
            with self.subTest("no package disclaims the fleet's run", stale=stale):
                self.assertEqual([e["id"] for e in CTX["gamedays"]["entries"]
                                  if any(stale in claim for claim in e["not_claimed"])], [])
        with self.subTest("the choice the nomination starts"):
            self.assertIn("the writer's return to its standby wait, where a repeated nomination starts the takeover "
                          "again, when it still names the predecessor owner and the writer standby",
                          tabletop["oracle"]["expected"])
        fleet = ROOT / "crates/kestrike/src/net/takeover_history_tests/fleet"
        for name, code in (("oracles.rs", "pub(crate) const TAKEOVER_RETAKEN: &str = "),
                           ("oracles.rs", "that host's agent addressed it no nomination witness for the shard that "
                            "names the target of the record that takeover read"),
                           ("oracles.rs", "if let Some(failed) = retake_verdict(report, &of_shard) {"),
                           ("restarting_tests.rs", "let report = planted(lost, Plant::DroppedNomination, 0);"),
                           ("restarting_tests.rs", 'assert_eq!(at, "no takeover after the standby wait");')):
            with self.subTest("the fleet's judgment of the repeated nomination", name=name, code=code):
                self.assertIn(code, (fleet / name).read_text(encoding="utf-8"))

    def test_a_committed_package_whose_runbooks_use_a_blocked_read_names_the_read_tools(self):
        readme = (ROOT / rd.RUNBOOKS / "README.md").read_text(encoding="utf-8")
        blocked = {"-".join(re.sub(r"[^a-z0-9 -]", "", title.lower()).split())
                   for title, body in re.findall(r"^### ([^\n]+)\n(.*?)(?=^#|\Z)", readme, re.M | re.S)
                   if rd.TBD in " ".join(body.split())}
        self.assertEqual(blocked, {"reading-the-reconciler-status", "reading-a-host-report", "reading-a-store-record"})
        try:
            index = json.loads((ROOT / rd.RUNBOOKS / "index.json").read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            self.fail(f"the runbook index does not load: {error}")
        files = {entry["id"]: entry["file"] for entry in index["entries"]}

        def owed(catalog, spelled=lambda text: text):
            # A package owes the prerequisite while a runbook it walks links a blocked section and no prerequisite of
            # it both names the read tools and carries the marker. The links are those `rd.cited_anchors` reads, as
            # in `makes`, so a link behind `./`, in angle brackets or with a title counts. `spelled` rewrites a
            # runbook's text ahead of the read, for a case that spells its links another way.
            found = []
            for e in catalog["entries"]:
                links = set()
                for slug in e["runbooks"]:
                    links |= rd.cited_anchors(spelled((ROOT / files[slug]).read_text(encoding="utf-8")))
                if links & blocked and not any(p.startswith(READ_TOOLS) and rd.TBD in p for p in e["prerequisites"]):
                    found.append(e["id"])
            return found
        self.assertEqual(owed(LIVE["gamedays"]), sorted(READ_TOOLS_EXEMPT))
        unmarked = copy.deepcopy(LIVE["gamedays"])
        handoff = package(unmarked, "GD-1")["prerequisites"]
        handoff[next(at for at, p in enumerate(handoff) if p.startswith(READ_TOOLS))] = READ_TOOLS
        self.assertEqual(owed(unmarked), ["GD-1", *sorted(READ_TOOLS_EXEMPT)])
        link = re.compile(r"\(README\.md#([a-z0-9-]+)\)")
        for label, spelled in (("links behind ./", lambda text: link.sub(r"(./README.md#\1)", text)),
                               ("links in angle brackets", lambda text: link.sub(r"(<README.md#\1>)", text)),
                               ("links with a title", lambda text: link.sub(r'(README.md#\1 "a section")', text))):
            with self.subTest(label):
                self.assertEqual(owed(unmarked, spelled), ["GD-1", *sorted(READ_TOOLS_EXEMPT)])
                self.assertEqual(owed(LIVE["gamedays"], spelled), sorted(READ_TOOLS_EXEMPT))

    def test_a_package_that_stops_or_restarts_hosts_carries_the_volume_guardrails_and_a_manual_restoration(self):
        for name in HOST_STOPPING:
            with self.subTest(name):
                for guard in GUARDS:
                    self.refused(BASE, f"{name} stops or restarts hosts, a partition or an AZ without the abort "
                                 "guardrails", packages(
                                     lambda c, name=name, guard=guard: package(c, name)["guardrail"].remove(guard)))
                self.refused(BASE, f"{name} stops or restarts hosts, which stay down until an operator step",
                             packages(lambda c, name=name: package(c, name)["restoration"].update(
                                 {"class": "automatic"})))
        only = rd.check(BASE, packages(lambda c: package(c, "GD-4").update(guardrail=list(GUARDS))))
        self.assertIn("GD-4", only["gamedays"])

    def test_a_package_names_the_owning_judge_the_grader_reruns_or_none(self):
        self.assertEqual({e["id"]: e["judge"] for e in CTX["gamedays"]["entries"] if e["judge"]},
                         {rd.RERUN: "gameday-judge"})
        for name, judge in (("GD-14", "gameday-judge"), ("GD-14", "scripts/stand-in-judge.py"),
                            ("GD-2", None), ("GD-2", "scripts/readiness.py"), ("GD-2", "scripts/tool.sh")):
            expected = repr(rd.GAMEDAY_JUDGES.get(name))
            self.refused(BASE, f"{name} judge is not {expected}, the owning judge GAMEDAY_JUDGES fixes: a package names "
                         "its owning judge by the receipt's key, that of the judge `judge` reruns over its records, or "
                         "null when none does", packages(lambda c, n=name, j=judge: package(c, n).update(judge=j)))
        self.refused(BASE, "entries are not", packages(lambda c: package(c, "GD-14").pop("judge")))

    def test_an_owning_judge_off_the_receipts_keys_ends_the_import(self):
        path = ROOT / "scripts/readiness.py"
        text = path.read_text()
        named = "GAMEDAY_JUDGES = {RERUN: GAMEDAY_TOOL}"
        self.assertEqual(text.count(named), 1)
        for judge, ends in (("GAMEDAY_TOOL", False), ('"hit-gate.py"', False), ('"tool.sh"', True)):
            with self.subTest(judge=judge):
                code = compile(text.replace(named, f"GAMEDAY_JUDGES = {{RERUN: {judge}}}"), str(path), "exec")
                namespace = {"__file__": str(path), "__name__": "readiness_copy"}
                if not ends:
                    exec(code, namespace)
                    self.assertEqual(set(namespace["GAMEDAY_JUDGES"]), {rd.RERUN})
                    continue
                with self.assertRaises(SystemExit) as caught:
                    exec(code, namespace)
                self.assertEqual(str(caught.exception), "an owning judge of a game-day package is not a key of the "
                                 "receipt's owning judges: a package names its owning judge by that key")

    def test_a_package_off_its_shape_is_refused(self):
        clause = {"clause": "x", "bound": None, "items": ["census-full-staging"]}
        for label, edit, message in (
                ("blank reach", lambda e: e["oracle"].update(reach=""), "names no reach of its intended fault"),
                ("blank expected", lambda e: e["oracle"].update(expected=" "), "and no expected outcome"),
                ("oracle key", lambda e: e["oracle"].update(extra="x"), "and no expected outcome"),
                ("mode type", lambda e: e.update(mode=["causal"]), "GD-9 mode is not causal"),
                ("mode", lambda e: e.update(mode="rehearsal"), "GD-9 mode is not causal"),
                ("foreign item", lambda e: e["hypothesis"][0].update(items=["support-model"]),
                 "hypothesis is no clause list"),
                ("empty items", lambda e: e["hypothesis"][0].update(items=[]), "hypothesis is no clause list"),
                ("blank clause", lambda e: e["hypothesis"][0].update(clause=" "), "hypothesis is no clause list"),
                ("clause key", lambda e: e["hypothesis"][0].pop("bound"), "hypothesis is no clause list"),
                ("unknown bound", lambda e: e["hypothesis"].append({**clause, "bound": "no-budget"}),
                 "hypothesis is no clause list"),
                ("bound type", lambda e: e["hypothesis"].append({**clause, "bound": 3}),
                 "hypothesis is no clause list"),
                ("no clause", lambda e: e.update(hypothesis=[]), "hypothesis is no clause list"),
                ("no guardrail", lambda e: e.update(guardrail=[]), "names no abort guardrail"),
                ("blank guardrail", lambda e: e.update(guardrail=[" "]), "names no abort guardrail"),
                ("one blank guardrail", lambda e: e["guardrail"].append(" "), "names no abort guardrail"),
                ("one blank not_claimed", lambda e: e["not_claimed"].append(" "), "GD-9 claim and not_claimed"),
                ("one blank item", lambda e: e["items"].append(" "), "package GD-9 grades no item"),
                ("injection key", lambda e: e["injection"].update(extra=1), "injection is no action"),
                ("restoration key", lambda e: e["restoration"].update(extra=1), "restoration is no class"),
                ("restoration class", lambda e: e["restoration"].update({"class": "manual"}),
                 "restoration is no class"),
                ("blank steps", lambda e: e["restoration"].update(steps=""), "restoration is no class"),
                ("blank action", lambda e: e["injection"].update(action=""), "injection is no action"),
                ("runbook", lambda e: e.update(runbooks=["RB-missing"]), "names a runbook the index lacks"),
                ("runbooks type", lambda e: e.update(runbooks={}), "names a runbook the index lacks"),
                ("class type", lambda e: e.update({"class": 3}), "GD-9 class is neither null nor a text"),
                ("blank claim", lambda e: e.update(claim=""), "GD-9 claim and not_claimed"),
                ("no not_claimed", lambda e: e.update(not_claimed=[]), "GD-9 claim and not_claimed"),
                ("blank not_claimed", lambda e: e.update(not_claimed=[" "]), "GD-9 claim and not_claimed"),
                ("prerequisites type", lambda e: e.update(prerequisites="none"), "GD-9 prerequisites"),
                ("blank prerequisite", lambda e: e.update(prerequisites=[""]), "GD-9 prerequisites"),
                ("no prerequisite", lambda e: e.update(prerequisites=[]), "GD-9 prerequisites"),
                ("prerequisite deleted", lambda e: e["prerequisites"].pop(), "GD-9 prerequisites"),
                ("prerequisite added", lambda e: e["prerequisites"].append("another"), "GD-9 prerequisites"),
                ("prerequisite repeated", lambda e: e["prerequisites"].__setitem__(1, e["prerequisites"][0]),
                 "GD-9 prerequisites"),
                ("entry key", lambda e: e.pop("runbooks"), "entries are not"),
                ("unknown class", lambda e: e.update({"class": "no-class"}), "GD-9 names class no-class")):
            with self.subTest(label):
                self.refused(BASE, message, packages(lambda c, edit=edit: edit(package(c, "GD-9"))))
        self.refused(BASE, "entries are not", packages(lambda c: c["entries"].reverse()))
        for label, edit, message in (
                ("budgets", lambda c: c.update(budgets=list(c["budgets"])), "budgets are not"),
                ("budget", lambda c: c["budgets"].update({"origin-load": ["unit", "meaning", "value"]}),
                 "budgets are not"),
                ("entries", lambda c: c.update(entries=5), "entries are not"),
                ("entry", lambda c: c["entries"].__setitem__(8, list(c["entries"][8])), "entries are not"),
                ("hypothesis", lambda c: package(c, "GD-9").update(hypothesis=5), "hypothesis is no clause list"),
                ("clause", lambda c: package(c, "GD-9")["hypothesis"].__setitem__(0, ["clause", "bound", "items"]),
                 "hypothesis is no clause list"),
                ("bound", lambda c: package(c, "GD-9")["hypothesis"][0].update(bound=["origin-load"]),
                 "hypothesis is no clause list"),
                ("injection", lambda c: package(c, "GD-9").update(injection=["action", "profile"]),
                 "injection is no action"),
                ("oracle", lambda c: package(c, "GD-9").update(oracle=["reach", "expected"]),
                 "oracle names no reach"),
                ("restoration", lambda c: package(c, "GD-9").update(restoration=["class", "steps"]),
                 "restoration is no class")):
            with self.subTest(label):
                self.refused(BASE, message, packages(edit))

    def test_the_catalog_head_and_budgets_are_fixed(self):
        for label, edit in (("catalog", lambda c: c.update(catalog="gamedays")), ("version", lambda c: c.update(
                version=0)), ("extra key", lambda c: c.update(extra=1)), ("no budgets", lambda c: c.pop("budgets")),
                ("no run rule", lambda c: c.pop("run_rule", None)),
                ("blank run rule", lambda c: c.update(run_rule=" "))):
            with self.subTest(label):
                self.refused(BASE, "the head is not", packages(edit))
        for label, edit in (
                ("negative", lambda c: c["budgets"]["origin-load"].update(value=-1)),
                ("zero", lambda c: c["budgets"]["origin-load"].update(value=0)),
                ("empty", lambda c: c.update(budgets={})), ("pruned", lambda c: c["budgets"].pop("origin-load")),
                ("no unit", lambda c: c["budgets"]["origin-load"].pop("unit")),
                ("unit", lambda c: c["budgets"]["origin-load"].update(unit="s")),
                ("blank meaning", lambda c: c["budgets"]["origin-load"].update(meaning=" ")),
                ("extra", lambda c: c["budgets"].update(extra={"unit": "s", "meaning": "x", "value": None}))):
            with self.subTest(label):
                self.refused(BASE, "budgets are not", packages(edit))

    def test_each_package_keeps_the_budget_bindings_and_the_fault_action_the_ticket_fixes(self):
        self.refused(BASE, "GD-2 binds the budgets [('re-enrollment-drain', 'host-loss-multi-shard-staging')]",
                     packages(unbind("GD-2", "origin-load", "host-loss-multi-shard-staging")))
        self.refused(BASE, "GD-7 binds the budgets [('re-enrollment-drain', 'control-plane-outage-staging')]",
                     packages(unbind("GD-7", "re-enrollment-drain", "reconciler-stop-staging")))
        for profile in ("fis-read-latency", "fis-unknown", None):
            with self.subTest(profile):
                self.refused(BASE, "GD-8 injection is no action with a fault-injection profile of the action "
                             "aws:ebs:pause-volume-io", packages(lambda c, profile=profile: package(
                                 c, "GD-8")["injection"].update(profile=profile)))
        self.refused(BASE, "GD-1 injection is no action with a null profile",
                     packages(lambda c: package(c, "GD-1")["injection"].update(profile="fis-pause")))
        fis = copy.deepcopy(CTX["fis"])
        fis["eligible_types"].pop("aws:ebs:pause-volume-io")
        self.refused(BASE, "GD-8 injection is no action", {**CTX, "fis": fis})

    def test_a_fault_injection_manifest_without_its_maps_is_refused_with_or_without_the_catalog(self):
        absent = {**CTX, "files": {**CTX["files"], "gamedays_sha256": None}, "gamedays": None}
        for fis in ({"profiles": "fis-pause", "eligible_types": {}}, {"profiles": {}}, [],
                    {"profiles": {"fis-pause": None}, "eligible_types": {}},
                    {**CTX["fis"], "profiles": {**CTX["fis"]["profiles"], "fis-unstated": None}}):
            with self.subTest(fis=fis):
                self.refused(BASE, "malformed fault-injection profiles: it holds no profiles map", {**CTX, "fis": fis})
                self.refused(edited(without_catalog), "malformed fault-injection profiles", {**absent, "fis": fis})

    def test_a_floor_item_carries_no_budget_and_a_staging_safety_item_keeps_its_simulation_twin(self):
        self.refused(edited(lambda r: item(r, "planned-handoff-staging").update(floor="retention")),
                     "GD-1 bounds a clause that grades the floor items ['planned-handoff-staging']")
        self.refused(edited(lambda r: item(r, "host-loss-multi-shard-safety").update(floor=None)),
                     "class host-loss-multi-shard holds no simulation safety floor item")
        self.assertIn("host-loss-multi-shard-staging-safety", rd.check(BASE, CTX)["floors"]["safety"])

    def test_a_package_keeps_its_staging_safety_items_and_no_other_on_the_safety_floor(self):
        for name, package_id, held in (("planned-handoff-staging-safety", "GD-1", []),
                                       ("reconciler-stop-staging-safety", "GD-7",
                                        ["control-plane-outage-staging-safety"])):
            with self.subTest(name):
                self.refused(edited(lambda r, name=name: item(r, name).update(floor=None)),
                             f"{package_id} holds the safety floor items {held}, not the items")
        self.refused(edited(lambda r: item(r, "census-full-staging").update(floor="safety")),
                     "GD-9 holds the safety floor items ['census-full-staging'], not the items []")
        on_floor = {i["id"] for i in BASE["items"] if i["floor"] == "safety" and i["kind"] == "staging"}
        self.assertEqual(on_floor, {i for held in rd.GAMEDAY_SAFETY.values() for i in held})

    def test_a_tabletop_item_is_invalidated_by_a_runbook_change(self):
        self.assertIn("runbook", item(BASE, "unknown-write-tabletop")["invalidators"])
        self.refused(edited(lambda r: item(r, "unknown-write-tabletop").update(invalidators=["revision", "catalog"])),
                     "GD-11 is a tabletop of a runbook, and its items ['unknown-write-tabletop'] lack the runbook "
                     "invalidator")

    def test_an_item_of_a_rehearsal_that_lists_a_runbook_is_invalidated_by_a_runbook_change(self):
        """A rehearsal carries out its runbooks' procedure, so a changed step changes what its run must show, while
        the package's digest reads no runbook file. The rule asks the label of a rehearsal that lists a runbook and
        of no other package by its list: a causal package states its expected outcome in its own entry, and a
        rehearsal with an empty list walks no runbook."""
        modes = {e["id"]: (e["mode"], e["runbooks"]) for e in LIVE["gamedays"]["entries"]}
        rehearsing = {name: runbooks for name, (mode, runbooks) in modes.items() if mode == "rehearsal" and runbooks}
        self.assertEqual(rehearsing, {"GD-1": ["RB-handoff"], "GD-5": ["RB-zone-hold", "RB-zone-return"],
                                      "GD-12": ["RB-wave"], "GD-13": ["RB-rollback", "RB-wave"]})
        owing = [i["id"] for i in RECORD["items"] if (i["source"] or "").partition(":")[2] in rehearsing]
        self.assertEqual(len(owing), 9)
        for name in owing:
            self.assertIn("runbook", item(RECORD, name)["invalidators"], name)

        def unlabeled(name):
            record = copy.deepcopy(RECORD)
            item(record, name)["invalidators"].remove("runbook")
            return record
        self.refused(unlabeled("az-loss-return-staging"), "GD-5 rehearses the runbooks ['RB-zone-hold', "
                     "'RB-zone-return'], and its items ['az-loss-return-staging'] lack the runbook invalidator", LIVE)

        causal = [i["id"] for i in RECORD["items"] if modes.get((i["source"] or "").partition(":")[2], ("", []))
                  == ("causal", ["RB-census"])]
        self.assertEqual(causal, ["census-full-staging"])
        self.assertNotIn("runbook", item(RECORD, "census-full-staging")["invalidators"])
        self.assertIn("GD-9", rd.check(RECORD, LIVE)["gamedays"])
        self.assertEqual(package(CTX["gamedays"], "GD-1")["runbooks"], [])
        listless = edited(lambda r: item(r, "planned-handoff-staging")["invalidators"].remove("runbook"))
        self.assertIn("GD-1", rd.check(listless, CTX)["gamedays"])

    def test_an_item_of_a_package_whose_oracle_reads_the_runbook_index_is_invalidated_by_a_runbook_change(self):
        indexed = sorted(e["id"] for e in CTX["gamedays"]["entries"] if rd.RUNBOOK_INDEX in e["oracle"]["expected"])
        self.assertEqual(indexed, ["GD-14"])
        for name in ("safety-alarm-routing-staging", "paging-route-drill-staging"):
            self.assertIn("runbook", item(BASE, name)["invalidators"], name)
        self.refused(
            edited(lambda r: item(r, "paging-route-drill-staging").update(
                invalidators=["revision", "catalog", "guardrail"])),
            "GD-14's oracle reads the runbook index, and its items ['paging-route-drill-staging'] lack the runbook "
            "invalidator")

        def reads_the_index(c):
            package(c, "GD-9")["oracle"]["expected"] += f"; each page names its entry of the {rd.RUNBOOK_INDEX}"
        self.assertNotIn("runbook", item(BASE, "census-full-staging")["invalidators"])
        self.refused(BASE, "GD-9's oracle reads the runbook index, and its items ['census-full-staging'] lack the "
                     "runbook invalidator", packages(reads_the_index))
        bound = edited(lambda r: item(r, "census-full-staging")["invalidators"].append("runbook"))
        self.assertIn("GD-9", rd.check(bound, packages(reads_the_index))["gamedays"])

    def test_the_rollback_refusal_items_are_invalidated_by_a_format_change_and_the_record_names_declared_formats(self):
        """`rollout::compatible` judges every format family, the exchanged ones beside the stored, in both directions
        over the builds' declared format sets, and GD-13's reach picks its two artifacts by those sets. A change to
        the format set so changes which pair injects, and the record names the declared formats as the package does."""
        reading = [e["id"] for e in CTX["gamedays"]["entries"] if "declared format set" in e["oracle"]["reach"]]
        self.assertEqual(reading, ["GD-13"])
        graded = [i for i in RECORD["items"] if i["source"] == "gameday:GD-13"]
        self.assertEqual([i["id"] for i in graded], ["rollback-refusal-staging", "rollback-refusal-staging-safety"])
        for i in graded:
            self.assertIn("format", i["invalidators"], i["id"])
        self.assertIn("a rollback whose declared formats are incompatible", package(CTX["gamedays"], "GD-13")["claim"])
        meaning = RECORD["classes"]["rollback-refusal"]["meaning"]
        criterion = item(RECORD, "format-set")["criterion"]
        self.assertIn("whose declared formats are incompatible is refused before any restart", meaning)
        self.assertIn("reads every format version the target declares it writes and the target reads theirs, in "
                      "every family, stored or exchanged", criterion)
        for text in (meaning, criterion):
            self.assertNotIn("stored formats", text)

    def test_the_committed_fire_drill_links_only_the_revision_of_an_entry_a_met_rehearsal_verified(self):
        """The index checks `verified_revision` for its commit shape alone and keeps a rehearsal that was not MET on
        a DRAFT entry, so a DRAFT entry can hold a revision. The drill's prerequisite and its expected outcome ask
        the entry's status, one of the two a MET rehearsal gives, beside the revision."""
        self.assertEqual(list(rd.VERIFIED), [s for s in rd.STATUSES if s != "DRAFT"])
        met = " or ".join(rd.VERIFIED)
        self.assertEqual(met, "VERIFIED or VERIFIED WITH LIMITATIONS")
        drill = package(CTX["gamedays"], "GD-14")
        self.assertEqual(drill["prerequisites"][-1], "the pinned runbook index holds, for every runbook a drilled "
                         f"alarm's catalog row names, an entry whose `status` is {met}, with its `verified_revision`: "
                         + rd.TBD)
        self.assertIn("the revision the pinned runbook index records as that entry's `verified_revision`, the "
                      f"entry's `status` being {met}, and a page whose link is missing, names another runbook or "
                      "names a revision other than a verified one fails the objective", drill["oracle"]["expected"])
        self.assertEqual(len(drill["prerequisites"]), rd.GAMEDAY_PREREQUISITES["GD-14"])

    def test_a_package_item_is_invalidated_by_a_guardrail_and_by_the_manifest_of_its_profile(self):
        for name, package_id, label, owed in (
                ("census-full-staging", "GD-9", "guardrail", ["guardrail"]),
                ("unknown-write-tabletop", "GD-11", "guardrail", ["guardrail"]),
                ("volume-impairment-hold-staging-safety", "GD-8", "manifest", ["guardrail", "manifest"])):
            with self.subTest(name):
                self.assertIn(label, item(BASE, name)["invalidators"])
                self.refused(edited(lambda r, n=name, gone=label: item(r, n)["invalidators"].remove(gone)),
                             f"{package_id} items ['{name}'] lack the invalidators {owed}")

    def test_the_base_context_checks_when_the_committed_catalog_names_a_runbook(self):
        live = copy.deepcopy(LIVE)
        package(live["gamedays"], "GD-11")["runbooks"] = [SLUG]
        with mock.patch.dict(globals(), LIVE=live):
            ctx = state()
        self.assertEqual(rd.check(BASE, ctx)["verdict"], "NOT READY")

    def test_a_catalog_file_that_holds_no_object_is_refused(self):
        for data, parsed in ((b"null", None), (b"[]", [])):
            ctx = {**CTX, "files": {**CTX["files"], "gamedays_sha256": data}, "gamedays": parsed}
            pinned = edited(lambda r, d=data: r["pins"].update(gamedays_sha256=hashlib.sha256(d).hexdigest()))
            self.refused(pinned, "the head is not", ctx)

    def test_set_budgets_and_met_prerequisites_unblock_the_packages(self):
        report = rd.check(BASE, packages(ready))
        self.assertEqual(report["open"]["gamedays"],
                         ["GD-11 is blocked: it names no runbook to walk", rd.STANDING["gamedays"]])
        self.assertEqual(report["gamedays"]["GD-11"]["blocked"], ["it names no runbook to walk"])
        self.assertEqual(report["gamedays"]["GD-2"]["blocked"], [])
        self.refused(edited(lambda r: r["gates"]["gamedays"].update(lifted=True)),
                     "gate gamedays is lifted while GD-11 is blocked: it names no runbook to walk", packages(ready))
        self.assertNotIn("budgets", report["open"])
        self.assertEqual(report["gamedays"]["GD-8"]["blocked"], [])

    def test_a_package_lists_exactly_its_missing_prerequisites_and_its_own_null_budgets(self):
        missing = package(CTX["gamedays"], "GD-2")["prerequisites"][1]

        def mixed(c):
            e = package(c, "GD-2")
            e["prerequisites"] = [p.replace(rd.TBD, "named in the filled package") if p != missing else p
                                  for p in e["prerequisites"]]
            c["budgets"]["origin-load"]["value"] = 50
        report = rd.check(BASE, packages(mixed))
        self.assertEqual(report["gamedays"]["GD-2"]["blocked"], [missing, "budget re-enrollment-drain is null"])
        self.assertEqual(report["open"]["budgets"], [f"budget {b} is null" for b in BUDGETS if b != "origin-load"])

        prerequisites = package(CTX["gamedays"], "GD-2")["prerequisites"]
        self.assertEqual(len(prerequisites), rd.GAMEDAY_PREREQUISITES["GD-2"])
        self.assertEqual(len(prerequisites), 6)
        unbound = prerequisites[4]
        self.assertTrue(unbound.startswith("the run's evidence is bound to sources its judge can check"), unbound)

        def evidence_unbound(c):
            ready(c)
            e = package(c, "GD-2")
            e["prerequisites"][4] = unbound
        self.assertEqual(rd.check(BASE, packages(evidence_unbound))["gamedays"]["GD-2"]["blocked"], [unbound])

        linked = [e["id"] for e in CTX["gamedays"]["entries"] if "`verified_revision`" in e["oracle"]["expected"]]
        self.assertEqual(linked, ["GD-14"])
        unverified = package(CTX["gamedays"], "GD-14")["prerequisites"][-1]
        self.assertTrue(unverified.startswith("the pinned runbook index holds, for every runbook a drilled alarm's "
                                              "catalog row names, an entry whose `status` is"), unverified)

        def index_unverified(c):
            ready(c)
            package(c, "GD-14")["prerequisites"][-1] = unverified
        self.assertEqual(rd.check(BASE, packages(index_unverified))["gamedays"]["GD-14"]["blocked"], [unverified])

        zone_return = package(CTX["gamedays"], "GD-5")["prerequisites"]
        self.assertEqual(len(zone_return), rd.GAMEDAY_PREREQUISITES["GD-5"])
        blocked = zone_return[3:]
        self.assertTrue(blocked[0].startswith(READ_TOOLS), blocked[0])
        self.assertIn("RB-zone-return step 3", blocked[1])

        def return_blocked(c):
            ready(c)
            package(c, "GD-5")["prerequisites"][3:] = blocked
        self.assertEqual(rd.check(BASE, packages(return_blocked))["gamedays"]["GD-5"]["blocked"], blocked)

        def met(c):
            for e in c["entries"]:
                e["prerequisites"] = [p.replace(rd.TBD, "named in the filled package") for p in e["prerequisites"]]
        self.assertEqual(rd.check(BASE, packages(met))["gamedays"]["GD-7"]["blocked"],
                         ["budget re-enrollment-drain is null"])

    def test_an_unpinned_catalog_keeps_the_budgets_gate_open(self):
        unpinned = edited(lambda r: r["pins"].update(gamedays_sha256=None))
        report = rd.check(unpinned, packages(ready))
        self.assertEqual(report["open"]["budgets"], ["pin gamedays_sha256 is null, so the record pins no budget "
                                                     "value"])
        self.refused(edited(lambda r: r["pins"].update(gamedays_sha256=None),
                            lambda r: r["gates"]["budgets"].update(lifted=True)), "gate budgets is lifted while",
                     packages(ready))

    def test_an_absent_catalog_lists_no_package_and_keeps_its_gates_open(self):
        ctx = {**CTX, "files": {**CTX["files"], "gamedays_sha256": None}, "gamedays": None}
        self.refused(edited(lambda r: r["pins"].update(gamedays_sha256=None)), "class host-loss-multi-shard cites "
                     "gameday:GD-2, which names no package of the game-day catalog", ctx)
        report = rd.check(edited(without_catalog), ctx)
        self.assertEqual(report["gamedays"], {})
        self.assertEqual(report["open"]["budgets"], ["the game-day catalog verification/readiness/gamedays.json is "
                                                     "absent, so no budget value is set"])
        self.assertEqual(report["open"]["gamedays"], ["pin gamedays_sha256 is null, so the record pins no "
                                                      "verification/readiness/gamedays.json"])
        for name in ("gamedays", "budgets"):
            self.refused(edited(without_catalog, lambda r, n=name: r["gates"][n].update(lifted=True)),
                         f"gate {name} is lifted while", ctx)

    def test_a_citation_of_a_package_needs_the_catalog(self):
        absent = copy.deepcopy(CTX)
        absent["gamedays"] = None
        absent["files"] = {**absent["files"], "gamedays_sha256": None}
        self.refused(edited(lambda r: r["pins"].update(gamedays_sha256=None)), "class host-loss-multi-shard cites "
                     "gameday:GD-2", absent)


REV = "c" * 40


class Fake:
    """Owning judges whose results the test supplies by path, so the readiness judge's own rules are what run."""

    def __init__(self, results):
        self.results, self.seen = results, {}

    def _get(self, key):
        result = self.results[key]
        if isinstance(result, Exception):
            raise result
        return copy.deepcopy(result)

    def acceptance(self, path):
        return self._get(path)

    def lane(self, job, module, evidence, revision):
        return self._get(evidence)

    def hit_gate(self, path):
        return self._get(path)

    def fis(self, profile, files, revision):
        return self._get(files["episode"])

    def gameday(self, path):
        return self._get(path)

    def rerun(self, evidence):
        """The result supplied for `evidence`; MIRROR stands for a directory whose rerun reproduces the GD-2 record the
        results hold, whatever it states."""
        if self.results.get(evidence) is not MIRROR:
            return self._get(evidence)
        stated = self.results["gd-GD-2"]
        return {"record": copy.deepcopy(stated["record"]), "identity": {"seal_sha256": SEAL_PIN}} \
            if "record" in stated else copy.deepcopy(stated)

    def rehearsal(self, path):
        return self._get(path)


def acceptance_receipt(verdict="pass", revision=REV, accepted=True):
    classes = {name: {"verdict": verdict, "columns": {column: {"structural": {"kinds": {
        k: {"verdict": verdict} for k in mf.EVIDENCE}}} for column in rd.acc.COLUMNS}} for name in RECORD_CLASSES}
    return {"receipt": {"classes": classes, "accepted": accepted, "evidence": {"lanes": {"lane": "3" * 64}}},
            "revision": revision, "identity": {"inputs_sha256": "1" * 64, "receipt_sha256": "2" * 64,
                                               "accepted": accepted}}


RECORD_CLASSES = [n for n, c in RECORD["classes"].items() if c["delegated"] == "acceptance"]
LANE_RECORDS = sorted({i["source"][7:] for i in RECORD["items"] if (i["source"] or "").startswith("record:")})


def digest_of(ctx, name):
    """The digest `check` reports for package `name` under `ctx`'s catalog and profiles."""
    return rd.package_digest(package(ctx["gamedays"], name), ctx["gamedays"]["run_rule"], ctx["gamedays"]["budgets"],
                             ctx["fis"])


FIXTURES = tempfile.TemporaryDirectory(prefix="readiness-fixtures-")
(Path(FIXTURES.name) / RUNBOOK).parent.mkdir(parents=True)
(Path(FIXTURES.name) / RUNBOOK).write_bytes(b"# Hold\n")


def budgeted(ctx):
    """`ctx` with every game-day budget set, every prerequisite met and each tabletop naming the fixture runbook, as
    `passing()` records it, so no package is blocked once the index holds that runbook."""
    for b in ctx["gamedays"]["budgets"].values():
        b["value"] = 60
    for e in ctx["gamedays"]["entries"]:
        e["prerequisites"] = [p.replace(rd.TBD, "named in the filled package") for p in e["prerequisites"]]
        if e["mode"] == "tabletop" and not e["runbooks"]:
            e["runbooks"] = [SLUG]
    return ctx


BUDGETED = budgeted(copy.deepcopy(CTX))
# The seal a GD-2 inputs entry pins and its run record carries, and the evidence whose rerun reproduces that record.
SEAL_PIN, MIRROR = "d" * 64, object()


def run_record(name, verdict=None, status="COMPLETED", revision=REV, objectives=None, date="2026-11-20", **fields):
    entry = package(BUDGETED["gamedays"], name)
    causal = entry["mode"] == "causal"
    people = {"executor": "operator-b", "author": "operator-a"} if entry["mode"] == "tabletop" else {}
    return {"record": {"id": name, "mode": entry["mode"], "revision": revision, "run_status": status,
                       "verdict": verdict or ("HELD" if causal else "MET"), "package_sha256": "9" * 64,
                       "catalog_sha256": digest_of(BUDGETED, name), "objectives": objectives, "date": date,
                       **people, **({"seal": {"sha256": SEAL_PIN, "time": 430}} if name == rd.RERUN else {}),
                       **fields},
            "identity": {"record_sha256": "8" * 64, "date": date}}


PAUSE = mf.canonical(LIVE["fis"]["profiles"]["fis-pause"])
FIS_MANIFEST = hashlib.sha256(LIVE["files"]["fis_profiles_sha256"]).hexdigest()
LANE_ENVELOPE = {"version": 1, "section": "hardware"}
EPISODE_ENVELOPE = {"version": 1, "section": "fis"}


def observed(name, ordinal, mark):
    """An event the lane relayed from its case, with `mark` the controller's latest ordinal when it was appended."""
    return {"kind": "observed", "name": name, "ordinal": ordinal, "after": {} if mark is None else {"fis": mark}}


WINDOW = {"start_ordinal": 2, "end_ordinal": 4}
WITNESSED = [observed("timeout", 3, 2), observed("restored", 5, 4)]


def episode(**changes):
    """A judged fault-injection episode of fis-pause that the controller closed HELD with its release proof, its
    fault window, and its bindings to the lane receipt bytes and the pinned profile; the lane receipt observed a
    timeout after the fault-start mark and restored bytes after the fault-end mark."""
    value = {"episode": {"profile": "fis-pause", "episode": "ep-1", "status": "COMPLETED", "verdict": "HELD",
                         "abort": None, "release_proof": True, "hardware_manifest": {"sha256": "e" * 64},
                         "lane_receipt_sha256": "f" * 64, "profile_sha256": PAUSE,
                         "fis_profiles_sha256": FIS_MANIFEST, "effect_window": dict(WINDOW)},
             "lane": True, "revision": REV, "reasons": [], "drift": [], "lane_manifest": "e" * 64,
             "profile_sha256": PAUSE, "fis_profiles_sha256": FIS_MANIFEST, "observed": copy.deepcopy(WITNESSED),
             "identity": {"episode_sha256": "6" * 64, "lane_sha256": "f" * 64}}
    value["episode"].update(changes)
    return value


def passing(stand_ins=True):
    """A record, context, inputs file and evidence under which every item passes and every gate is lifted except
    gamedays, monitors and runbooks: the simulation items of an own class row with no source read a simulation
    catalog record, the other items with no machine source become reviewer items, their class rows leave review open,
    the not-applicable reasons carry an approver, and no game-day package is blocked: the index holds the fixture
    runbook the tabletop names, as a DRAFT entry whose file lies under the fixture root. With `stand_ins` each package
    without an owning judge names STAND_IN as its judge, which `judged` admits, so its run record stands as a judge's
    confirmed record; without them the catalog names the committed judges."""
    record = copy.deepcopy(BASE)
    for i in record["items"]:
        own = record["classes"].get(i["class"], {}).get("delegated") is None
        if i["source"] is None and i["kind"] == "simulation" and own:
            i["source"] = "record:client-route-high-water"
        elif i["source"] is None:
            i.update(kind="review", source="review")
            record["classes"].get(i["class"], {}).get("excluded", {}).pop("review", None)
        if i["applicability"] != "applicable":
            i["applicability"]["approver"] = "risk-authority"
        i["max_age_days"] = 30
    record["authority"] = {"launch": "launch-authority", "risk": "risk-authority"}
    ctx = budgeted(state(acceptance_gates=[], end_blocked=False, replayed=True, preserved=True, **CLEAR))
    with_index(record, ctx, entry(actions=[]))
    ctx["root"] = Path(FIXTURES.name)
    for e in ctx["gamedays"]["entries"]:
        e["judge"] = e["judge"] or (STAND_IN if stand_ins else None)
    for name in rd.GATES:
        if name not in ("gamedays", "monitors", "runbooks"):
            record["gates"][name]["lifted"] = True
    results = {"acc": acceptance_receipt(), "lane": {"obligations": LANE_RECORDS, "refusals": [], "revision": REV,
                                                     "receipt_sha256": "3" * 64, "judge_sha256": "4" * 64},
               "hit": {"receipt": {"verdict": "pass", "candidate": REV, "pacing": {"verdict": "pass"}, "cells": {}},
                       "identity": {"campaign_sha256": "5" * 64, "receipt_sha256": "a" * 64}},
               "fis": episode(), **{f"gd-{g}": run_record(g) for g in rd.GAMEDAYS}, f"ev-{rd.RERUN}": MIRROR}
    reviews = [{"item": i["id"], "reviewer": "reviewer-a", "revision": REV, "date": "2026-11-20",
                "artifact_sha256": "7" * 64, "grade": "VERIFIED", "reason": "inspected"}
               for i in record["items"] if i["source"] == "review"]
    inputs = {"revision": REV, "date": "2026-11-21", "acceptance": "acc", "hit_gate": "hit",
              "lanes": [{"job": "workspace", "module": None, "evidence": "lane"}],
              "fis": {"fis-pause": {"episode": "fis", "lane": "fis-lane"}},
              "gamedays": [{"id": g, "package_sha256": "9" * 64, "catalog_sha256": digest_of(ctx, g),
                            "record": f"gd-{g}",
                            **({"seal_sha256": SEAL_PIN, "evidence": f"ev-{g}"} if g == rd.RERUN else {})}
                           for g in rd.GAMEDAYS], "reviews": reviews}
    return record, ctx, inputs, results


def with_index(record, ctx, *entries):
    """Put a runbook index of `entries` in `ctx` and pin it in `record`."""
    index = indexed(entries)
    ctx["files"]["runbooks_sha256"] = index
    record["pins"]["runbooks_sha256"] = hashlib.sha256(index).hexdigest()


def all_lifted(root):
    """`passing()` with every gate lifted: a pinned alarm catalog whose one paging row links a VERIFIED runbook
    under `root`, MILD_BODY, so that row is the one cause the rung rule has to hold its entry."""
    record, ctx, inputs, results = passing()
    (root / RUNBOOK).parent.mkdir(parents=True, exist_ok=True)
    body = MILD_BODY
    (root / RUNBOOK).write_bytes(body)
    slug = SLUG
    catalog = json.dumps({"rows": [{"id": "hold-device", "severity": "page", "runbook": slug,
                                    "basis": {"window.reports": "derived"}}]}).encode()
    ctx["files"]["alarms_sha256"] = catalog
    record["pins"]["alarms_sha256"] = hashlib.sha256(catalog).hexdigest()
    with_index(record, ctx, entry(alarms=["hold-device"], **{**rehearsed(body), "rungs": ["tabletop", "game-day"]}))
    ctx["root"] = root
    for name in ("gamedays", "monitors", "runbooks"):
        record["gates"][name]["lifted"] = True
    return record, ctx, inputs, results


# The owning judge a package of a `passing()` catalog names in place of a judge no script under scripts/ holds yet.
STAND_IN = "scripts/stand-in-judge.py"


def stand_in_confirms(ev, identity):
    """The stand-in judge's confirmation of a run record: no refusal and no doubt."""
    return None, None


@contextmanager
def stand_in_judges(ctx):
    """GAMEDAY_JUDGES with each package `ctx`'s catalog judges by STAND_IN added, and GAMEDAY_CONFIRMS with
    `stand_in_confirms` for each, for the run of one judge."""
    named = {e["id"]: e["judge"] for e in (ctx["gamedays"] or {"entries": []})["entries"] if e["judge"] == STAND_IN}
    with mock.patch.dict(rd.GAMEDAY_JUDGES, named), mock.patch.dict(
            rd.GAMEDAY_CONFIRMS, dict.fromkeys(named, stand_in_confirms)):
        yield


def judged(record, ctx, inputs, results):
    with stand_in_judges(ctx):
        return rd.judge(record, inputs, ctx, Fake(results), "a" * 64, "b" * 64)


def unaged(record):
    """Null every item's `max_age_days`, as the committed record holds them, and leave the evidence-age gate open."""
    for i in record["items"]:
        i["max_age_days"] = None
    record["gates"]["evidence-age"]["lifted"] = False


class Judge(unittest.TestCase):
    """The judge over a record whose deferred hardware scope is taken as delivered, so every gate can lift; the check
    cases cover the deferral itself."""

    def setUp(self):
        deferred = mock.patch.dict(rd.DEFERRED, clear=True)
        deferred.start()
        self.addCleanup(deferred.stop)

    def test_no_evidence_grades_every_applicable_item_missing_and_reads_not_ready(self):
        receipt = judged(BASE, CTX, {"revision": REV}, {})
        applicable = [i["id"] for i in BASE["items"] if i["applicability"] == "applicable"]
        self.assertEqual({receipt["items"][n]["grade"] for n in applicable}, {"MISSING"})
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertFalse(receipt["ready"])
        self.assertEqual(list(receipt["gates"]), list(BASE["gates"]))
        self.assertEqual(receipt["contradicted"], {})
        self.assertEqual(receipt["domains"]["dependencies"], [i["id"] for i in BASE["items"]
                                                              if i["domain"] == "dependencies"])

    def test_every_item_passing_with_gates_open_is_not_ready_and_names_them(self):
        receipt = judged(*passing())
        self.assertEqual({i["grade"] for i in receipt["items"].values()}, {"VERIFIED", "NOT APPLICABLE"})
        self.assertEqual(receipt["recommended_verdict"], "READY")
        self.assertFalse(receipt["ready"])
        self.assertIn("gamedays", receipt["gates"])
        self.assertTrue(all(i.get("reviewer_graded") for i in receipt["items"].values()
                            if i["source"] == "review" and i["grade"] == "VERIFIED"))

    def test_a_lifted_gate_whose_items_are_unresolved_is_contradicted(self):
        record, ctx, inputs, results = passing()
        record["gates"]["gamedays"]["lifted"] = True
        results["gd-GD-9"] = run_record("GD-9", verdict="DISPROVEN")
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["contradicted"]["gamedays"],
                         "gate gamedays is lifted while its items ['census-full-staging'] are unresolved")
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "FAILED")
        self.assertEqual(receipt["classes"]["census-full"]["staging"]["grade"], "FAILED")
        self.assertFalse(receipt["ready"])

    def test_a_package_no_script_judges_reads_unjudged_on_its_producers_met_and_never_verified(self):
        record, ctx, inputs, results = passing(stand_ins=False)
        receipt = judged(record, ctx, inputs, results)
        drill = receipt["items"]["paging-route-drill-staging"]
        self.assertEqual(results["gd-GD-14"]["record"]["verdict"], "MET")
        self.assertEqual(rd.check(record, ctx)["gamedays"]["GD-14"]["blocked"], [])
        self.assertEqual((drill["grade"], drill.get("unjudged"), drill["reason"]), (
            "UNVERIFIED", True, "GD-14 reads MET, unjudged: no script under scripts/ re-derives GD-14's result from "
                                "its run records, so the producer's verdict is not verified"))
        unjudged = {i["id"] for i in BASE["items"] if (i["source"] or "").startswith("gameday:")
                    and i["source"] != f"gameday:{rd.RERUN}"}
        self.assertEqual({n for n, i in receipt["items"].items() if i.get("unjudged")}, unjudged)
        self.assertEqual({receipt["items"][n]["grade"] for n in unjudged}, {"UNVERIFIED"})
        self.assertEqual({receipt["items"][i["id"]]["grade"] for i in BASE["items"]
                          if i["source"] == f"gameday:{rd.RERUN}"}, {"VERIFIED"})
        self.assertEqual(receipt["classes"]["census-full"]["staging"],
                         {"grade": "UNVERIFIED", "citations": ["gameday:GD-9"], "unjudged": ["census-full-staging"]})
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertFalse(receipt["ready"])
        # With every age null, as the committed record holds them, the run record's VERIFIED grade leaves
        # `grade_item` where no age is read, and reads unjudged there too.
        unaged(record)
        drill = judged(record, ctx, inputs, results)["items"]["paging-route-drill-staging"]
        self.assertEqual((drill["grade"], drill.get("unjudged")), ("UNVERIFIED", True))
        self.assertEqual(judged(*passing())["items"]["paging-route-drill-staging"]["grade"], "VERIFIED")

    def test_an_unjudged_run_record_ages_and_doubts_before_it_reads_unjudged(self):
        record, ctx, inputs, results = passing(stand_ins=False)
        results["gd-GD-9"] = run_record("GD-9", date="2026-09-01")
        results["gd-GD-14"] = run_record("GD-14", status="HALTED")
        receipt = judged(record, ctx, inputs, results)
        census, drill = receipt["items"]["census-full-staging"], receipt["items"]["paging-route-drill-staging"]
        self.assertEqual((census["grade"], "unjudged" in census), ("STALE", False))
        self.assertEqual((drill["grade"], "unjudged" in drill), ("UNVERIFIED", False))
        self.assertEqual(drill["reason"], "GD-14 reads MET, but the run reads HALTED, not COMPLETED")

    def test_a_package_named_a_judge_that_the_grader_dispatches_no_confirmation_for_still_reads_unjudged(self):
        record, ctx, inputs, results = passing(stand_ins=False)
        package(ctx["gamedays"], "GD-14")["judge"] = "gameday-judge"
        with mock.patch.dict(rd.GAMEDAY_JUDGES, {"GD-14": "gameday-judge"}):
            self.assertIn("GD-14", rd.check(record, ctx)["gamedays"])
            receipt = rd.judge(record, inputs, ctx, Fake(results), "a" * 64, "b" * 64)
        drill = receipt["items"]["paging-route-drill-staging"]
        self.assertEqual((drill["grade"], drill.get("unjudged")), ("UNVERIFIED", True))
        self.assertNotIn("rerun", receipt["evidence"]["gamedays"]["GD-14"])

    def test_a_game_day_record_reads_verified_only_through_its_packages_confirming_call(self):
        record, ctx, inputs, results = passing()
        refusal = rd.graded("MISSING", "the stand-in judge refuses the record")
        for confirms, expected in (((None, None), ("VERIFIED", "GD-14 reads MET")),
                                   ((None, "the stand-in judge read no evidence"),
                                    ("UNVERIFIED", "GD-14 reads MET, but the stand-in judge read no evidence")),
                                   ((refusal, None), ("MISSING", "the stand-in judge refuses the record"))):
            with self.subTest(confirms), stand_in_judges(ctx), mock.patch.dict(
                    rd.GAMEDAY_CONFIRMS, {"GD-14": lambda ev, identity, confirms=confirms: confirms}):
                drill = rd.judge(record, inputs, ctx, Fake(results), "a" * 64, "b" * 64)["items"][
                    "paging-route-drill-staging"]
                self.assertEqual((drill["grade"], drill["reason"], "unjudged" in drill), (*expected, False))
        self.assertEqual(set(rd.GAMEDAY_CONFIRMS), set(rd.GAMEDAY_JUDGES))

    def test_a_lifted_gamedays_gate_needs_a_judge_for_each_package_that_grades_an_applicable_item(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            package(ctx["gamedays"], "GD-9")["judge"] = None
            census = next(i for i in record["items"] if i["id"] == "census-full-staging")
            self.assertIsNone(census["floor"])
            receipt = judged(record, ctx, inputs, results)
            item = receipt["items"]["census-full-staging"]
            self.assertEqual((item["grade"], item.get("unjudged")), ("UNVERIFIED", True))
            self.assertEqual(receipt["contradicted"], {
                "gamedays": "gate gamedays is lifted while its items ['census-full-staging'] are unresolved"})
            self.assertFalse(receipt["ready"])
            # A package whose items are all approved not applicable has no run record graded, so it needs no judge.
            census["applicability"] = {"not_applicable": "the release changes no census path",
                                       "approver": "risk-authority"}
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "NOT APPLICABLE")
            self.assertEqual((receipt["contradicted"], receipt["recommended_verdict"], receipt["ready"]),
                             ({}, "READY", True))
        for text in (rd.STANDING["gamedays"], BASE["gates"]["gamedays"]["lifts_when"]):
            self.assertIn("each package that grades an applicable item has", text)

    def test_a_lifted_runbooks_gate_with_operator_procedures_ungraded_is_contradicted(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "operator-procedures"]
            receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["operator-procedures"]["grade"], "MISSING")
        self.assertEqual(receipt["contradicted"]["runbooks"],
                         "gate runbooks is lifted while its items ['operator-procedures'] are unresolved")
        self.assertFalse(receipt["ready"])

    def test_a_lifted_runbooks_gate_with_a_runbook_item_unresolved_is_contradicted(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            item(record, "runbook-coverage").update(kind="rehearsal", source=f"runbook:{SLUG}")
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "runbook-coverage"]
            inputs["runbooks"], results["rehearsal"] = {SLUG: "rehearsal"}, {"record_sha256": "d" * 64}
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["contradicted"], receipt["ready"]), ({}, True))
            receipt = judged(record, ctx, {**inputs, "runbooks": {}}, results)
        self.assertEqual(receipt["items"]["runbook-coverage"]["grade"], "MISSING")
        self.assertEqual(receipt["contradicted"], {
            "runbooks": "gate runbooks is lifted while its items ['runbook-coverage'] are unresolved"})
        self.assertFalse(receipt["ready"])

    def test_a_runbook_item_whose_paging_runbook_lacks_a_live_rung_grades_unverified(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            record["gates"]["runbooks"]["lifted"] = False
            index = json.loads(ctx["files"]["runbooks_sha256"])
            index["entries"][0]["rungs"] = ["tabletop"]
            with_index(record, ctx, *index["entries"])
            item(record, "runbook-coverage").update(kind="rehearsal", source=f"runbook:{SLUG}")
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "runbook-coverage"]
            inputs["runbooks"], results["rehearsal"] = {SLUG: "rehearsal"}, {"record_sha256": "d" * 64}
            graded = judged(record, ctx, inputs, results)["items"]["runbook-coverage"]
            self.assertEqual(graded["grade"], "UNVERIFIED")
            self.assertIn("without the isolated-live or game-day rung", graded["reason"])
            # The runbook's header states a mild effect over plain text, so the paging row alone holds the entry.
            self.assertIn("which paging alarm hold-device asks of it", graded["reason"])
            index["entries"][0]["rungs"] = ["tabletop", "isolated-live"]
            with_index(record, ctx, *index["entries"])
            self.assertEqual(judged(record, ctx, inputs, results)["items"]["runbook-coverage"]["grade"], "VERIFIED")

    def test_a_runbook_edited_after_verification_grades_its_item_stale(self):
        record, ctx, inputs, results = passing()
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            root = Path(temp)
            (root / RUNBOOK).parent.mkdir(parents=True)
            body = MILD_BODY
            (root / RUNBOOK).write_bytes(body)
            slug = SLUG
            (root / "docs/runbooks/failover/other.md").write_bytes(b"# Another procedure\n")
            other = entry("RB-other", file="docs/runbooks/failover/other.md")
            with_index(record, ctx, other, entry(**rehearsed(body)))
            ctx["root"] = root
            item = next(i for i in record["items"] if i["id"] == "runbook-coverage")
            item.update(kind="rehearsal", source=f"runbook:{slug}")
            # The inputs name each rehearsal record by its file, and the judge compares the digest of the bytes it
            # read with the one the index entry records. The entry's digest copied into the inputs names no file.
            unread = rd.Refusal(f"rehearsal record {'d' * 64!r} is unreadable")
            results.update({"rehearsal": {"record_sha256": "d" * 64}, "other": {"record_sha256": "e" * 64},
                            "d" * 64: unread})
            inputs["runbooks"] = {slug: "rehearsal"}
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "runbook-coverage"]
            verified = judged(record, ctx, inputs, results)["items"]["runbook-coverage"]
            self.assertEqual((verified["grade"], verified["identity"]),
                             ("VERIFIED", {"record_sha256": "d" * 64, "date": "2026-11-21"}))
            for runbooks, grade in (({slug: "other"}, "STALE"), ({}, "MISSING"), ({slug: "d" * 64}, "UNVERIFIED")):
                self.assertEqual(judged(record, ctx, {**inputs, "runbooks": runbooks}, results)["items"][
                    "runbook-coverage"]["grade"], grade, runbooks)
            copied = judged(record, ctx, {**inputs, "runbooks": {slug: "d" * 64}}, results)["items"]["runbook-coverage"]
            self.assertEqual(copied["reason"], f"refused: Refusal: {unread}")
            for runbooks in ({slug + "x": "rehearsal"}, {slug: ""}, {slug: 5}, {slug: None}):
                with self.assertRaises(rd.Refusal, msg=runbooks):
                    judged(record, ctx, {**inputs, "runbooks": runbooks}, results)
            gap = "the release path is unrehearsed"
            partial = {**rehearsed(body), "status": "VERIFIED WITH LIMITATIONS", "limitations": [gap]}
            limited_record, limited = copy.deepcopy(record), copy.deepcopy(ctx)
            with_index(limited_record, limited, entry(**partial))
            item = judged(limited_record, limited, inputs, results)["items"]["runbook-coverage"]
            self.assertEqual((item["grade"], item["reason"]),
                             ("UNVERIFIED", f"runbook {slug} is VERIFIED WITH LIMITATIONS: {gap}"))
            draft_record, draft = copy.deepcopy(record), copy.deepcopy(ctx)
            with_index(draft_record, draft, entry())
            self.assertEqual(judged(draft_record, draft, inputs, results)["items"]["runbook-coverage"]["grade"],
                             "UNVERIFIED")
            for runbooks in ({}, {slug: "d" * 64}):
                item = judged(draft_record, draft, {**inputs, "runbooks": runbooks}, results)["items"][
                    "runbook-coverage"]
                self.assertEqual((item["grade"], item["reason"]), ("UNVERIFIED", f"runbook {slug} is DRAFT"), runbooks)
            unaged(draft_record)
            self.assertEqual(judged(draft_record, draft, inputs, results)["items"]["runbook-coverage"]["grade"],
                             "UNVERIFIED")
            for today, grade in (("2026-12-21", "VERIFIED"), ("2026-12-22", "STALE"), ("2026-11-20", "UNVERIFIED")):
                self.assertEqual(judged(record, ctx, {**inputs, "date": today}, results)["items"]["runbook-coverage"][
                    "grade"], grade, today)
            # A runbook binds by its bytes: the entry's `verified_revision` names the commit the rehearsal ran
            # against, an earlier commit than any that holds the entry, and the judge compares it with no revision.
            earlier_record, earlier = copy.deepcopy(record), copy.deepcopy(ctx)
            with_index(earlier_record, earlier, other, entry(**{**rehearsed(body), "verified_revision": "d" * 40}))
            self.assertEqual(judged(earlier_record, earlier, inputs, results)["items"]["runbook-coverage"]["grade"],
                             "VERIFIED")
            (root / RUNBOOK).write_bytes(body + b"An edited step.\n")
            for runbooks in (inputs["runbooks"], {slug: "d" * 64}):
                self.assertEqual(judged(record, ctx, {**inputs, "runbooks": runbooks}, results)["items"][
                    "runbook-coverage"]["grade"], "STALE", runbooks)

    def test_a_record_of_another_catalog_entry_or_revision_grades_stale(self):
        record, ctx, inputs, results = passing()
        next(g for g in inputs["gamedays"] if g["id"] == "GD-9")["catalog_sha256"] = "0" * 64
        results["gd-GD-10"] = run_record("GD-10", revision="d" * 40)
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "STALE")
        self.assertEqual(receipt["items"]["attach-slots-exhausted-staging"]["grade"], "STALE")

    def test_a_failed_injection_with_a_green_service_grades_missing(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-2"] = run_record("GD-2", verdict="HELD", status="FAILED_TO_INJECT")
        results["fis"]["episode"]["status"] = "FAILED_TO_INJECT"
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["host-loss-multi-shard-staging"]["grade"], "MISSING")
        self.assertEqual(receipt["items"]["fis-pause"]["grade"], "MISSING")
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")

    def test_a_tabletop_result_offered_for_a_staging_item_is_refused(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-11"] = run_record("GD-11", verdict="PARTIAL",
                                         objectives={"unknown-write-tabletop": "MET", "census-full-staging": "MET"})
        inputs["gamedays"] = [g for g in inputs["gamedays"] if g["id"] != "GD-9"]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "MISSING")
        self.assertEqual(receipt["items"]["unknown-write-tabletop"]["grade"], "VERIFIED")
        self.assertTrue(receipt["evidence"]["gamedays"]["GD-11"]["refused"][0].startswith(
            "objective census-full-staging names an item GD-11 does not grade"))

    def test_a_partial_rehearsal_grades_each_objective_on_its_own_result(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL",
                                         objectives={"deploy-restart-staging": "MET", "wave-halt": "NOT_MET"})
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["deploy-restart-staging"]["grade"], "VERIFIED")
        self.assertEqual(receipt["items"]["wave-halt"]["grade"], "FAILED")

    def exception(self, item, **changes):
        value = {"item": item, "reason": "accepted for one wave", "risk_owner": "service-owner",
                 "approver": "risk-authority", "expiry": "2026-12-31", "compensating_control": "manual watch"}
        value.update(changes)
        return value

    def test_a_floor_item_admits_no_exception(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL",
                                         objectives={"deploy-restart-staging": "MET", "wave-halt": "NOT_MET"})
        inputs["exceptions"] = [self.exception("wave-halt")]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertEqual(receipt["reasons"],
                         ["floor items ['wave-halt', 'deploy-restart-staging-safety'] are unresolved"])
        self.assertEqual(receipt["exceptions"][0]["state"], "rejected: the item is a floor, which no exception covers")

    def test_an_exception_covers_an_item_of_no_floor(self):
        record, ctx, inputs, results = passing()
        record["gates"]["end-contract"]["lifted"] = False
        results["acc"] = acceptance_receipt(verdict="fail")
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL", objectives={
            "deploy-restart-staging": "MET", "deploy-restart-staging-safety": "MET", "wave-halt": "NOT_MET"})
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "safety-alarm-routing-production"]
        floors = {"activation": "end-contract", "safety": "host-loss-safety", "retention": "host-loss-retention",
                  "wave-halt": "wave-halt", "safety-alarms": "safety-alarm-routing-production"}
        self.assertEqual({item(record, name)["floor"]: name for name in floors.values()}, floors)
        self.assertEqual(list(floors), list(record["floors"]))
        inputs["exceptions"] = [self.exception(name) for name in floors.values()]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual({name: receipt["items"][name]["grade"] for name in floors.values()}, {
            "end-contract": "MISSING", "host-loss-safety": "FAILED", "host-loss-retention": "FAILED",
            "wave-halt": "FAILED", "safety-alarm-routing-production": "MISSING"})
        self.assertEqual([e["state"] for e in receipt["exceptions"]],
                         ["rejected: the item is a floor, which no exception covers"] * len(floors))
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        for name in floors.values():
            self.assertIn(f"'{name}'", receipt["reasons"][0])

    def test_an_incomplete_exception_counts_as_none_and_a_complete_one_reads_ready_with_exceptions(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        inputs["exceptions"] = [self.exception("support-model", expiry=None)]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["support-model"]["grade"], "MISSING")
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertEqual(receipt["reasons"],
                         ["items ['support-model'] are unresolved and no accepted exception covers them"])
        self.assertTrue(receipt["exceptions"][0]["state"].startswith("rejected: incomplete"))
        absent = {k: v for k, v in self.exception("support-model").items() if k != "expiry"}
        listed = judged(record, ctx, {**inputs, "exceptions": [absent]}, results)["exceptions"][0]
        self.assertEqual((set(listed), listed["state"]),
                         (set(absent) | {"state"}, "rejected: incomplete, it lacks ['expiry']"))
        inputs["exceptions"] = [self.exception("support-model")]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["recommended_verdict"], "READY WITH EXPLICIT EXCEPTIONS")
        self.assertFalse(receipt["ready"])
        inputs["exceptions"] = [self.exception("support-model", expiry="2026-11-01")]
        self.assertEqual(judged(record, ctx, inputs, results)["recommended_verdict"], "NOT READY")

    def test_lane_receipts_of_another_revision_grade_stale(self):
        record, ctx, inputs, results = passing()
        results["lane"] = {"obligations": [], "refusals": [], "revision": "d" * 40, "receipt_sha256": "3" * 64,
                           "judge_sha256": None}
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual({receipt["items"][i]["grade"] for i in ("route-monotonic", "deposition-withdraws")}, {"STALE"})
        self.assertEqual(receipt["items"]["route-monotonic"]["identity"], {
            "job": "workspace", "module": None, "receipt_sha256": "3" * 64, "judge_sha256": None})
        self.assertEqual(receipt["evidence"]["lanes"]['["workspace", null]']["receipt_sha256"], "3" * 64)

    def test_an_unaccepted_acceptance_receipt_reads_its_verdict_and_keeps_the_acceptance_gate_open(self):
        record, ctx, inputs, results = passing()
        results["acc"] = acceptance_receipt(verdict="fail", accepted=False)
        record["gates"]["acceptance"]["lifted"] = False
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["host-loss-safety"]["grade"], "FAILED")
        self.assertEqual(receipt["classes"]["host-loss"]["simulation"]["grade"], "FAILED")
        self.assertIn("acceptance", receipt["gates"])
        stale = acceptance_receipt(revision="d" * 40)
        aged = judged(record, ctx, {**inputs, "acceptance": "stale"}, {**results, "stale": stale})
        self.assertEqual((aged["items"]["host-loss-safety"]["grade"], aged["items"]["host-loss-safety"]["identity"]),
                         ("STALE", stale["identity"]))

    def test_a_null_launch_authority_reads_not_ready_and_names_the_authority_gate(self):
        record, ctx, inputs, results = passing()
        record["authority"]["launch"] = None
        record["gates"]["authority"]["lifted"] = False
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertIn("the authority gate is open: role launch is null", receipt["reasons"])
        self.assertIn("authority", receipt["gates"])
        record["authority"].update(launch="launch-authority", risk=None)
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual((receipt["recommended_verdict"], receipt["reasons"]),
                         ("NOT READY", ["the authority gate is open: role risk is null"]))

    def test_evidence_older_than_its_age_grades_stale(self):
        record, ctx, inputs, results = passing()
        receipt = judged(record, ctx, {**inputs, "date": "2027-06-01"}, results)
        self.assertEqual(receipt["items"]["support-model"]["grade"], "STALE")
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "STALE")
        aged = receipt["items"]["support-model"]
        self.assertEqual((aged["reviewer_graded"], aged["identity"]["reviewer"]), (True, "reviewer-a"))
        self.assertEqual(aged["reason"], "the evidence of 2026-11-20 is older than 30 days")
        self.assertIsNone(receipt["valid_until"])

    def test_with_every_age_null_dated_evidence_binds_by_revision_and_digest_alone(self):
        record, ctx, inputs, results = passing()
        unaged(record)
        for today in ("2026-11-21", "2036-01-01", "2026-01-01", None):
            receipt = judged(record, ctx, {**inputs, "date": today}, results)
            self.assertEqual({i["grade"] for i in receipt["items"].values()}, {"VERIFIED", "NOT APPLICABLE"}, today)
            self.assertIsNone(receipt["valid_until"], today)
            self.assertEqual(receipt["recommended_verdict"], "READY")
            self.assertIn("evidence-age", receipt["gates"])

    def test_the_receipt_names_every_input_and_reads_as_a_recommendation(self):
        record, ctx, inputs, results = passing()
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual((receipt["record_sha256"], receipt["inputs_sha256"]), ("a" * 64, "b" * 64))
        self.assertEqual((receipt["judge_sha256"], receipt["pins"]), (rd.JUDGE_SHA256, record["pins"]))
        self.assertEqual((receipt["envelope"], receipt["revision"], receipt["date"]),
                         ({"version": 1, "section": "readiness"}, REV, "2026-11-21"))
        owning = ("acceptance.py", "verify-receipts.py", "hit-gate.py", "hardware-lane.py", "recovery-packages.py",
                  "measurement-frame.py", "sizing-worksheet.py", "reproduce-test.py", "select-tests.py")
        self.assertEqual(receipt["owning_judges_sha256"],
                         {**{name: sha((ROOT / "scripts" / name).read_bytes()) for name in owning},
                          "gameday-judge": None})

        def scripts_of(module, seen):
            """The repository scripts `module` holds as loaded modules, followed through each of them."""
            for value in vars(module).values():
                file = getattr(value, "__file__", None) if isinstance(value, types.ModuleType) else None
                if file and Path(file).parent == ROOT / "scripts" and Path(file).name not in seen:
                    seen.add(Path(file).name)
                    scripts_of(value, seen)
            return seen

        # The receipt names scripts loaded in-process by the acceptance judge and the hardware lane.
        loaded = scripts_of(rd, set()) | scripts_of(gate.lane_module(), set())
        self.assertLessEqual({"sizing-worksheet.py", "reproduce-test.py", "select-tests.py"}, loaded)
        self.assertLessEqual(loaded, set(receipt["owning_judges_sha256"]))
        self.assertEqual(receipt["items"]["support-model"]["identity"],
                         {"reviewer": "reviewer-a", "date": "2026-11-20", "artifact_sha256": "7" * 64,
                          "revision": REV})
        self.assertEqual(receipt["owning_judges_sha256"]["hardware-lane.py"], hashlib.sha256(
            (ROOT / "scripts/hardware-lane.py").read_bytes()).hexdigest())
        evidence = receipt["evidence"]
        self.assertEqual(evidence["hit_gate"], {"campaign_sha256": "5" * 64, "receipt_sha256": "a" * 64})
        self.assertEqual(evidence["gamedays"]["GD-1"]["identity"]["record_sha256"], "8" * 64)
        self.assertEqual(evidence["lanes"], {'["workspace", null]': {"receipt_sha256": "3" * 64,
                                                                     "judge_sha256": "4" * 64, "revision": REV}})
        self.assertEqual(evidence["fis"]["fis-pause"], {"episode_sha256": "6" * 64, "lane_sha256": "f" * 64})
        self.assertEqual(evidence["acceptance"], {"inputs_sha256": "1" * 64, "receipt_sha256": "2" * 64,
                                                  "accepted": True, "evidence": {"lanes": {"lane": "3" * 64}}})
        self.assertEqual(receipt["exception_register_sha256"], mf.canonical([]))
        self.assertIn("a named human authorizes each wave", receipt["authorization"])

    def test_a_refused_input_names_the_digest_of_the_bytes_it_refused(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            judges = rd.Judges(LIVE, gate.lane_module())
            paths, digests = [], []
            for name, data in (("a.json", b"[]"), ("b.json", b"null")):
                path = Path(temp) / name
                path.write_bytes(data)
                paths.append(str(path))
                digests.append(hashlib.sha256(data).hexdigest())
            record, ctx, inputs, results = passing()
            receipts = []
            for path in (*paths, str(Path(temp) / "absent.json")):
                inputs["gamedays"][8]["record"] = path
                with stand_in_judges(ctx):
                    receipts.append(rd.judge(record, inputs, ctx, judges, "a" * 64, "b" * 64))
            grades = [r["items"]["census-full-staging"]["grade"] for r in receipts]
            self.assertEqual(grades, ["UNVERIFIED"] * 3)
            reads = [r["evidence"]["gamedays"]["GD-9"]["identity"]["read"] for r in receipts]
            self.assertEqual(reads, [{paths[0]: digests[0]}, {paths[1]: digests[1]}, {}])
            self.assertEqual(receipts[0]["items"]["census-full-staging"]["identity"], {"read": {paths[0]: digests[0]}})

    def test_a_paging_runbook_rehearsed_at_the_tabletop_alone_never_reads_ready(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            index = json.loads(ctx["files"]["runbooks_sha256"])
            index["entries"][0]["rungs"] = ["tabletop"]
            with_index(record, ctx, *index["entries"])
            with self.assertRaises(rd.Refusal) as caught:
                judged(record, ctx, inputs, results)
        self.assertIn(f"gate runbooks is lifted while runbook {SLUG} reads VERIFIED without the isolated-live or "
                      "game-day rung, which paging alarm hold-device asks of it", str(caught.exception))

    def test_all_gates_lifted_and_every_item_passing_reads_ready(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["ready"], receipt["gates"],
                              receipt["contradicted"]), ("READY", True, {}, {}))
            self.assertEqual(receipt["domains"], {d: [] for d in rd.DOMAINS})
            record["gates"]["budgets"]["lifted"] = False
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["ready"], list(receipt["gates"])), (False, ["budgets"]))
            record["gates"]["budgets"]["lifted"] = True
            results["gd-GD-9"] = run_record("GD-9", verdict="DISPROVEN")
            receipt = judged(record, ctx, inputs, results)
            self.assertIn("gamedays", receipt["contradicted"])
            self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "FAILED")

    def test_each_evidence_verdict_maps_to_its_grade(self):
        def gd(name, **changes):
            def edit(record, ctx, inputs, results):
                results[f"gd-{name}"] = run_record(name, **changes)
            return edit

        def at(key, path, value):
            def edit(record, ctx, inputs, results):
                target = results[key]
                for part in path[:-1]:
                    target = target[part]
                target[path[-1]] = value
            return edit

        def review(grade):
            def edit(record, ctx, inputs, results):
                next(r for r in inputs["reviews"] if r["item"] == "support-model")["grade"] = grade
            return edit

        def unapproved(record, ctx, inputs, results):
            waived = next(i for i in record["items"] if i["id"] == "rollback-refusal-retention")
            waived["applicability"]["approver"] = None
            record["gates"]["authority"]["lifted"] = False

        def edits(*each):
            def edit(*args):
                for one in each:
                    one(*args)
            return edit

        def hit(**fields):
            return at("hit", ("receipt",), {"candidate": REV, "cells": {}, "pacing": {"verdict": "pass"}, **fields})

        handoff = {"verdict": "handoff", "handoff": {"obligation": "#123", "reason": "preservation is unqualified"}}
        episode_at = functools.partial(at, "fis")
        gd12 = {"deploy-restart-staging": "INVALID", "wave-halt": "MET"}
        safety = ("receipt", "classes", "host-loss", "columns", "safety", "structural", "kinds")

        def uncited(record, ctx, inputs, results):
            target = results["acc"]
            for part in safety:
                target = target[part]
            target.pop("simulation")

        rows = [(gd("GD-9", verdict="INVALID"), "census-full-staging", "MISSING"),
                (gd("GD-9", verdict="INCONCLUSIVE"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", status="HALTED"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-12", verdict="PARTIAL", objectives={}), "wave-halt", "UNVERIFIED"),
                (gd("GD-11", verdict="NOT_MET"), "unknown-write-tabletop", "FAILED"),
                (at("hit", ("receipt", "verdict"), "handoff"), "hit-latency", "FAILED"),
                (at("hit", ("receipt", "verdict"), "inconclusive"), "hit-latency", "UNVERIFIED"),
                (at("hit", ("receipt", "candidate"), "d" * 40), "hit-latency", "STALE"),
                (at("fis", ("reasons",), ["role owner has 0 receipts"]), "fis-pause", "UNVERIFIED"),
                (at("fis", ("revision",), "d" * 40), "fis-pause", "STALE"),
                (at("fis", ("episode", "verdict"), "DISPROVEN"), "fis-pause", "FAILED"),
                (at("fis", ("episode", "status"), "NOT_STARTED"), "fis-pause", "UNVERIFIED"),
                (at("acc", ("receipt", "classes", "host-loss", "columns", "safety", "structural", "reasons"),
                    ["preservation is unqualified"]), "host-loss-safety", "UNVERIFIED"),
                (review("FAILED"), "support-model", "FAILED"),
                (review("UNVERIFIED"), "support-model", "UNVERIFIED"),
                (unapproved, "rollback-refusal-retention", "MISSING"),
                (gd("GD-9", verdict="INVALID", status="HALTED"), "census-full-staging", "MISSING"),
                (gd("GD-9", status="FAILED_TO_INJECT", revision="d" * 40), "census-full-staging", "STALE"),
                (gd("GD-9", revision=None), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", catalog_sha256="0" * 64), "census-full-staging", "STALE"),
                (gd("GD-9", package_sha256="0" * 64), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", mode="rehearsal"), "census-full-staging", "MISSING"),
                (gd("GD-12", objectives={"wave-halt": "NOT_MET"}), "wave-halt", "FAILED"),
                (gd("GD-12", objectives={"wave-halt": "NOT_MET"}), "deploy-restart-staging", "VERIFIED"),
                (gd("GD-12", objectives={"wave-halt": "MET"}), "wave-halt", "VERIFIED"),
                (gd("GD-12", objectives={"wave-halt": "maybe"}), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", verdict="PARTIAL", objectives=gd12), "deploy-restart-staging", "MISSING"),
                (gd("GD-12", verdict="PARTIAL", objectives=gd12), "wave-halt", "VERIFIED"),
                (gd("GD-11", executor="Operator-A ", author="operator-a"), "unknown-write-tabletop", "UNVERIFIED"),
                (gd("GD-11", executor=None), "unknown-write-tabletop", "UNVERIFIED"),
                (edits(episode_at(("revision",), "d" * 40), episode_at(("reasons",), [
                    "role owner ran at revision d, not c"])), "fis-pause", "STALE"),
                (episode_at(("drift",), ["the episode ran 'aws:ebs:volume-io-latency'"]), "fis-pause", "STALE"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "verdict"), "INVALID")),
                 "fis-pause", "MISSING"),
                (edits(episode_at(("episode", "verdict"), "DISPROVEN"), episode_at(("reasons",), [
                    "role owner is uncredited"])), "fis-pause", "FAILED"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "abort"), "stopped")),
                 "fis-pause", "VERIFIED"),
                (episode_at(("episode", "status"), "HALTED"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "release_proof"), False), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "quarantine"), "marker stays"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "hardware_manifest"), {"sha256": "0" * 64}), "fis-pause", "UNVERIFIED"),
                (hit(**handoff), "hit-latency", "UNVERIFIED"),
                (hit(**handoff), "suffix-damage", "FAILED"),
                (hit(**{**handoff, "pacing": {"verdict": "handoff"}}), "hit-latency", "FAILED"),
                (hit(**{**handoff, "cells": {"request-weighted/idle/0": {"verdict": "fail"}}}), "hit-latency",
                 "FAILED"),
                (hit(**{**handoff, "cells": {"request-weighted/publish/50": {"verdict": "fail"}}}), "hit-latency",
                 "UNVERIFIED"),
                (hit(**{**handoff, "candidate": "d" * 40}), "suffix-damage", "VERIFIED"),
                (gd("GD-9", verdict="DISPROVEN", status="HALTED"), "census-full-staging", "FAILED"),
                (gd("GD-12", status="HALTED", objectives={"wave-halt": "NOT_MET"}), "wave-halt", "FAILED"),
                (gd("GD-12", status="HALTED", objectives={"wave-halt": "NOT_MET"}), "deploy-restart-staging",
                 "UNVERIFIED"),
                (gd("GD-11", verdict="NOT_MET", executor="operator-a"), "unknown-write-tabletop", "FAILED"),
                (gd("GD-11", author=None), "unknown-write-tabletop", "UNVERIFIED"),
                (gd("GD-12", objectives={"wave-halt": None}), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", objectives=["wave-halt"]), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", objectives={"deploy-restart-staging": "MET"}), "wave-halt", "VERIFIED"),
                (gd("GD-9", id="GD-10"), "census-full-staging", "MISSING"),
                (episode_at(("episode", "lane_receipt_sha256"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "lane_receipt_sha256"), "0" * 64), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "profile_sha256"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "fis_profiles_sha256"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "custody_unknown"), "the lane was killed"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "fault_end_unconfirmed"), True), "fis-pause", "UNVERIFIED"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "abort"), "issued")),
                 "fis-pause", "UNVERIFIED"),
                (edits(episode_at(("episode", "status"), "FAILED_TO_INJECT"), episode_at(("revision",), "d" * 40)),
                 "fis-pause", "STALE"),
                (edits(episode_at(("episode", "verdict"), "DISPROVEN"), episode_at(("drift",), ["moved"])),
                 "fis-pause", "STALE"),
                (edits(episode_at(("episode", "status"), "HALTED"), episode_at(("episode", "verdict"), "DISPROVEN")),
                 "fis-pause", "FAILED"),
                (hit(candidate=None), "hit-latency", "UNVERIFIED"),
                (hit(candidate=None, **handoff), "suffix-damage", "VERIFIED"),
                (at("hit", ("receipt", "verdict"), "inconclusive"), "real-path", "UNVERIFIED"),
                (at("hit", ("receipt", "verdict"), "fail"), "real-path", "FAILED"),
                (gd("GD-9", verdict="MET"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", verdict="PASSED"), "census-full-staging", "UNVERIFIED"),
                (gd("GD-9", verdict="MET", objectives={"census-full-staging": "MET"}), "census-full-staging",
                 "UNVERIFIED"),
                (gd("GD-9", verdict="PARTIAL", objectives={"census-full-staging": "MET"}), "census-full-staging",
                 "UNVERIFIED"),
                (gd("GD-12", verdict="HELD"), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", verdict="PARTIAL"), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", verdict="NOT_MET", objectives={"wave-halt": "MET"}), "wave-halt", "FAILED"),
                (gd("GD-12", verdict="INCONCLUSIVE", objectives={"wave-halt": "MET"}), "wave-halt", "UNVERIFIED"),
                (gd("GD-12", status="FAILED_TO_INJECT"), "wave-halt", "MISSING"),
                (gd("GD-11", status="FAILED_TO_INJECT"), "unknown-write-tabletop", "MISSING"),
                (gd("GD-9", verdict="DISPROVEN", revision="d" * 40), "census-full-staging", "STALE"),
                (gd("GD-11", verdict="NOT_MET", revision="d" * 40), "unknown-write-tabletop", "STALE"),
                (gd("GD-9", verdict="DISPROVEN", catalog_sha256="0" * 64), "census-full-staging", "STALE"),
                (gd("GD-9", revision="not-a-commit"), "census-full-staging", "UNVERIFIED"),
                (episode_at(("episode", "hardware_manifest"), None), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "verdict"), "PASSED"), "fis-pause", "UNVERIFIED"),
                (episode_at(("episode", "verdict"), "MET"), "fis-pause", "UNVERIFIED"),
                (uncited, "host-loss-safety", "MISSING"),
                (at("acc", (*safety, "simulation"), {}), "host-loss-safety", "MISSING"),
                (at("acc", (*safety, "simulation", "verdict"), "inconclusive"), "host-loss-safety", "UNVERIFIED"),
                (at("acc", (*safety, "simulation", "verdict"), "credited"), "host-loss-safety", "UNVERIFIED"),
                (at("hit", ("receipt",), {"candidate": REV, "cells": {}, "verdict": "pass"}), "hit-latency",
                 "VERIFIED"),
                (hit(verdict="fail", handoff=handoff["handoff"]), "hit-latency", "FAILED"),
                (hit(verdict="credited"), "hit-latency", "UNVERIFIED"),
                (hit(**handoff), "end-contract", "VERIFIED"),
                (hit(**handoff), "store-qualification", "VERIFIED"),
                (review("STALE"), "support-model", "STALE"),
                (review("MISSING"), "support-model", "MISSING"),
                (at("lane", ("refusals",), [{"record": None, "code": "stale-evidence", "reason": "a step is unbound"}]),
                 "route-monotonic", "UNVERIFIED")]
        for ages in (30, None):
            for number, (edit, item, grade) in enumerate(rows):
                record, ctx, inputs, results = passing()
                if ages is None:
                    unaged(record)
                edit(record, ctx, inputs, results)
                self.assertEqual(judged(record, ctx, inputs, results)["items"][item]["grade"], grade,
                                 (ages, number, item))

    def test_each_grade_states_the_reason_its_evidence_gives(self):
        def reason(name, **changes):
            record, ctx, inputs, results = passing()
            for key, value in changes.items():
                target = results[key]
                for part in value[0][:-1]:
                    target = target[part]
                target[value[0][-1]] = value[1]
            return judged(record, ctx, inputs, results)["items"][name]["reason"]

        handoff = {"obligation": "#123", "reason": "preservation is unqualified"}
        rows = [("census-full-staging", {"gd-GD-9": (("record", "mode"), "rehearsal")},
                 "a rehearsal record of GD-9 offered for the causal package GD-9 is refused"),
                ("census-full-staging", {"gd-GD-9": (("record", "id"), "GD-10")},
                 "a causal record of GD-10 offered for the causal package GD-9 is refused"),
                ("wave-halt", {"gd-GD-12": (("record", "objectives"), {"wave-halt": "NOT_MET"})},
                 "GD-12 reads MET and its objective for wave-halt reads NOT_MET"),
                ("fis-pause", {"fis": (("episode",), {**episode()["episode"], "verdict": "DISPROVEN",
                                                    "first_failure": "a takeover command was issued"})},
                 "the episode reads DISPROVEN: a takeover command was issued"),
                ("hit-latency", {"hit": (("receipt",), {"verdict": "fail", "candidate": REV, "cells": {},
                                                       "reasons": ["the scan phase missed its bound"],
                                                       "pacing": {"verdict": "fail", "reason": "pacing fell short"}})},
                 "the hit gate reads fail: the scan phase missed its bound; pacing fell short"),
                ("hit-latency", {"hit": (("receipt",), {"verdict": "handoff", "candidate": REV, "cells": {},
                                                       "pacing": {"verdict": "pass"}, "handoff": handoff})},
                 "the hit gate reads inconclusive: preservation #123 hands off: preservation is unqualified"),
                ("hit-latency", {}, "the hit gate reads pass"),
                ("real-path", {"hit": (("receipt", "verdict"), "fail")},
                 "gate real-path is lifted, and the hit gate it qualifies reads FAILED: the hit gate reads fail"),
                ("route-monotonic", {}, "credited"),
                ("route-monotonic", {"lane": (("refusals",), [{"record": None, "code": "stale-evidence",
                                                                "reason": "a step is unbound"}])},
                 "stale-evidence: a step is unbound")]
        for name, changes, expected in rows:
            self.assertEqual(reason(name, **changes), expected, (name, changes))
        record, ctx, inputs, results = passing()
        inputs["lanes"] = []
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["route-monotonic"]["reason"],
                         "no lane evidence for job workspace")

    def test_a_refused_run_record_grades_unverified_and_the_receipt_is_written(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-9"] = rd.Refusal("the game-day run record is no object")
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "UNVERIFIED")
        self.assertTrue(receipt["evidence"]["gamedays"]["GD-9"]["identity"]["refused"].startswith("refused"))

    def test_a_grade_read_from_a_run_record_carries_the_run_record_mark(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-2"] = run_record("GD-2", verdict="DISPROVEN")
        results["gd-GD-11"] = rd.Refusal("the game-day run record is no object")
        inputs["gamedays"] = [g for g in inputs["gamedays"] if g["id"] != "GD-12"]
        items = judged(record, ctx, {**inputs, "date": "2027-06-01"}, results)["items"]
        read = {i["id"] for i in record["items"] if (i["source"] or "").startswith("gameday:")
                and i["source"] not in ("gameday:GD-11", "gameday:GD-12")}
        self.assertEqual({name for name, i in items.items() if "run_record_graded" in i}, read)
        # A failed run and an aged one keep the mark; a record its judge refused and an absent one were never read.
        self.assertEqual([(items[name]["grade"], items[name].get("run_record_graded")) for name in (
            "host-loss-multi-shard-staging", "census-full-staging", "unknown-write-tabletop", "wave-halt")],
            [("FAILED", True), ("STALE", True), ("UNVERIFIED", None), ("MISSING", None)])
        # A record of another package is parsed, and its id and mode are read, before it is refused.
        record, ctx, inputs, results = passing()
        results["gd-GD-9"] = run_record("GD-11")
        offered = judged(record, ctx, inputs, results)["items"]["census-full-staging"]
        self.assertEqual((offered["grade"], offered.get("run_record_graded")), ("MISSING", True))

    def test_a_tabletop_record_offered_under_a_causal_package_is_refused(self):
        record, ctx, inputs, results = passing()
        results["gd-GD-9"] = run_record("GD-11")
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["census-full-staging"]["grade"], "MISSING")

    def test_a_reviewer_cannot_grade_not_applicable(self):
        record, ctx, inputs, results = passing()
        next(r for r in inputs["reviews"] if r["item"] == "support-model")["grade"] = "NOT APPLICABLE"
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, inputs, results)

    def test_a_reviewer_entry_of_another_revision_grades_stale(self):
        record, ctx, inputs, results = passing()
        other, named = "d" * 40, ("support-model", "safety-alarm-routing-production", "vendor-escalation")
        for review in inputs["reviews"]:
            if review["item"] in named:
                review["revision"] = other
            if review["item"] == "vendor-escalation":
                review["grade"] = "FAILED"
        receipt = judged(record, ctx, inputs, results)
        # The binding decides before the reviewer's grade, whatever invalidators the item lists.
        for name in named:
            item = receipt["items"][name]
            self.assertEqual((item["grade"], item["reason"], item["reviewer_graded"]),
                             ("STALE", f"the evidence names revision {other}, not {REV}", True), name)
            self.assertEqual(item["identity"], {"reviewer": "reviewer-a", "date": "2026-11-20",
                                                "artifact_sha256": "7" * 64, "revision": other}, name)
        self.assertEqual(receipt["items"]["security-review"]["grade"], "VERIFIED")
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        self.assertIn("floor items ['safety-alarm-routing-production'] are unresolved", receipt["reasons"][0])

    def test_dated_evidence_ages_at_its_limit_and_undated_or_future_evidence_is_unverified(self):
        record, ctx, inputs, results = passing()
        reasons = {"2026-12-21": "the evidence of 2026-11-20 is older than 30 days",
                   "2026-11-19": "the evidence is dated 2026-11-20, after the judging day 2026-11-19"}
        for today, grade in (("2026-12-20", "VERIFIED"), ("2026-12-21", "STALE"), ("2026-11-19", "UNVERIFIED")):
            receipt = judged(record, ctx, {**inputs, "date": today}, results)
            self.assertEqual(receipt["items"]["census-full-staging"]["grade"], grade, today)
            if today in reasons:
                self.assertEqual(receipt["items"]["census-full-staging"]["reason"], reasons[today])
                self.assertIsNone(receipt["valid_until"])
        results["gd-GD-9"]["identity"]["date"] = None
        undated = judged(record, ctx, inputs, results)["items"]["census-full-staging"]
        self.assertEqual((undated["grade"], undated["reason"]),
                         ("UNVERIFIED", "the inputs or the evidence name no date to age it by"))
        self.assertEqual(judged(record, ctx, {k: v for k, v in inputs.items() if k != "date"}, results)["items"][
            "support-model"]["grade"], "UNVERIFIED")
        self.assertEqual(judged(*passing())["valid_until"], "2026-12-20")

    def test_the_exception_register_rejects_each_flaw(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        for changes, state in (({"note": "x"}, "rejected: it holds keys ['note']"),
                               ({"item": "no-item"}, "rejected: it names no item"),
                               ({"item": "oncall-coverage"}, "rejected: the item is resolved"),
                               ({"approver": "service-owner"}, "rejected: its approver is not the risk authority"),
                               ({"approver": "someone"}, "rejected: its approver is not the risk authority"),
                               ({"approver": "Risk-Authority"}, "rejected: its approver is not the risk authority"),
                               ({"approver": " risk-authority "}, "rejected: its approver is not the risk authority"),
                               ({"expiry": "2026-11-21"}, "accepted")):
            inputs["exceptions"] = [{**self.exception("support-model"), **changes}]
            self.assertTrue(judged(record, ctx, inputs, results)["exceptions"][0]["state"].startswith(state), state)
        inputs["exceptions"] = [self.exception("support-model")]
        receipt = judged(record, ctx, {k: v for k, v in inputs.items() if k != "date"}, results)
        self.assertEqual(receipt["exceptions"][0]["state"], "rejected: the inputs name no date to check its expiry by")

    def test_objectives_off_their_shape_grade_unverified_and_list_no_refusal(self):
        record, ctx, inputs, results = passing()
        for objectives in (5, "abc", ["wave-halt"]):
            results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL", objectives=objectives)
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["items"]["wave-halt"]["grade"], "UNVERIFIED")
            self.assertEqual(receipt["evidence"]["gamedays"]["GD-12"]["refused"], [])

    def test_a_lifted_monitors_gate_with_unresolved_items_is_contradicted(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            for removed in ("alarm-basis", "safety-alarm-routing-production"):
                record, ctx, inputs, results = all_lifted(Path(temp))
                inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != removed]
                receipt = judged(record, ctx, inputs, results)
                self.assertEqual(receipt["contradicted"], {"monitors": f"gate monitors is lifted while its items "
                                                                       f"['{removed}'] are unresolved"})
                self.assertFalse(receipt["ready"])

    def test_a_lifted_acceptance_gate_needs_an_accepted_receipt(self):
        record, ctx, inputs, results = passing()
        self.assertNotIn("acceptance", judged(record, ctx, inputs, results)["contradicted"])
        results["acc"] = acceptance_receipt(accepted=False)
        receipt = judged(record, ctx, inputs, results)
        self.assertIn("acceptance", receipt["contradicted"])
        self.assertEqual(receipt["items"]["host-loss-safety"]["grade"], "VERIFIED")
        results["acc"] = acceptance_receipt(revision="d" * 40)
        receipt = judged(record, ctx, inputs, results)
        self.assertIn("acceptance", receipt["contradicted"])
        self.assertEqual(receipt["classes"]["host-loss"]["simulation"]["grade"], "STALE")
        receipt = judged(record, ctx, {k: v for k, v in inputs.items() if k != "acceptance"}, results)
        self.assertEqual(receipt["contradicted"], {
            "acceptance": "gate acceptance is lifted while no acceptance receipt bound to the revision is accepted"})

    def test_class_cells_read_their_own_items_and_the_acceptance_binding(self):
        record, ctx, inputs, results = passing()
        results["acc"] = acceptance_receipt(revision="d" * 40)
        results["gd-GD-12"] = run_record("GD-12", verdict="PARTIAL",
                                         objectives={"deploy-restart-staging": "MET", "wave-halt": "NOT_MET",
                                                     "deploy-restart-staging-safety": "MET"})
        cells = judged(record, ctx, inputs, results)["classes"]
        self.assertEqual(cells["host-loss"]["simulation"]["grade"], "STALE")
        self.assertEqual(cells["deploy-restart"]["staging"]["grade"], "VERIFIED")
        self.assertEqual(cells["power-loss"]["staging"], {
            "grade": "EXCLUDED", "reason": record["classes"]["power-loss"]["excluded"]["staging"]["reason"]})
        self.assertEqual(cells["host-loss"]["acceptance_verdict"], {
            "grade": "STALE", "reason": f"the evidence names revision {'d' * 40}, not {REV}"})
        self.assertNotIn("model", record["classes"]["host-loss-multi-shard"]["evidence"])
        self.assertEqual(cells["host-loss-multi-shard"]["model"], {"grade": "MISSING", "citations": []})
        self.assertNotIn("acceptance_verdict", cells["host-loss-multi-shard"])
        absent = judged(record, ctx, {k: v for k, v in inputs.items() if k != "acceptance"}, results)["classes"]
        self.assertEqual(absent["host-loss"]["acceptance_verdict"], {"grade": "MISSING",
                                                                    "reason": "no acceptance inputs"})

    def test_a_class_cell_reads_a_not_applicable_item_as_worse_than_a_verified_one(self):
        record, ctx, inputs, results = passing()
        waived = item(record, "rollback-refusal-staging")
        self.assertEqual((waived["source"], waived["floor"]), ("gameday:GD-13", None))
        waived["applicability"] = {"not_applicable": "no refusal path in this wave", "approver": "risk-authority"}
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["rollback-refusal-staging"]["grade"], "NOT APPLICABLE")
        self.assertEqual(receipt["items"]["rollback-refusal-staging-safety"]["grade"], "VERIFIED")
        self.assertEqual(receipt["classes"]["rollback-refusal"]["staging"]["grade"], "NOT APPLICABLE")

    def test_a_contradicted_lift_or_an_accepted_exception_alone_keeps_ready_false(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
            inputs["exceptions"] = [self.exception("support-model")]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["gates"], receipt["contradicted"],
                              receipt["ready"]), ("READY WITH EXPLICIT EXCEPTIONS", {}, {}, False))
            self.assertEqual(receipt["valid_until"], "2026-12-20")
            inputs["exceptions"] = [self.exception("support-model", expiry="2026-12-01")]
            self.assertEqual(judged(record, ctx, inputs, results)["valid_until"], "2026-12-01")
            record, ctx, inputs, results = all_lifted(Path(temp))
            results["acc"] = acceptance_receipt(accepted=False)
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["gates"], list(receipt["contradicted"]),
                              receipt["ready"]), ("READY", {}, ["acceptance"], False))

    def test_a_failure_class_no_row_names_keeps_the_verdict_not_ready(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            dropped = {i["id"] for i in record["items"] if i["class"] == "successor-death"}
            record["classes"].pop("successor-death")
            record["items"] = [i for i in record["items"] if i["id"] not in dropped]
            record["unmapped"]["FC10"] = "the owner defers the successor-death scenario"
            inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] not in dropped]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual((receipt["recommended_verdict"], receipt["ready"]), ("NOT READY", False))
            self.assertIn("failure class FC10 has no class row: the owner defers the successor-death scenario",
                          receipt["reasons"])

    def test_a_lifted_real_path_gate_and_its_hit_gate_must_agree(self):
        with tempfile.TemporaryDirectory(prefix="readiness-judge-") as temp:
            record, ctx, inputs, results = all_lifted(Path(temp))
            results["hit"]["receipt"]["verdict"] = "fail"
            inputs["exceptions"] = [self.exception("hit-latency")]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["items"]["real-path"]["grade"], "FAILED")
            self.assertEqual(receipt["exceptions"][0]["state"], "accepted")
            self.assertIn("real-path", receipt["contradicted"])
            self.assertEqual((receipt["recommended_verdict"], receipt["ready"]), ("NOT READY", False))

    def test_a_non_finite_exception_field_is_listed_empty_and_the_receipt_renders(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        for bad in (float("inf"), [float("nan")], {"x": float("-inf")}):
            inputs["exceptions"] = [{**self.exception("support-model"), "reason": bad}]
            receipt = judged(record, ctx, inputs, results)
            self.assertEqual(receipt["exceptions"][0]["state"], "rejected: incomplete, it lacks ['reason']")
            self.assertIsNone(receipt["exceptions"][0]["reason"])
            self.assertEqual(receipt["exception_register_sha256"], mf.canonical(receipt["exceptions"]))
            try:
                json.dumps(receipt, allow_nan=False)
            except ValueError as error:
                self.fail(f"the receipt holds a non-finite number: {error}")

    def test_a_refused_lane_keeps_the_digest_of_the_bytes_its_items_read(self):
        record, ctx, inputs, results = passing()
        results["lane"] = {"missing": "refused: Refusal: the lane receipt is not JSON", "read": {"lane": "3" * 64}}
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["route-monotonic"]["grade"], "UNVERIFIED")
        self.assertEqual(receipt["items"]["route-monotonic"]["identity"], {"read": {"lane": "3" * 64}})
        self.assertEqual(receipt["evidence"]["lanes"]['["workspace", null]']["read"], {"lane": "3" * 64})

    def test_a_null_lane_passes_the_inputs_check_only_for_a_failed_injection(self):
        record, ctx, inputs, results = passing()
        inputs["fis"] = {"fis-pause": {"episode": "fis", "lane": None}}
        results["fis"] = {"episode": {**episode()["episode"], "status": "FAILED_TO_INJECT"}, "lane": False,
                          "identity": {"episode_sha256": "6" * 64}}
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["fis-pause"]["grade"], "MISSING")

    def test_owning_judges_that_change_during_a_run_refuse_the_receipt(self):
        changed = {**rd.OWNING_SHA256, "hardware-lane.py": "0" * 64}
        with mock.patch.object(rd, "owning_digests", return_value=changed), self.assertRaises(rd.Refusal) as caught:
            judged(*passing())
        self.assertIn("owning judges ['hardware-lane.py'] changed while the judge ran", str(caught.exception))

    def test_a_budget_change_stales_its_runs_and_a_blocked_package_earns_nothing(self):
        record, ctx, inputs, results = passing()
        ctx["gamedays"]["budgets"]["planned-handoff-dark-time"]["value"] = 30
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["planned-handoff-staging"]["grade"], "STALE")
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "VERIFIED")
        record, ctx, inputs, results = passing()
        package(ctx["gamedays"], "GD-9")["prerequisites"] = list(package(CTX["gamedays"], "GD-9")["prerequisites"])
        inputs["gamedays"][8]["catalog_sha256"] = digest_of(ctx, "GD-9")
        results["gd-GD-9"]["record"]["catalog_sha256"] = digest_of(ctx, "GD-9")
        item = judged(record, ctx, inputs, results)["items"]["census-full-staging"]
        self.assertEqual(item["grade"], "UNVERIFIED")
        self.assertIn("the committed package is blocked", item["reason"])
        results["gd-GD-9"]["record"]["verdict"] = "DISPROVEN"
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["census-full-staging"]["grade"], "FAILED")

    def test_an_exception_approver_is_the_risk_authority_apart_from_the_owner_and_the_launch_authority(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        for changes, state in (({"risk_owner": "risk-authority"}, "rejected: its approver approves its own risk"),
                               ({"risk_owner": " Risk-Authority "}, "rejected: its approver approves its own risk"),
                               ({"expiry": "never"}, "rejected: its expiry is no YYYY-MM-DD"),
                               ({"expiry": "2026-13-45"}, "rejected: its expiry is no YYYY-MM-DD"),
                               ({"reason": "  "}, "rejected: incomplete, it lacks ['reason']"),
                               ({"risk_owner": "", "compensating_control": " "},
                                "rejected: incomplete, it lacks ['compensating_control', 'risk_owner']")):
            inputs["exceptions"] = [{**self.exception("support-model"), **changes}]
            self.assertEqual(judged(record, ctx, inputs, results)["exceptions"][0]["state"], state, changes)
        record["authority"]["launch"] = "Risk-Authority"
        record["gates"]["authority"]["lifted"] = False
        inputs["exceptions"] = [self.exception("support-model")]
        receipt = judged(record, ctx, inputs, results)
        self.assertTrue(receipt["exceptions"][0]["state"].startswith("rejected: its approver is the launch authority"))
        self.assertEqual(receipt["recommended_verdict"], "NOT READY")
        record["authority"]["launch"] = None
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["exceptions"][0]["state"], "accepted")
        self.assertEqual((receipt["recommended_verdict"], receipt["reasons"]),
                         ("NOT READY", ["the authority gate is open: role launch is null"]))

    def test_a_rejected_exception_keeps_only_its_declared_fields(self):
        record, ctx, inputs, results = passing()
        inputs["reviews"] = [r for r in inputs["reviews"] if r["item"] != "support-model"]
        inputs["exceptions"] = [{**self.exception("support-model"), "note": float("nan")}]
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(set(receipt["exceptions"][0]), rd.EXCEPTION_KEYS | {"state"})
        self.assertTrue(receipt["exceptions"][0]["state"].startswith("rejected: it holds keys ['note']"))
        try:
            json.dumps(receipt, allow_nan=False)
        except ValueError as error:
            self.fail(f"the receipt holds a non-finite number: {error}")

    def test_an_age_past_the_calendar_bounds_valid_until_at_the_last_date(self):
        record, ctx, inputs, results = passing()
        next(i for i in record["items"] if i["id"] == "census-full-staging")["max_age_days"] = 10 ** 12
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual(receipt["items"]["census-full-staging"]["grade"], "VERIFIED")
        self.assertEqual(receipt["valid_until"], "2026-12-20")
        for i in record["items"]:
            i["max_age_days"] = 10 ** 12
        self.assertEqual(judged(record, ctx, inputs, results)["valid_until"], "9999-12-31")

    def test_a_run_record_judged_without_a_catalog_lists_its_objectives_refused(self):
        record = copy.deepcopy(BASE)
        without_catalog(record)
        ctx = copy.deepcopy(CTX)
        ctx["gamedays"], ctx["files"]["gamedays_sha256"] = None, None
        inputs = {"revision": REV, "gamedays": [{"id": "GD-12", "package_sha256": "9" * 64,
                                                 "catalog_sha256": "1" * 64, "record": "gd"}]}
        receipt = judged(record, ctx, inputs, {"gd": run_record("GD-12", objectives={"wave-halt": "MET"})})
        self.assertEqual(len(receipt["evidence"]["gamedays"]["GD-12"]["refused"]), 1)
        self.assertEqual(receipt["items"]["wave-halt"]["grade"], "MISSING")

    def test_an_inputs_file_off_its_shape_is_refused(self):
        record, ctx, inputs, results = passing()
        review = inputs["reviews"][0]
        bad = [{"date": "2026-02-30"}, {"acceptance": ""}, {"lanes": [{"job": "workspace", "module": None}]},
               {"lanes": inputs["lanes"] * 2}, {"fis": {"fis-unknown": {"episode": "e", "lane": "l"}}},
               {"fis": {"fis-pause": {"episode": "", "lane": "l"}}}, {"gamedays": [{**inputs["gamedays"][0],
                                                                                  "id": "GD-15"}]},
               {"gamedays": [{**inputs["gamedays"][0], "package_sha256": "x"}]},
               {"gamedays": inputs["gamedays"][:1] * 2}, {"runbooks": {"RB-missing": "d" * 64}},
               {"runbooks": []}, {"reviews": [{**review, "reviewer": "  "}]}, {"reviews": [{**review, "reason": ""}]},
               {"reviews": [review, review]}, {"exceptions": [{"reason": "x"}]}, {"exceptions": {}},
               {"hit_gate": ""}, {"lanes": [{**inputs["lanes"][0], "job": ""}]},
               {"lanes": [{**inputs["lanes"][0], "evidence": ""}]}, {"lanes": [{**inputs["lanes"][0], "module": ""}]},
               {"fis": {"fis-pause": {"episode": "fis", "lane": ""}}},
               {"fis": {"fis-pause": {"episode": "fis", "lane": "fis-lane", "extra": 1}}},
               {"gamedays": [{**inputs["gamedays"][0], "extra": 1}]},
               {"gamedays": [{**inputs["gamedays"][0], "record": ""}]},
               {"gamedays": [{**inputs["gamedays"][0], "catalog_sha256": "x"}]},
               {"reviews": [{**review, "artifact_sha256": "7" * 63}]}, {"reviews": [{**review, "date": "2026-02-30"}]},
               {"reviews": [{**review, "extra": 1}]}, {"lanes": {}}, {"gamedays": {}}, {"reviews": {}},
               {"reviews": [{k: v for k, v in review.items() if k != "revision"}]},
               {"reviews": [{**review, "revision": "d" * 39}]}, {"reviews": [{**review, "revision": None}]}]
        for change in bad:
            with self.assertRaises(rd.Refusal, msg=change):
                judged(record, ctx, {**inputs, **change}, results)
        typed = [list(inputs), {**inputs, "revision": 5}, {**inputs, "lanes": [["job", "module", "evidence"]]},
                 {**inputs, "fis": ["fis-pause"]}, {**inputs, "fis": {"fis-pause": ["episode", "lane"]}},
                 {**inputs, "gamedays": [list(inputs["gamedays"][0])]}, {**inputs, "reviews": [list(review)]},
                 {**inputs, "exceptions": ["item"]}, {k: v for k, v in inputs.items() if k != "revision"}]
        for value in typed:
            with self.assertRaises(rd.Refusal, msg=value) as caught:
                judged(record, ctx, value, results)
            self.assertIn("malformed inputs file", str(caught.exception))

    def test_an_inputs_file_may_name_every_input_every_profile_and_lanes_that_differ_in_job_or_module(self):
        record, ctx, inputs, results = passing()
        results["lane-m"] = results["lane-k"] = results["lane"]
        inputs.update(runbooks={}, exceptions=[], fis=dict.fromkeys(ctx["fis"]["profiles"], inputs["fis"]["fis-pause"]))
        inputs["lanes"] += [{"job": "workspace", "module": "kestrike", "evidence": "lane-m"},
                            {"job": "kani", "module": None, "evidence": "lane-k"}]
        self.assertEqual(set(inputs), rd.INPUT_KEYS)
        self.assertGreater(len(inputs["fis"]), 1)
        receipt = judged(record, ctx, inputs, results)
        self.assertEqual({i["grade"] for i in receipt["items"].values()}, {"VERIFIED", "NOT APPLICABLE"})
        self.assertEqual(set(receipt["evidence"]["lanes"]), {'["workspace", null]', '["workspace", "kestrike"]',
                                                             '["kani", null]'})

    def test_a_record_of_a_lane_with_a_module_reads_that_lane(self):
        record, ctx, inputs, results = passing()
        ctx["catalog"]["lane-loom"] = {"job": "loom", "module": "kestrike"}
        item(record, "route-monotonic").update(kind="model", source="record:lane-loom")
        inputs["lanes"].append({"job": "loom", "module": "kestrike", "evidence": "lane-m"})
        results["lane-m"] = {**results["lane"], "obligations": ["lane-loom"]}
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["route-monotonic"]["grade"], "VERIFIED")
        results["lane-m"] = {"obligations": [], "refusals": [], "revision": "d" * 40, "receipt_sha256": "3" * 64,
                             "judge_sha256": None}
        stale = judged(record, ctx, inputs, results)["items"]["route-monotonic"]
        self.assertEqual((stale["grade"], stale["identity"]["module"]), ("STALE", "kestrike"))

    def test_a_refused_receipt_grades_unverified_and_a_malformed_inputs_file_is_refused(self):
        record, ctx, inputs, results = passing()
        results["hit"] = rd.Refusal("the campaign is not an object")
        self.assertEqual(judged(record, ctx, inputs, results)["items"]["hit-latency"]["grade"], "UNVERIFIED")
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, {**inputs, "packages": {}}, results)
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, {**inputs, "reviews": [{**inputs["reviews"][0], "item": "route-monotonic"}]}, results)

    def test_class_cells_take_the_worst_citation_and_name_what_grades_nothing(self):
        record, ctx, inputs, results = passing()
        results["acc"]["receipt"]["classes"]["host-loss"]["columns"]["containment"]["structural"]["kinds"][
            "simulation"]["verdict"] = "fail"
        results["acc"]["receipt"]["classes"]["host-loss"]["verdict"] = "fail"
        results["acc"]["receipt"]["classes"]["host-loss"]["columns"]["conservation"]["structural"]["kinds"][
            "simulation"]["verdict"] = "fail"
        record["sources"]["drill"] = {"kind": "simulation", "owner": "#290", "evidence": "a drill receipt"}
        record["classes"]["host-loss-multi-shard"]["excluded"].pop("simulation", None)
        record["classes"]["host-loss-multi-shard"]["evidence"]["simulation"] = ["drill:host-loss-drill"]
        cells = judged(record, ctx, inputs, results)["classes"]
        self.assertEqual(cells["host-loss"]["simulation"]["grade"], "FAILED")
        self.assertEqual(cells["host-loss"]["model"]["grade"], "VERIFIED")
        self.assertEqual(cells["host-loss"]["acceptance_verdict"]["grade"], "FAILED")
        self.assertEqual(cells["process-kill"]["acceptance_verdict"], {"grade": "VERIFIED",
                                                                       "reason": "the acceptance class reads pass"})
        results["acc"]["receipt"]["classes"]["process-kill"]["verdict"] = "credited"
        self.assertEqual(judged(record, ctx, inputs, results)["classes"]["process-kill"]["acceptance_verdict"], {
            "grade": "UNVERIFIED", "reason": "the acceptance class reads credited"})
        self.assertEqual(cells["host-loss-multi-shard"]["simulation"], {
            "grade": "MISSING", "citations": ["drill:host-loss-drill"], "ungraded": ["drill:host-loss-drill"]})
        record["sources"]["fleet"] = {"kind": "staging", "owner": "#290", "evidence": "a fleet drill receipt"}
        record["classes"]["census-full"]["evidence"]["staging"].append("fleet:census-drill")
        cell = judged(record, ctx, inputs, results)["classes"]["census-full"]["staging"]
        self.assertEqual((cell["grade"], cell["ungraded"]), ("MISSING", ["fleet:census-drill"]))

HELD_EVIDENCE = ROOT / "scripts/gameday-fixtures/held"
GD2_ITEMS = ("host-loss-multi-shard-staging", "host-loss-multi-shard-staging-safety")
HOLDING = {"re-enrollment-drain": 100, "origin-load": 2}


LAUNCHER = rd.GAMEDAY_COMMAND


@functools.cache
def built_judge():
    """A GAMEDAY_COMMAND that starts one binary of the tool, which the launcher builds once for this test process
    with `--fresh-build` from the checkout's sources: it drops the rerun's two words and starts that binary with the
    top level and the rerun's other arguments. The cases that grade records start it; the cases that patch LAUNCHER
    back run the launcher's own build for each rerun."""
    os.makedirs(ROOT / "target", exist_ok=True)
    directory = tempfile.mkdtemp(prefix="readiness-tool-", dir=ROOT / "target")
    atexit.register(shutil.rmtree, directory, True)
    subprocess.run((*LAUNCHER, "--fresh-build", directory, rd.GAMEDAY_TOOL, "--help"), stdin=subprocess.DEVNULL,
                   capture_output=True, check=True,
                   env={name: value for name, value in os.environ.items() if name != "BASH_ENV"})
    binary, = Path(directory).glob("*/debug/kestrike-tools")
    return ("sh", "-c", 'binary=$0 top=$1; shift 3; exec "$binary" "$top" "$@"', str(binary), str(ROOT))


def built_image():
    """The SHA-256 of the binary `built_judge` built for this test process. A rerun that starts the launcher builds
    the same sources in a directory of its own, and that build gives the same image."""
    return sha(Path(built_judge()[3]).read_bytes())


def evidence_copy(root, edit=None):
    """A copy of the game-day judge's held fixture at `root / "evidence"`. `edit(directory)` changes its files, and the
    copy is then sealed again as a writer of the directory can: each digest `injection/collected.json` names follows
    its file's bytes."""
    target = root / "evidence"
    shutil.copytree(HELD_EVIDENCE, target)
    if edit:
        edit(target)
        seal = json.loads((target / "injection/collected.json").read_text())
        seal["files"] = {rel: sha((target / rel).read_bytes()) for rel in seal["files"]}
        (target / "injection/collected.json").write_text(json.dumps(seal))
    return target


def origin_row_dropped(directory):
    """Drop the last origin request and lower its count in `coverage.json`, as a writer who shortens a collection
    after the seal and keeps the coverage consistent does."""
    origin = directory / "origin.jsonl"
    rows = origin.read_text().splitlines(keepends=True)
    origin.write_text("".join(rows[:-1]))
    coverage = json.loads((directory / "coverage.json").read_text())
    coverage["origin.jsonl"]["lines"] -= 1
    (directory / "coverage.json").write_text(json.dumps(coverage))


SEAL = "injection/collected.json"
# GD-2's `coverage.json` counts the rows of each COLLECTED log and each file under `records/`.
COLLECTED = ("activations.jsonl", "witness.jsonl", "origin.jsonl", "provider.jsonl", "blockers.jsonl")
HELD_BYTES = {p.relative_to(HELD_EVIDENCE).as_posix(): p.read_bytes() for p in sorted(HELD_EVIDENCE.rglob("*"))
              if p.is_file()}


def held_value(rel, data):
    """The parsed evidence file `rel`: a list of rows for a `.jsonl` file, one value otherwise."""
    text = data.decode()
    return [json.loads(line) for line in text.splitlines()] if rel.endswith(".jsonl") else json.loads(text)


def held_bytes(rel, value):
    """The bytes of evidence file `rel` holding `value`: the held fixture's bytes where `value` equals its parsed
    file, else one JSON row per line for a `.jsonl` file and indented JSON for any other."""
    if rel in HELD_BYTES and held_value(rel, HELD_BYTES[rel]) == value:
        return HELD_BYTES[rel]
    if rel.endswith(".jsonl"):
        return "".join(json.dumps(row) + "\n" for row in value).encode()
    return (json.dumps(value, indent=1) + "\n").encode()


def planted_evidence(root, *plants):
    """A new directory under `root` with the held fixture's parsed files (path to value), each of `plants` applied in
    order. `injection/roles.json` then takes the written package's digest, `coverage.json` the row count of each
    record file and COLLECTED log, and the seal the digest of each written file but itself."""
    files: dict = {rel: held_value(rel, data) for rel, data in HELD_BYTES.items()}
    for plant in plants:
        plant(files)
    package = held_bytes("package.json", files["package.json"])
    files["injection/roles.json"]["package_sha256"] = sha(package)
    spans, end = files["coverage.json"], files["package.json"]["run"]["end"]
    files["coverage.json"] = {rel: {**spans.get(rel, {"from": 0, "to": end}), "lines": len(rows)}
                              for rel, rows in files.items() if rel.startswith("records/") or rel in COLLECTED}
    written = {rel: held_bytes(rel, value) for rel, value in files.items()}
    files[SEAL]["files"] = {rel: sha(data) for rel, data in written.items() if rel != SEAL and (
        rel.startswith(("records/", "injection/")) or rel in COLLECTED or rel == "coverage.json")}
    written[SEAL] = held_bytes(SEAL, files[SEAL])
    directory = Path(tempfile.mkdtemp(prefix="planted-", dir=root))
    for rel, data in written.items():
        (directory / rel).parent.mkdir(exist_ok=True)
        (directory / rel).write_bytes(data)
    return directory


@functools.cache
def held_record(holding):
    """The record the game-day judge's rerun gives the held fixture under `passing()`'s catalog, with HOLDING's budgets
    where `holding`. One rerun for each catalog serves every case of the class."""
    ctx = passing()[1]
    if holding:
        Admission.holding(ctx)
    return rd.rerun(str(HELD_EVIDENCE), ctx["gamedays"], ctx["fis"])["record"]


class Admission(unittest.TestCase):
    """GD-2's admission through `judge`: the run record against the seal its inputs entry pins and the game-day judge's
    own rerun over the evidence directory that entry names, over copies of the judge's held fixture. Every other
    input is `passing()`'s; the GD-2 entry binds the fixture's package and revision, under a catalog whose GD-2
    budgets let the judge read the fixture HELD (`holding`) or under `passing()`'s budgets, under which it reads
    DISPROVEN."""

    def setUp(self):
        deferred = mock.patch.dict(rd.DEFERRED, clear=True)
        deferred.start()
        self.addCleanup(deferred.stop)
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-admission-")
        self.root = Path(self.temp.name)
        self.addCleanup(self.temp.cleanup)
        built = mock.patch.object(rd, "GAMEDAY_COMMAND", built_judge())
        built.start()
        self.addCleanup(built.stop)
        self.launcher = mock.patch.object(rd, "GAMEDAY_COMMAND", LAUNCHER)

    @staticmethod
    def holding(ctx):
        for budget, value in HOLDING.items():
            ctx["gamedays"]["budgets"][budget]["value"] = value
        return ctx

    def admitted(self, evidence, stated=None, pinned=None, holding=True, around=None):
        """(GD-2's two item grades, the receipt's GD-2 evidence entry) when `judge` admits the run record `stated`
        (the held fixture's record by default, or a function of it) with the seal `pinned` (the fixture's by default)
        for the directory `evidence`, which the real game-day judge reruns inside the context `around`."""
        record, ctx, inputs, results = passing()
        supplied: dict = results
        if holding:
            self.holding(ctx)
        fixture = copy.deepcopy(held_record(holding))
        with around or nullcontext():
            again = rd.rerun(None if evidence is None else str(evidence), ctx["gamedays"], ctx["fis"])
        run: typing.Any = fixture if stated is None else stated(copy.deepcopy(fixture)) if callable(stated) else stated
        entry = next(g for g in inputs["gamedays"] if g["id"] == "GD-2")
        entry.update(package_sha256=sha((HELD_EVIDENCE / "package.json").read_bytes()),
                     catalog_sha256=digest_of(ctx, "GD-2"), evidence=None if evidence is None else str(evidence),
                     seal_sha256=pinned or fixture["seal"]["sha256"])
        supplied["gd-GD-2"] = {"record": run, "identity": {"record_sha256": "8" * 64, "date": run["date"]}}
        supplied[None if evidence is None else str(evidence)] = again
        self.receipt = judged(record, ctx, {**inputs, "revision": fixture["revision"], "date": fixture["date"]},
                              supplied)
        return {i: self.receipt["items"][i] for i in GD2_ITEMS}, self.receipt["evidence"]["gamedays"]["GD-2"]

    def grades(self, items):
        return {i["grade"] for i in items.values()}

    def test_the_judges_held_fixture_is_admitted_on_its_pinned_seal_and_its_rerun(self):
        items, shown = self.admitted(HELD_EVIDENCE, around=self.launcher)
        self.assertEqual(self.receipt["owning_judges_sha256"]["gameday-judge"], built_image())
        self.assertEqual(self.grades(items), {"VERIFIED"}, items)
        self.assertEqual({i["reason"] for i in items.values()}, {"GD-2 reads HELD"})
        self.assertEqual(shown["rerun"], {"seal_sha256": sha((HELD_EVIDENCE / "injection/collected.json").read_bytes()),
                                          "run_status": "COMPLETED", "verdict": "HELD"})
        # Under `passing()`'s budgets the judge reads the fixture DISPROVEN, and a record stating so is admitted.
        items, _ = self.admitted(HELD_EVIDENCE, holding=False)
        self.assertEqual(self.grades(items), {"FAILED"}, items)

    def test_a_directory_sealed_again_after_its_collection_changed_is_refused_against_the_pinned_seal(self):
        pinned = sha((HELD_EVIDENCE / "injection/collected.json").read_bytes())
        resealed = evidence_copy(self.root, origin_row_dropped)
        again = rd.rerun(str(resealed), self.holding(passing()[1])["gamedays"], LIVE["fis"])
        # The game-day judge alone reads the resealed directory as it reads an honest one.
        self.assertEqual((again["record"]["run_status"], again["record"]["verdict"]), ("COMPLETED", "HELD"))
        resealed_sha = again["record"]["seal"]["sha256"]
        self.assertNotEqual(resealed_sha, pinned)
        # The record the judge writes for the resealed directory carries its new seal.
        items, _ = self.admitted(resealed, stated=again["record"], pinned=pinned)
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the record's seal {resealed_sha} differs from the seal_sha256 {pinned} "
                             "its inputs entry pins: the record is refused")
        # The record of the first seal, kept, beside the resealed directory.
        items, _ = self.admitted(resealed, pinned=pinned)
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the evidence's seal {resealed_sha} differs from the seal_sha256 "
                             f"{pinned} its inputs entry pins: the collection was sealed again after the pinned seal, "
                             "and the record is refused")

    def test_a_seal_refusal_reads_missing_over_a_rerun_that_reads_disproven(self):
        other = "5" * 64

        def of_another_seal(run):
            return {**run, "seal": {**run["seal"], "sha256": other}}

        # Under `passing()`'s budgets the judge reads the fixture DISPROVEN. A record of another seal beside the
        # pinned evidence is refused on its seal, and the receipt's rerun holds the DISPROVEN.
        fixture_sha = sha((HELD_EVIDENCE / "injection/collected.json").read_bytes())
        items, shown = self.admitted(HELD_EVIDENCE, stated=of_another_seal, holding=False)
        self.assertEqual(shown["rerun"]["verdict"], "DISPROVEN")
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the record's seal {other} differs from the seal_sha256 {fixture_sha} "
                             "its inputs entry pins: the record is refused")
        # The same record under a pin of its own seal: the evidence's seal is the one that differs.
        items, shown = self.admitted(HELD_EVIDENCE, stated=of_another_seal, pinned=other, holding=False)
        self.assertEqual(shown["rerun"]["verdict"], "DISPROVEN")
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], f"the evidence's seal {fixture_sha} differs from the seal_sha256 {other} "
                             "its inputs entry pins: the collection was sealed again after the pinned seal, and the "
                             "record is refused")

    def test_a_record_stating_its_objectives_met_over_the_held_fixture_is_refused_by_name(self):
        def met(run):
            run.update(run_status="COMPLETED", verdict="HELD", result="held on 11 rules")
            for rule in run["rules"].values():
                rule.update(result="held", guardrail=None, past_stop_condition=False)
            return run

        # Under `passing()`'s budgets the judge reads the fixture DISPROVEN, and the record states it HELD.
        items, shown = self.admitted(HELD_EVIDENCE, stated=met, holding=False)
        self.assertEqual(shown["rerun"]["verdict"], "DISPROVEN")
        self.assertEqual(self.grades(items), {"FAILED"}, items)
        for item in items.values():
            self.assertEqual(item["reason"], "the record states COMPLETED HELD and the game-day judge's rerun over the "
                             "evidence reads COMPLETED DISPROVEN: the record differs from the rerun's in ['result', "
                             "'rules', 'verdict'] and is refused")
        # A record that adds per-item objectives the judge does not write, all MET, over a rerun that reads HELD.
        items, _ = self.admitted(HELD_EVIDENCE, stated=lambda run: {**run, "objectives": dict.fromkeys(GD2_ITEMS,
                                                                                                      "MET")})
        self.assertEqual(self.grades(items), {"MISSING"}, items)
        self.assertTrue(all(i["reason"].endswith("differs from the rerun's in ['objectives'] and is refused")
                            for i in items.values()), items)
        # A record that states less than the rerun is refused too: the rerun's record is the only one admitted.
        items, _ = self.admitted(HELD_EVIDENCE, stated=lambda run: {**run, "verdict": "INCONCLUSIVE"})
        self.assertEqual(self.grades(items), {"MISSING"}, items)

    def test_absent_evidence_leaves_a_held_record_unverified_with_its_reason(self):
        absent = self.root / "never-written"
        for evidence, reason in ((absent, f"the evidence directory {str(absent)!r} is absent"),
                                 (None, "the inputs entry names no evidence directory")):
            with self.subTest(evidence=evidence):
                items, shown = self.admitted(evidence)
                self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
                for item in items.values():
                    self.assertEqual(item["reason"], f"GD-2 reads HELD, but {reason}, so no rerun of the game-day "
                                     "judge confirms the record")
                self.assertEqual(shown["rerun"]["refused"], f"{reason}, so no rerun of the game-day judge confirms "
                                 "the record")
        # A stated failure stays a failure without its evidence.
        items, _ = self.admitted(absent, stated=lambda run: {**run, "verdict": "DISPROVEN"})
        self.assertEqual(self.grades(items), {"FAILED"}, items)

    def test_a_wrong_shaped_or_oversized_directory_is_the_judges_refusal_passed_on(self):
        def stray(directory):
            (directory / "notes.txt").write_text("an operator's note\n")

        wrong = evidence_copy(self.root, stray)
        items, _ = self.admitted(wrong)
        self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
        refusal = (f"the game-day judge refuses the evidence directory {str(wrong)!r}: notes.txt is no file of the "
                   "layout")
        self.assertTrue(all(i["reason"] == f"GD-2 reads HELD, but {refusal}" for i in items.values()), items)
        self.assertEqual(self.receipt["owning_judges_sha256"]["gameday-judge"], built_image())
        def oversized(directory):
            os.truncate(directory / "origin.jsonl", (64 << 20) + 1)

        big = evidence_copy(self.root / "big", oversized)
        items, shown = self.admitted(big)
        self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
        self.assertEqual(shown["rerun"]["refused"], f"the game-day judge refuses the evidence directory {str(big)!r}: "
                         "origin.jsonl holds more than 67108864 bytes")
        stand_in = self.root / "stand-in.sh"
        stand_in.write_text("echo 'a failure the tool words no sentence for' >&2\nexit 3\n")
        failing = mock.patch.object(rd, "GAMEDAY_COMMAND", ("sh", str(stand_in)))
        items, shown = self.admitted(HELD_EVIDENCE, around=failing)
        self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
        self.assertEqual(shown["rerun"]["refused"], f"the game-day judge fails on the evidence directory "
                         f"{str(HELD_EVIDENCE)!r}: exit 3: a failure the tool words no sentence for")

    def test_the_gd2_entry_names_its_seal_and_evidence_and_no_other_entry_does(self):
        record, ctx, inputs, results = passing()
        gd2 = next(g for g in inputs["gamedays"] if g["id"] == "GD-2")
        shapes = {"no seal": {k: v for k, v in gd2.items() if k != "seal_sha256"},
                  "no evidence key": {k: v for k, v in gd2.items() if k != "evidence"},
                  "a seal off its shape": {**gd2, "seal_sha256": "D" * 64},
                  "an empty evidence path": {**gd2, "evidence": ""}}
        for label, entry in shapes.items():
            with self.subTest(label=label), self.assertRaises(rd.Refusal) as caught:
                judged(record, ctx, {**inputs, "gamedays": [entry]}, results)
            self.assertIn("a GD-2 entry with its seal_sha256 and its evidence directory or null", str(caught.exception))
        gd9 = next(g for g in inputs["gamedays"] if g["id"] == "GD-9")
        with self.assertRaises(rd.Refusal):
            judged(record, ctx, {**inputs, "gamedays": [{**gd9, "seal_sha256": SEAL_PIN, "evidence": None}]}, results)
        judged(record, ctx, {**inputs, "gamedays": [{**gd2, "evidence": None}]}, results)

    def stand_in(self, body, shell="sh"):
        """GAMEDAY_COMMAND patched to a new script that `shell` runs, which sets `record`, `catalog` and `profiles`
        from the paths its arguments name, then runs `body`."""
        descriptor, name = tempfile.mkstemp(prefix="stand-in-", suffix=".sh", dir=self.root)
        os.close(descriptor)
        Path(name).write_text("for arg do\n  case $arg in\n    --record=*) record=${arg#--record=} ;;\n"
                              "    --catalog=*) catalog=${arg#--catalog=} ;;\n"
                              "    --profiles=*) profiles=${arg#--profiles=} ;;\n  esac\ndone\n" + body)
        return mock.patch.object(rd, "GAMEDAY_COMMAND", (shell, name))

    @contextmanager
    def piped_input(self):
        """This process's standard input is the read end of a pipe inside the block, and what it was before after it,
        so a child that inherits standard input reads a pipe wherever the self-test runs."""
        read, write = os.pipe()
        try:
            kept = os.dup(0)
        except OSError:
            os.close(read)
            os.close(write)
            raise
        os.dup2(read, 0)
        os.set_inheritable(0, True)
        try:
            yield
        finally:
            os.dup2(kept, 0)
            os.close(kept)
            os.close(read)
            os.close(write)

    @contextmanager
    def scratches(self):
        """The scratch directories `rerun` makes inside the block, in the order it makes them."""
        made, real = [], tempfile.mkdtemp

        def recorded(*args, **kwargs):
            path = real(*args, **kwargs)
            if kwargs.get("prefix") == "readiness-rerun-":
                made.append(Path(path))
            return path

        with mock.patch.object(tempfile, "mkdtemp", recorded):
            yield made

    def gone(self, made, count):
        """`rerun` made `count` scratch directories, each under the checkout's `target`, and none of them stands."""
        self.assertEqual((len(made), {path.parent for path in made}), (count, {ROOT / "target"}))
        self.assertEqual([path for path in made if os.path.lexists(path)], [])
        made.clear()

    def test_the_rerun_reads_the_tools_exit_its_last_line_and_its_image_line(self):
        image = "ab" * 32
        held = self.root / "held-record.json"
        with self.scratches() as made:
            held_record(True)
            made.clear()
            items, shown = self.admitted(HELD_EVIDENCE)
            self.gone(made, 1)
            held.write_text(json.dumps(held_record(True)))
            self.assertEqual(self.grades(items), {"VERIFIED"}, items)
            self.assertEqual(self.receipt["owning_judges_sha256"]["gameday-judge"], built_image())
            arms = {
                "exit 2 with the tool's refusal line": (
                    f"printf 'sha256 {image}\\n'\necho \"gameday-judge: a refusal in the tool's words; no record "
                    "written\" >&2\nexit 2\n", "UNVERIFIED", "refuses", "a refusal in the tool's words", image),
                "exit 2 with another last line and a record at the path": (
                    f"cp '{held}' \"$record\"\necho 'gameday-judge: the record stands' >&2\nexit 2\n", "UNVERIFIED",
                    "refuses", "gameday-judge: the record stands", None),
                "exit 0 with no record": ("echo 'the last line' >&2\nexit 0\n", "UNVERIFIED", "fails on",
                                          "exit 0: the last line", None),
                "exit 0 with a record and an image line off its form": (
                    f"cp '{held}' \"$record\"\nprintf 'sha256 {image.upper()}\\n'\nexit 0\n", "VERIFIED", None, None,
                    None),
                "exit 2 with an earlier refusal line before the last": (
                    "echo 'gameday-judge: an earlier sentence; no record written' >&2\n"
                    "echo 'gameday-judge: the last sentence; no record written' >&2\nexit 2\n", "UNVERIFIED", "refuses",
                    "an earlier sentence; no record written\ngameday-judge: the last sentence", None),
                "exit 2 with a line ahead of a refusal of two lines": (
                    "echo 'a line of the shell' >&2\nprintf 'gameday-judge: notes\\nold is no file; no record "
                    "written\\n' >&2\nexit 2\n", "UNVERIFIED", "refuses", "notes\nold is no file", None),
                "exit 2 with two lines and no line of the tool": (
                    "echo 'the first line' >&2\necho 'the second line' >&2\nexit 2\n", "UNVERIFIED", "refuses",
                    "the second line", None),
                "exit 2 with a line of the tool over two lines and off the refusal's form": (
                    "echo 'a line of the shell' >&2\nprintf 'gameday-judge: a record\\nmay stand\\n' >&2\nexit 2\n",
                    "UNVERIFIED", "refuses", "gameday-judge: a record\nmay stand", None),
                "exit 2 with a refusal that holds a line separator": (
                    "printf 'gameday-judge: notes\\342\\200\\250old is no file of the layout; no record written\\n' >&2\n"
                    "exit 2\n", "UNVERIFIED", "refuses", "notes\u2028old is no file of the layout", None),
                "exit 0 with an image line and more output": (
                    f"printf 'sha256 {image}\\nmore\\n'\ncp '{held}' \"$record\"\nexit 0\n", "VERIFIED", None, None,
                    None),
                "exit 0 with a record whose verdict is no text": (
                    "echo '{\"run_status\": \"x\", \"verdict\": 1, \"seal\": {\"sha256\": \"y\"}}' > \"$record\"\nexit 0\n",
                    "UNVERIFIED", "fails on", "exit 0: ", None),
                "exit 0 with a record whose seal is no object": (
                    "echo '{\"run_status\": \"x\", \"verdict\": \"HELD\", \"seal\": \"y\"}' > \"$record\"\nexit 0\n",
                    "UNVERIFIED", "fails on", "exit 0: ", None),
                "exit 1 with a record that is a list": ("echo '[1]' > \"$record\"\nexit 1\n", "UNVERIFIED", "fails on",
                                                        "exit 1: ", None),
                "a signal": ("kill -s KILL $$\n", "UNVERIFIED", "fails on", "exit -9: ", None)}
            for label, (body, grade, kind, said, printed) in arms.items():
                with self.subTest(label):
                    items, shown = self.admitted(HELD_EVIDENCE, around=self.stand_in(body))
                    self.assertEqual(self.grades(items), {grade}, items)
                    if kind:
                        self.assertEqual(shown["rerun"]["refused"], f"the game-day judge {kind} the evidence "
                                         f"directory {str(HELD_EVIDENCE)!r}: {said}")
                    self.assertEqual(self.receipt["owning_judges_sha256"]["gameday-judge"], printed)
                    self.gone(made, 1)

    def test_an_exit_127_gives_no_digest_whatever_standard_output_holds(self):
        image = "cd" * 32
        line = "gameday-judge: a refusal in the tool's words; no record written"
        with self.scratches() as made:
            for code, missing, printed in (
                    (127, f"fails on the evidence directory {str(HELD_EVIDENCE)!r}: exit 127: {line}", None),
                    (126, f"fails on the evidence directory {str(HELD_EVIDENCE)!r}: exit 126: {line}", None),
                    (2, f"refuses the evidence directory {str(HELD_EVIDENCE)!r}: a refusal in the tool's words",
                     image)):
                with self.subTest(code=code), self.stand_in(f"printf 'sha256 {image}\\n'\necho \"{line}\" >&2\n"
                                                            f"exit {code}\n"):
                    again = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
                self.assertEqual(again, {"missing": f"the game-day judge {missing}", "image_sha256": printed})
                self.gone(made, 1)

    def test_a_record_is_admitted_only_at_the_exit_its_verdict_gives(self):
        """The tool exits 0 on a HELD record and 1 on any other. The rerun's own records of the held fixture, HELD
        under HOLDING's budgets and DISPROVEN under `passing()`'s, each at both exits: the pair the tool gives is
        admitted, and the other is refused with the exit and the verdict and keeps the image digest."""
        image = "34" * 32
        for holding, verdict, given in ((True, "HELD", 0), (False, "DISPROVEN", 1), (True, "INCONCLUSIVE", 1)):
            record = {**held_record(holding), "verdict": verdict} if verdict == "INCONCLUSIVE" else held_record(holding)
            self.assertEqual(record["verdict"], verdict)
            written = self.root / f"{verdict}.json"
            written.write_text(json.dumps(record))
            for code in (0, 1):
                with self.subTest(verdict=verdict, code=code), self.scratches() as made, self.stand_in(
                        f"printf 'sha256 {image}\\n'\ncp '{written}' \"$record\"\nexit {code}\n"):
                    again = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
                    self.gone(made, 1)
                    if code == given:
                        self.assertEqual((again["record"], again["image_sha256"]), (record, image))
                    else:
                        self.assertEqual(again, {"missing": f"the game-day judge's exit {code} contradicts its "
                                                            f"record's verdict {verdict}", "image_sha256": image})
        held = self.root / "HELD.json"
        items, shown = self.admitted(HELD_EVIDENCE, around=self.stand_in(f"cp '{held}' \"$record\"\nexit 1\n"))
        self.assertEqual(self.grades(items), {"UNVERIFIED"}, items)
        self.assertEqual(shown["rerun"]["refused"], "the game-day judge's exit 1 contradicts its record's verdict HELD")

    def test_a_refusal_that_names_an_entry_with_a_line_feed_is_passed_on_whole(self):
        """The tool's refusal of a stray entry quotes its name, so a name with a line feed spans two lines of
        standard error. The control is a name with a space in the line feed's place."""
        for at, name in enumerate(("notes\nold", "notes\ngameday-judge: old", "notes old")):
            def stray(directory, name=name):
                (directory / name).write_bytes(b"")

            directory = evidence_copy(self.root / str(at), stray)
            with self.subTest(name=name):
                again = rd.rerun(str(directory), LIVE["gamedays"], LIVE["fis"])
                self.assertEqual(again["missing"], f"the game-day judge refuses the evidence directory "
                                 f"{str(directory)!r}: {name} is no file of the layout")
                self.assertRegex(again["image_sha256"], "^[0-9a-f]{64}$")

    def test_the_rerun_names_its_files_in_a_directory_it_makes_and_removes(self):
        scratch, seen = self.root / "tmp", self.root / "seen"
        scratch.mkdir()
        seen.mkdir()
        body = (f"{{ printf '%s\\n' \"$@\"; if test -d \"${{record%/*}}\"; then echo stands; fi; }} > '{seen}/arguments'\n"
                f"{{ stat -c %a \"${{record%/*}}\" \"$2\"; ls -A \"$2\"; }} > '{seen}/modes'\n"
                f"readlink /proc/self/fd/0 > '{seen}/input'\n"
                f"cp \"$catalog\" '{seen}/catalog.json'\ncp \"$profiles\" '{seen}/profiles.json'\nexit 2\n")
        with mock.patch.object(tempfile, "tempdir", str(scratch)), self.scratches() as made, self.stand_in(body), \
                self.piped_input():
            again = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], None)
            control = Path(tempfile.mkdtemp(prefix="control-"))
        arguments = (seen / "arguments").read_text().splitlines()
        made, = made
        self.assertEqual((made.parent, made.name.startswith("readiness-rerun-")), (ROOT / "target", True))
        self.assertEqual(arguments, ["--fresh-build", str(made / "build"), "gameday-judge",
                                     f"--evidence={HELD_EVIDENCE}", f"--record={made / 'record.json'}",
                                     f"--catalog={made / 'catalog.json'}", f"--profiles={made / 'profiles.json'}",
                                     "--identity", "stands"])
        self.assertEqual((seen / "modes").read_text(), "700\n700\n")
        self.assertEqual(json.loads((seen / "catalog.json").read_text()), LIVE["gamedays"])
        self.assertEqual((seen / "profiles.json").read_text(), "null")
        self.assertEqual((seen / "input").read_text(), "/dev/null\n")
        self.assertEqual((os.path.lexists(made), list(scratch.iterdir())), (False, [control]))
        self.assertEqual(again["missing"], f"the game-day judge refuses the evidence directory {str(HELD_EVIDENCE)!r}: ")

    def test_an_ignored_sigchld_ends_the_rerun_before_the_tool_starts(self):
        marker = self.root / "started"
        with self.scratches() as made, self.stand_in(f": > '{marker}'\nexit 0\n"):
            previous = signal.signal(signal.SIGCHLD, signal.SIG_IGN)
            try:
                ignored = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
            finally:
                signal.signal(signal.SIGCHLD, previous)
            self.assertEqual(ignored, {"missing": "SIGCHLD is ignored, so the game-day judge's exit status cannot be "
                                                  "read and no rerun confirms the record"})
            self.assertEqual((marker.exists(), made), (False, []))
            control = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
        self.assertTrue(marker.exists())
        self.assertEqual(control["missing"], f"the game-day judge fails on the evidence directory "
                         f"{str(HELD_EVIDENCE)!r}: exit 0: ")
        self.gone(made, 1)

    def test_a_wait_that_finds_no_child_gives_no_record_and_no_digest(self):
        record = {"run_status": "COMPLETED", "verdict": "HELD", "seal": {"sha256": "a seal"}}
        libc = ctypes.CDLL(None)
        libc.signal.restype, libc.signal.argtypes = ctypes.c_void_p, (ctypes.c_int, ctypes.c_void_p)
        ignore = 1
        with self.scratches() as made, self.stand_in(f"printf 'sha256 {'ef' * 32}\\n'\n"
                                                      f"echo '{json.dumps(record)}' > \"$record\"\nexit 0\n"):
            control = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
            previous = signal.getsignal(signal.SIGCHLD)
            libc.signal(signal.SIGCHLD, ignore)
            try:
                self.assertEqual(signal.getsignal(signal.SIGCHLD), previous)
                lost = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
            finally:
                signal.signal(signal.SIGCHLD, previous)
        self.assertEqual((control["record"], control["image_sha256"]), (record, "ef" * 32))
        self.assertEqual(lost, {"missing": "the game-day judge's exit status was lost, so no rerun confirms the record",
                                "image_sha256": None})
        self.gone(made, 2)

    def test_a_startup_file_named_by_bash_env_does_not_run_in_the_reruns_child(self):
        """A stand-in judge that bash runs, under a BASH_ENV that names a startup file which leaves a mark, prints a
        digest line and ends the shell with exit 2. The rerun's child runs the stand-in alone; the control starts the
        same command with this process's environment, and the startup file's mark, digest line and exit stand."""
        startup, mark, image = self.root / "startup.sh", self.root / "mark", "12" * 32
        startup.write_text(f": > '{mark}'\nprintf 'sha256 {image}\\n'\nexit 2\n")
        with self.stand_in("echo 'the stand-in ran' >&2\nexit 3\n", shell="bash"), \
                mock.patch.dict(os.environ, {"BASH_ENV": str(startup)}):
            again = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
            ran = mark.exists()
            control = subprocess.run(rd.GAMEDAY_COMMAND, stdin=subprocess.DEVNULL, capture_output=True, check=False)
        self.assertEqual(again, {"missing": f"the game-day judge fails on the evidence directory "
                                            f"{str(HELD_EVIDENCE)!r}: exit 3: the stand-in ran", "image_sha256": None})
        self.assertFalse(ran)
        self.assertEqual((control.returncode, control.stdout, mark.exists()), (2, f"sha256 {image}\n".encode(), True))

    def test_a_trace_of_the_launchers_shell_does_not_reach_the_refusal(self):
        """A stand-in judge that bash runs, which passes its arguments to a command, as the launcher passes them to
        the tool, and writes one refusal, under an exported SHELLOPTS of xtrace and an evidence directory whose name
        holds a line feed and then the tool's prefix. The rerun's child takes no SHELLOPTS, so the refusal is the
        stand-in's own line; the control starts the same command with this process's environment, and the shell's
        trace of that argument puts a line with the prefix ahead of the stand-in's."""
        evidence = self.root / "evidence\ngameday-judge: traced"
        evidence.mkdir()
        with self.stand_in(': "$@"\necho \'gameday-judge: the tool refuses; no record written\' >&2\nexit 2\n',
                           shell="bash"), \
                mock.patch.dict(os.environ, {"SHELLOPTS": "xtrace"}):
            again = rd.rerun(str(evidence), LIVE["gamedays"], LIVE["fis"])
            control = subprocess.run((*rd.GAMEDAY_COMMAND, f"--evidence={evidence}"), stdin=subprocess.DEVNULL,
                                     capture_output=True, text=True, check=False)
        self.assertEqual(again, {"missing": f"the game-day judge refuses the evidence directory {str(evidence)!r}: "
                                            "the tool refuses", "image_sha256": None})
        first = rd.REFUSAL_START.search(control.stderr)
        self.assertEqual(control.returncode, 2, control.stderr)
        self.assertTrue(first and control.stderr[first.start():].startswith("gameday-judge: traced"), control.stderr)
        self.assertIn("\ngameday-judge: the tool refuses; no record written\n", control.stderr[first.start():])

    def test_a_rerun_starts_the_binary_of_its_own_build_and_not_the_one_under_target_tools(self):
        """A copy of the launcher in a scratch tree, with stand-ins for rustup, Cargo and rustc. The stand-in Cargo
        leaves a binary that stands in its target directory, as Cargo leaves one whose sources carry older times. The
        shared start runs the binary planted under `target/tools`; the rerun runs the binary of its own build."""
        top, tools = self.root / "top", self.root / "toolchain"
        for directory in (top / "scripts", top / ".github/workflows", tools, self.root / "bin"):
            directory.mkdir(parents=True)
        shutil.copy(ROOT / "scripts/tool.sh", top / "scripts/tool.sh")
        (top / ".github/workflows/agent-checks.yml").write_text('env:\n  STABLE: "1.0.0"\n')

        def judge(path, image, verdict):
            record = json.dumps({"run_status": "COMPLETED", "verdict": verdict, "seal": {"sha256": "a seal"}})
            path.write_text("#!/bin/sh\nfor arg do\n  case $arg in --record=*) record=${arg#--record=} ;; esac\ndone\n"
                            f"printf 'sha256 {image}\\n'\necho '{record}' > \"$record\"\nexit 1\n")
            path.chmod(0o755)

        planted = top / "target/tools/stand-in/debug/kestrike-tools"
        planted.parent.mkdir(parents=True)
        judge(planted, "aa" * 32, "the binary under target/tools")
        judge(self.root / "built", "bb" * 32, "the binary this rerun built")
        stand_ins = {
            self.root / "bin/rustup": "case $1 in\n  show) echo 'Default host: stand-in' ;;\n"
                                      "  toolchain) echo '1.0.0-stand-in' ;;\n"
                                      f"  which) echo '{tools}/cargo' ;;\nesac\n",
            tools / "rustc": "exit 0\n",
            tools / "cargo": "for arg do target=$arg; done\nbinary=$target/stand-in/debug/kestrike-tools\n"
                             "test -e \"$binary\" && exit 0\n"
                             f"mkdir -p \"${{binary%/*}}\" && cp '{self.root}/built' \"$binary\"\n"}
        for path, text in stand_ins.items():
            path.write_text("#!/bin/sh\n" + text)
            path.chmod(0o755)
        launcher = ("bash", str(top / "scripts/tool.sh"))
        written, stood = self.root / "shared-record.json", planted.read_bytes()
        with mock.patch.dict(os.environ, {"PATH": f"{self.root / 'bin'}:{os.environ['PATH']}"}), \
                mock.patch.object(rd, "GAMEDAY_COMMAND", launcher):
            shared = subprocess.run((*launcher, rd.GAMEDAY_TOOL, f"--record={written}"), stdin=subprocess.DEVNULL,
                                    capture_output=True, check=False)
            again = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
        self.assertEqual((shared.returncode, shared.stdout, shared.stderr), (1, b"sha256 " + b"aa" * 32 + b"\n", b""))
        self.assertEqual(json.loads(written.read_text())["verdict"], "the binary under target/tools")
        self.assertEqual((again["image_sha256"], again["record"]["verdict"]),
                         ("bb" * 32, "the binary this rerun built"))
        self.assertEqual(planted.read_bytes(), stood)

    def test_a_umask_that_denies_the_owner_leaves_no_scratch_directory(self):
        if os.geteuid() == 0:
            self.skipTest("root removes a directory of mode 000")
        scratch = self.root / "tmp"
        scratch.mkdir()
        code = ("import importlib.util, json, os, shutil, sys, tempfile\n"
                "spec = importlib.util.spec_from_file_location('readiness', sys.argv[2])\n"
                "rd = importlib.util.module_from_spec(spec)\nspec.loader.exec_module(rd)\n"
                "rd.GAMEDAY_COMMAND = ('sh', '-c', 'stat -c %a \"$2/..\" \"$2\" | tr \"\\\\n\" \" \" >&2; exit 2', 'sh')\n"
                "made, real = [], tempfile.mkdtemp\n"
                "def recorded(*args, **kwargs):\n    made.append(real(*args, **kwargs))\n    return made[-1]\n"
                "tempfile.mkdtemp = recorded\nos.umask(0o777)\n"
                "control = real(prefix='control-', dir=sys.argv[1])\n"
                "try:\n    shutil.rmtree(control)\nexcept PermissionError:\n    print('the control stands')\n"
                "result = rd.rerun(sys.argv[3], None, None)\n"
                "print(json.dumps([result, made, [os.path.lexists(path) for path in made], os.umask(0o777)]))\n")
        done = subprocess.run((sys.executable, "-I", "-c", code, str(scratch), str(ROOT / "scripts/readiness.py"),
                               str(HELD_EVIDENCE)), stdin=subprocess.DEVNULL, capture_output=True, text=True,
                              check=False)
        self.assertEqual(done.returncode, 0, done.stderr)
        stands, result = done.stdout.splitlines()
        self.assertEqual(stands, "the control stands")
        result, (made,), stands, mask = json.loads(result)
        self.assertEqual(result["missing"], f"the game-day judge refuses the evidence directory "
                         f"{str(HELD_EVIDENCE)!r}: 700 700 ")
        self.assertEqual((Path(made).parent, stands, mask), (ROOT / "target", [False], 0o777))
        left = list(scratch.iterdir())
        self.assertEqual([path.name.startswith("control-") for path in left], [True])
        self.assertEqual(left[0].stat().st_mode & 0o777, 0)
        left[0].chmod(0o700)

    def test_the_rerun_reads_its_own_record_past_the_read_limit(self):
        with mock.patch.object(gate, "READ_LIMIT", 64):
            again = rd.rerun(str(HELD_EVIDENCE), LIVE["gamedays"], LIVE["fis"])
            self.assertIn("record", again, again)
            with self.assertRaises(gate.Refusal):
                gate.read_file(HELD_EVIDENCE / "package.json", "the held package")

    def launched(self, catalog_text):
        """(exit code, standard error, record or None) of the launcher's `gameday-judge` over the held fixture with
        `--catalog` naming a new file of `catalog_text`."""
        directory = Path(tempfile.mkdtemp(prefix="catalog-", dir=self.root))
        (directory / "catalog.json").write_text(catalog_text)
        record = directory / "record.json"
        done = subprocess.run((*LAUNCHER, rd.GAMEDAY_TOOL, "--evidence", str(HELD_EVIDENCE), "--record",
                               str(record), "--catalog", str(directory / "catalog.json")), stdin=subprocess.DEVNULL,
                              capture_output=True, check=False)
        return (done.returncode, done.stderr.decode(),
                json.loads(record.read_text()) if os.path.lexists(record) else None)

    def test_a_catalog_is_read_as_readiness_reads_it_and_a_digest_input_it_lacks_is_exit_2(self):
        text = (ROOT / rd.PINS["gamedays_sha256"][0]).read_text()
        raw = text
        for name, value in (("re-enrollment-drain", "100"), ("origin-load", "2.0000000000000001")):
            at = raw.index('"value": ', raw.index(f'"{name}"')) + len('"value": ')
            end = min(raw.index(mark, at) for mark in (",", "\n", "}") if mark in raw[at:])
            raw = raw[:at] + value + raw[end:]
        catalog = rd.parse(raw.encode(), "catalog")
        self.assertEqual(catalog["budgets"]["origin-load"]["value"], 2.0)
        code, stderr, record = self.launched(raw)
        if record is None:
            self.fail(f"the tool refused: {stderr}")
        report, _ = rd.check_gamedays(copy.deepcopy(RECORD), {"packages": {e["id"]: e for e in catalog["entries"]},
                                                              "gamedays": catalog, "fis": LIVE["fis"]})
        self.assertEqual((code, record["catalog_sha256"]), (0, report["GD-2"]["digest"]))
        entry = raw.index('"id": "GD-2"')
        injection = raw.index('   "injection": ', entry)
        lacking = raw[:injection] + raw[raw.index("\n", injection) + 1:]
        self.assertNotIn("injection", package(rd.parse(lacking.encode(), "catalog"), "GD-2"))
        code, stderr, record = self.launched(lacking)
        self.assertEqual((code, record), (2, None), stderr)
        self.assertIn("lack a field the package digest reads", stderr)


def simulation(files):
    """The held package as a simulation whose world runs no origin, provider or reconciler, their files removed."""
    files["package.json"]["kind"] = "simulation"
    files["package.json"]["outside"] = {"origin": "the simulated world runs no origin",
                                         "provider": "it runs no provider", "re-enrollment": "it runs no reconciler"}
    for rel in ("origin.jsonl", "provider.jsonl", "blockers.jsonl"):
        del files[rel]


class GamedayRecords(unittest.TestCase):
    """The grades `gameday_grade` gives the GD-2 items for run records the game-day judge's rerun writes over planted
    copies of its held fixture, under a copy of the committed catalog whose GD-2 budgets are both null, so GD-2 is
    blocked and the fixture's working values bound its rules."""

    blocked = True

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-records-")
        self.root = Path(self.temp.name)
        self.addCleanup(self.temp.cleanup)
        built = mock.patch.object(rd, "GAMEDAY_COMMAND", built_judge())
        built.start()
        self.addCleanup(built.stop)
        self.catalog = copy.deepcopy(LIVE["gamedays"])
        for budget in HOLDING:
            self.catalog["budgets"][budget]["value"] = None

    def record(self, *plants):
        """(the rerun's run record, the directory it judged) for the held fixture with `plants` applied."""
        directory = planted_evidence(self.root, *plants)
        again = rd.rerun(str(directory), self.catalog, LIVE["fis"])
        if "record" not in again:
            self.fail(f"the rerun wrote no record: {again['missing']}")
        return again["record"], directory

    def grade(self, record, source, revision=None):
        """Each GD-2 item's grade for `record`, under the package report `check` builds from the catalog and bound to
        the package bytes of the judged directory `source` and to `revision` (that package's by default), with the
        record's own seal and a rerun that reproduces it, so the grader's rules after the rerun decide."""
        entries = {e["id"]: e for e in self.catalog["entries"]}
        report, _ = rd.check_gamedays(copy.deepcopy(RECORD), {"packages": entries, "gamedays": self.catalog,
                                                              "fis": LIVE["fis"]})
        self.assertEqual(record["catalog_sha256"], report["GD-2"]["digest"])
        package_bytes = (source / "package.json").read_bytes()
        ev = {"record": record, "identity": {"record_sha256": "the rerun's record"},
              "input": {"package_sha256": sha(package_bytes), "catalog_sha256": record["catalog_sha256"],
                        "seal_sha256": record["seal"]["sha256"]},
              "rerun": {"record": copy.deepcopy(record)}}
        revision = revision or json.loads(package_bytes)["revision"]
        return {item: rd.gameday_grade(item, entries["GD-2"], ev, revision, report["GD-2"])
                for item in entries["GD-2"]["items"]}

    def test_the_readiness_grader_reads_the_held_record_by_the_package_state_and_refuses_a_simulation_one(self):
        held, source = self.record()
        blocked = bool(rd.check_gamedays(copy.deepcopy(RECORD), {
            "packages": {e["id"]: e for e in self.catalog["entries"]}, "gamedays": self.catalog,
            "fis": LIVE["fis"]})[0]["GD-2"]["blocked"])
        self.assertEqual(blocked, self.blocked)
        grades = self.grade(held, source)
        self.assertEqual(sorted(grades), ["host-loss-multi-shard-staging", "host-loss-multi-shard-staging-safety"])
        for item, grade in grades.items():
            with self.subTest(item=item):
                self.assertEqual(grade["grade"], "UNVERIFIED" if blocked else "VERIFIED", grade["reason"])
                if blocked:
                    self.assertIn("the committed package is blocked", grade["reason"])
        sim, sim_source = self.record(simulation)
        for item, grade in self.grade(sim, sim_source).items():
            with self.subTest(item=item, mode="simulation"):
                self.assertEqual(grade["grade"], "MISSING", grade["reason"])
        disproven, disproven_source = self.record(lambda files: files["records/receipts.jsonl"].append(
            {"time": 200, "shard": "s2", "principal": "reconciler"}))
        self.assertEqual({g["grade"] for g in self.grade(disproven, disproven_source).values()}, {"FAILED"})
        failed, failed_source = self.record(lambda files: files["injection/roles.json"]["standbys"].pop("h3"))
        self.assertEqual({g["grade"] for g in self.grade(failed, failed_source).values()}, {"MISSING"})
        moved, other = self.record(lambda files: files["package.json"].update(
            revision="0000000000000000000000000000000000000002", date="2026-12-01"))
        self.assertEqual((moved["revision"], moved["date"]), ("0000000000000000000000000000000000000002", "2026-12-01"))
        for item, grade in self.grade(moved, other).items():
            with self.subTest(item=item, revision="other"):
                self.assertEqual(grade["grade"], "UNVERIFIED" if blocked else "VERIFIED", grade["reason"])
        self.assertEqual({g["grade"] for g in self.grade(moved, other, held["revision"]).values()}, {"STALE"})
        noted = planted_evidence(self.root, lambda files: files["package.json"].update(note="another synthetic fixture"))
        for item, grade in self.grade(held, noted).items():
            with self.subTest(item=item, package="another"):
                self.assertEqual(grade["grade"], "UNVERIFIED")
                self.assertIn("another filled package", grade["reason"])


class GamedayRecordsUnderSetCatalog(GamedayRecords):
    """Every case of `GamedayRecords` under a catalog copy whose GD-2 has both budgets set to values other than the
    fixture's working values, its prerequisites met and a runbook named."""

    blocked = False

    def setUp(self):
        super().setUp()
        for budget, value in HOLDING.items():
            self.catalog["budgets"][budget]["value"] = value
        gd2 = package(self.catalog, "GD-2")
        gd2["prerequisites"] = [p.replace(": " + rd.TBD, ": met in the operator file") for p in gd2["prerequisites"]]
        gd2["runbooks"] = ["host-loss"]


class Adapters(unittest.TestCase):
    """The real owning-judge adapters over files in a temp directory, with a stub hardware lane where a case needs
    the lane to refuse."""

    def setUp(self):
        deferred = mock.patch.dict(rd.DEFERRED, clear=True)
        deferred.start()
        self.addCleanup(deferred.stop)
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-adapters-")
        self.root = Path(self.temp.name)
        self.judges = rd.Judges(LIVE, gate.lane_module())

    def tearDown(self):
        self.temp.cleanup()

    def write(self, name, value):
        path = self.root / name
        path.write_text(json.dumps(value))
        return str(path)

    def test_the_rerun_adapter_judges_the_named_directory_and_keeps_the_output_out_of_it(self):
        evidence = evidence_copy(self.root)
        result = self.judges.rerun(str(evidence))
        # The committed catalog leaves GD-2's budgets null, so the fixture's working values bound its rules.
        self.assertEqual((result["record"]["verdict"], result["identity"]["seal_sha256"]),
                         ("HELD", sha((evidence / "injection/collected.json").read_bytes())))
        with self.assertRaises(rd.Refusal) as caught:
            rd.guard_output(str(evidence / "receipt.json"), self.judges)
        self.assertIn("names evidence this run read", str(caught.exception))
        rd.guard_output(str(self.root / "receipt.json"), self.judges)
        self.assertEqual(self.judges.rerun(None), rd.rerun(None, LIVE["gamedays"], LIVE["fis"]))
        self.assertIn("is absent", self.judges.rerun(str(self.root / "absent"))["missing"])

    def test_a_run_record_is_parsed_with_its_digest_and_date(self):
        path = self.write("gd.json", {"id": "GD-9", "date": "2026-11-20"})
        result = self.judges.gameday(path)
        self.assertEqual(result["record"], {"id": "GD-9", "date": "2026-11-20"})
        self.assertEqual(result["identity"]["date"], "2026-11-20")
        self.assertEqual(result["identity"]["record_sha256"], hashlib.sha256(Path(path).read_bytes()).hexdigest())
        with self.assertRaises(rd.Refusal):
            self.judges.gameday(self.write("list.json", []))

    def test_a_rehearsal_record_is_hashed_from_its_bytes_whatever_they_hold(self):
        record = self.root / "rehearsal.txt"
        record.write_bytes(b"Walked RB-hold-device on 2026-11-21.\n\xff")
        self.assertEqual(self.judges.rehearsal(str(record)),
                         {"record_sha256": hashlib.sha256(record.read_bytes()).hexdigest()})
        with self.assertRaises(rd.Refusal) as caught:
            rd.guard_output(str(record), self.judges)
        self.assertIn("names evidence this run read", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.rehearsal("d" * 64)
        self.assertIn("is unreadable", str(caught.exception))

    def test_a_fault_injection_episode_binds_to_its_lane_receipt(self):
        def receipt(**fields):
            return {"envelope": EPISODE_ENVELOPE, "fis": {"profile": "fis-pause", "episode": "ep-1",
                                                         "status": "COMPLETED", "verdict": "HELD", **fields}}
        episode = self.write("e.json", receipt())
        other = self.write("l.json", {"hardware": {"episode": "ep-2", "revision": REV}})
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-pause", {"episode": episode, "lane": other}, REV)
        self.assertIn("not the fault-injection episode 'ep-1'", str(caught.exception))
        hardware = {"episode": "ep-1", "revision": REV, "profile": "fis-read", "role": "owner"}
        lane = self.write("m.json", {"envelope": LANE_ENVELOPE, "hardware": hardware})
        for other in ({"hardware": hardware}, {"envelope": LANE_ENVELOPE, "hardware": {**hardware, "role": "client"}},
                      {"envelope": LANE_ENVELOPE, "hardware": {**hardware, "profile": "fis-stop"}}):
            with self.assertRaises(rd.Refusal) as caught:
                self.judges.fis("fis-pause", {"episode": episode, "lane": self.write("o.json", other)}, REV)
            self.assertIn("no hardware lane receipt of profile fis-read role owner", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-read-latency", {"episode": episode, "lane": lane}, REV)
        self.assertIn("the episode receipt is profile 'fis-pause', not fis-read-latency", str(caught.exception))
        unnamed = self.write("u.json", receipt(episode=""))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-pause", {"episode": unnamed, "lane": self.write("n.json", {
                "envelope": LANE_ENVELOPE, "hardware": {**hardware, "episode": ""}})}, REV)
        self.assertIn("the lane receipt is episode '', not the fault-injection episode ''", str(caught.exception))
        for field in ("profile", "episode", "status", "verdict"):
            unstated = receipt()
            unstated["fis"].pop(field)
            with self.assertRaises(rd.Refusal, msg=field) as caught:
                self.judges.fis("fis-pause", {"episode": self.write("s.json", unstated), "lane": lane}, REV)
            self.assertIn("with a text profile, episode, status and verdict", str(caught.exception))
        result = self.judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV)
        self.assertTrue(result["reasons"])
        self.assertEqual(result["drift"][0], "the episode ran None, not the pinned profile's 'aws:ebs:pause-volume-io'")
        self.assertEqual(result["identity"], {"episode_sha256": hashlib.sha256(Path(episode).read_bytes()).hexdigest(),
                                              "lane_sha256": hashlib.sha256(Path(lane).read_bytes()).hexdigest()})
        pinned = LIVE["fis"]["profiles"]["fis-pause"]
        bound = {"action": pinned["action"], "timeouts": {"test_timeout_io_us": pinned["timeout_io_us"]},
                 "profile_sha256": PAUSE}
        self.assertEqual(self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**bound)),
                                                       "lane": lane}, REV)["drift"], [])
        for changes, why in (({"timeouts": {"test_timeout_io_us": 1}}, "test timeout is 1 us"),
                             ({"profile_sha256": "0" * 64}, "ran profile definition " + "0" * 64),
                             ({"fis_profiles_sha256": "0" * 64},
                              f"ran under fault-injection manifest {'0' * 64}, not the pinned {FIS_MANIFEST}")):
            drift = self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**{**bound, **changes})),
                                                  "lane": lane}, REV)["drift"]
            self.assertEqual(len(drift), 1)
            self.assertIn(why, drift[0])
        moved = self.write("mm.json", {"envelope": LANE_ENVELOPE,
                                       "hardware": {**hardware, "manifest_sha256": "0" * 64}})
        drift = self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**bound)), "lane": moved},
                                REV)["drift"]
        self.assertEqual(drift, [f"the lane receipt ran under manifest {'0' * 64}, not the pinned "
                                 f"{hashlib.sha256(LIVE['files']['hardware_profiles_sha256']).hexdigest()}"])
        pinned_lane = self.write("pm.json", {"envelope": LANE_ENVELOPE, "hardware": {
            **hardware, "manifest_sha256": sha(LIVE["files"]["hardware_profiles_sha256"])}})
        self.assertEqual(self.judges.fis("fis-pause", {"episode": self.write("p.json", receipt(**bound)),
                                                       "lane": pinned_lane}, REV)["drift"], [])
        duplicated = self.root / "dup.json"
        duplicated.write_bytes(b'{"envelope": {"version": 1, "section": "fis"}, "fis": {"verdict": "DISPROVEN", '
                               b'"verdict": "HELD"}}')
        with self.assertRaises(rd.FAULTS):
            self.judges.fis("fis-pause", {"episode": str(duplicated), "lane": lane}, REV)
        for bad in ({"fis": receipt()["fis"]}, {**receipt(), "envelope": {"version": 2, "section": "fis"}},
                    receipt(verdict=["HELD"]), ["envelope", "fis"]):
            with self.assertRaises(rd.Refusal):
                self.judges.fis("fis-pause", {"episode": self.write("b.json", bad), "lane": lane}, REV)
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.fis("fis-pause", {"episode": episode, "lane": self.write("t.json", {
                "envelope": LANE_ENVELOPE, "hardware": ["episode", "revision"]})}, REV)
        self.assertIn("the lane receipt is episode None, not the fault-injection episode 'ep-1'",
                      str(caught.exception))
        invalid = self.write("i.json", receipt(status="NOT_STARTED", verdict="INVALID"))
        result = self.judges.fis("fis-pause", {"episode": invalid, "lane": None}, REV)
        self.assertEqual(rd.fis_grade(result, REV)["grade"], "MISSING")
        with self.assertRaises(rd.Refusal):
            self.judges.fis("fis-pause", {"episode": episode, "lane": None}, REV)

    def test_a_held_episode_bound_to_its_lane_receipt_verifies_through_the_adapter(self):
        real = gate.lane_module()
        manifest = sha(LIVE["files"]["hardware_profiles_sha256"])
        pinned = LIVE["fis"]["profiles"]["fis-pause"]
        calls = []

        class Lane:
            """The hardware lane with a profile judge that credits every receipt and records what it was asked."""
            Stop, ENVELOPE = real.Stop, real.ENVELOPE
            check_manifest, registry_rows = staticmethod(real.check_manifest), staticmethod(real.registry_rows)

            @staticmethod
            def judge_profile(platforms, name, profile, receipts, manifest_sha256, revision):
                calls.append((name, profile, receipts, manifest_sha256, revision))
                return True, []

        judges = rd.Judges(LIVE, Lane)

        def lane_receipt(cases):
            return {"envelope": LANE_ENVELOPE, "hardware": {"episode": "ep-1", "revision": REV, "profile": "fis-read",
                                                            "role": "owner", "manifest_sha256": manifest,
                                                            "cases": cases}}

        receipt = lane_receipt([{"observed": WITNESSED}])
        held = {"profile": "fis-pause", "episode": "ep-1", "status": "COMPLETED", "verdict": "HELD",
                "release_proof": True, "action": pinned["action"],
                "timeouts": {"test_timeout_io_us": pinned["timeout_io_us"]}, "profile_sha256": PAUSE,
                "fis_profiles_sha256": FIS_MANIFEST, "hardware_manifest": {"sha256": manifest},
                "effect_window": WINDOW}

        def judged_episode(changes=None, revision=REV, cases=None):
            lane = self.write("l.json", receipt if cases is None else lane_receipt(cases))
            episode = self.write("e.json", {"envelope": EPISODE_ENVELOPE, "fis": {
                **held, "lane_receipt_sha256": sha(Path(lane).read_bytes()), **(changes or {})}})
            return rd.fis_grade(judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV), revision)

        self.assertEqual(judged_episode()["grade"], "VERIFIED")
        profiles = real.check_manifest(rd.parse(LIVE["files"]["hardware_profiles_sha256"], "hardware manifest"))[1]
        self.assertEqual(calls[0], ("fis-read", profiles["fis-read"], [receipt], manifest, REV))
        self.assertEqual(judged_episode(revision="d" * 40)["grade"], "STALE")
        for changes in ({"lane_receipt_sha256": "0" * 64}, {"hardware_manifest": {"sha256": "0" * 64}},
                        {"profile_sha256": None}, {"fis_profiles_sha256": None}, {"release_proof": False}):
            self.assertEqual(judged_episode(changes)["grade"], "UNVERIFIED", changes)
        # An episode run under another manifest file than the pinned one reads STALE though its profile row is the
        # pinned row: the controller admits targets by the file's top-level fields.
        relaxed = judged_episode({"fis_profiles_sha256": "0" * 64})
        self.assertEqual((relaxed["grade"], relaxed["reason"]), (
            "STALE", f"the episode ran under fault-injection manifest {'0' * 64}, not the pinned {FIS_MANIFEST}"))
        other = judged_episode({"action": "aws:ebs:volume-io-latency"})
        self.assertEqual((other["grade"], other["reason"]), (
            "STALE", "the episode ran 'aws:ebs:volume-io-latency', not the pinned profile's 'aws:ebs:pause-volume-io'"))

    def test_a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses(self):
        real = gate.lane_module()
        manifest = sha(LIVE["files"]["hardware_profiles_sha256"])
        pinned = LIVE["fis"]["profiles"]["fis-pause"]

        class Lane:
            """The hardware lane with a profile judge that credits every receipt."""
            Stop, ENVELOPE = real.Stop, real.ENVELOPE
            check_manifest, registry_rows = staticmethod(real.check_manifest), staticmethod(real.registry_rows)
            judge_profile = staticmethod(lambda *args: (True, []))

        judges = rd.Judges(LIVE, Lane)
        held = {"profile": "fis-pause", "episode": "ep-1", "status": "COMPLETED", "verdict": "HELD",
                "release_proof": True, "action": pinned["action"],
                "timeouts": {"test_timeout_io_us": pinned["timeout_io_us"]}, "profile_sha256": PAUSE,
                "fis_profiles_sha256": FIS_MANIFEST, "hardware_manifest": {"sha256": manifest},
                "effect_window": WINDOW}
        stopped = {"status": "HALTED", "abort": "stopped", "stop_under_fault": 5, "effect_window": {**WINDOW,
                                                                                                   "end_ordinal": 6}}
        stop = [observed("timeout", 3, 2), observed("stop", 5, 2)]

        def grade(changes=None, cases=({"observed": WITNESSED},)):
            lane = self.write("l.json", {"envelope": LANE_ENVELOPE, "hardware": {
                "episode": "ep-1", "revision": REV, "profile": "fis-read", "role": "owner",
                "manifest_sha256": manifest, "cases": cases}})
            episode = self.write("e.json", {"envelope": EPISODE_ENVELOPE, "fis": {
                **held, "lane_receipt_sha256": sha(Path(lane).read_bytes()), **(changes or {})}})
            return rd.fis_grade(judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV), REV)["grade"]

        def events(*each):
            return ({"observed": list(each)},)

        self.assertEqual(grade(), "VERIFIED")
        self.assertEqual(grade(stopped, events(*stop)), "VERIFIED")
        # The window an episode names is checked against the controller marks the lane recorded with each event, so
        # a rewritten ordinal, an event before its mark and an event the receipt lacks each withhold the grade.
        refused = {
            "both ordinals rewritten to 0": ({"effect_window": {"start_ordinal": 0, "end_ordinal": 0}}, None),
            "a start one below its mark": ({"effect_window": {**WINDOW, "start_ordinal": 1}}, None),
            "an end one past its mark": ({"effect_window": {**WINDOW, "end_ordinal": 5}}, None),
            "an end at the start mark": ({"effect_window": {"start_ordinal": 2, "end_ordinal": 2}},
                                         events(observed("timeout", 3, 2), observed("restored", 5, 2))),
            "restored before the fault ended": (None, events(observed("timeout", 3, 2), observed("restored", 5, 2))),
            "no restored bytes": (None, events(observed("timeout", 3, 2))),
            "no timeout": (None, events(observed("restored", 5, 4))),
            "a timeout before the fault started": (None, events(observed("timeout", 1, None),
                                                                observed("restored", 5, 4))),
            "events naming no controller mark": (None, events(observed("timeout", 3, None),
                                                              observed("restored", 5, None))),
            "no mark and no window": ({"effect_window": None}, events(observed("timeout", 3, None),
                                                                      observed("restored", 5, None))),
            "no window": ({"effect_window": None}, None),
            "a window of another type": ({"effect_window": [2, 4]}, None),
            "ordinals of another type": ({"effect_window": {"start_ordinal": "2", "end_ordinal": True}}, None),
            "events of another kind": (None, events(*({**e, "kind": "ready"} for e in WITNESSED))),
            "no observed events": (None, ({},)),
            "no cases": (None, []),
            "cases of another type": (None, 5),
            "an event of another type": (None, events("timeout", "restored")),
            "a frontier of another type": (None, events(*({**e, "after": 2} for e in WITNESSED))),
            "an event ordinal of another type": (None, events(observed("timeout", "3", 2),
                                                              observed("restored", 5, 4))),
            "a stop at another ordinal": ({**stopped, "stop_under_fault": 4}, events(*stop)),
            "a stop after the fault ended": (stopped, events(observed("timeout", 3, 2), observed("stop", 5, 6))),
            "a stop before the timeout": ({**stopped, "stop_under_fault": 3},
                                          events(observed("stop", 3, 2), observed("timeout", 5, 2))),
            "a stop the receipt lacks": (stopped, events(observed("timeout", 3, 2))),
        }
        for name, (changes, cases) in refused.items():
            self.assertEqual(grade(changes, *([] if cases is None else [cases])), "UNVERIFIED", name)

    def test_a_lane_receipt_of_another_revision_is_hashed_and_not_credited(self):
        (self.root / "lane").mkdir()
        (self.root / "lane" / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        before = sorted(p.name for p in (self.root / "lane").iterdir())
        result = self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        self.assertEqual((result["revision"], result["obligations"]), ("d" * 40, []))
        self.assertEqual(len(result["receipt_sha256"]), 64)
        self.assertEqual(sorted(p.name for p in (self.root / "lane").iterdir()), before)
        route = item(RECORD, "route-monotonic")
        self.assertEqual(route["source"], "record:client-route-high-water")
        grade = rd.source_grade(route, RECORD, LIVE, {"lanes": {("workspace", None): result}}, REV)
        self.assertEqual((grade["grade"], grade["identity"]["receipt_sha256"]), ("STALE", result["receipt_sha256"]))

    def test_a_lane_receipt_of_the_revision_is_credited_by_the_acceptance_lane_runner_and_keeps_its_revision(self):
        (self.root / "lane").mkdir()
        (self.root / "lane" / "receipt.json").write_text(json.dumps({"revision": REV}))
        credit = {"obligations": ["client-route-high-water"], "refusals": [], "receipt_sha256": "3" * 64,
                  "judge_sha256": "4" * 64}
        with mock.patch.object(self.judges.acc, "lane", return_value=dict(credit)) as runner:
            result = self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        self.assertEqual(runner.call_args.args, ("workspace", None, str(self.root / "lane"), REV))
        self.assertEqual(result, {**credit, "revision": REV})
        grade = rd.source_grade(item(RECORD, "route-monotonic"), RECORD, LIVE,
                                {"lanes": {("workspace", None): result}}, REV)
        self.assertEqual(grade["grade"], "VERIFIED")

    def test_a_lane_tree_with_a_link_or_a_receipt_naming_no_revision_is_refused(self):
        (self.root / "lane").mkdir()
        (self.root / "outside.json").write_text(json.dumps({"revision": "d" * 40}))
        (self.root / "lane" / "receipt.json").symlink_to(self.root / "outside.json")
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        self.assertIn("a symbolic link or special file", str(caught.exception))
        self.assertEqual(self.judges.seen, {})
        (self.root / "lane" / "receipt.json").unlink()
        for receipt in ([], {"revision": None}):
            (self.root / "lane" / "receipt.json").write_text(json.dumps(receipt))
            with self.assertRaises(rd.Refusal):
                self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        (self.root / "lane" / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        (self.root / "elsewhere").mkdir()
        for name, plant in (("linked", lambda path: path.symlink_to(self.root / "elsewhere")), ("pipe", os.mkfifo)):
            plant(self.root / "lane" / name)
            with self.assertRaises(rd.Refusal) as caught:
                self.judges.lane("workspace", None, str(self.root / "lane"), REV)
            self.assertIn(f"holds {name!r}, a symbolic link or special file", str(caught.exception))
            (self.root / "lane" / name).unlink()
        self.assertEqual(self.judges.lane("workspace", None, str(self.root / "lane"), REV)["revision"], "d" * 40)
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.lane("workspace", None, str(self.root / "outside.json"), REV)
        self.assertIn("is no directory", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            self.judges.lane("workspace", None, "lane\x00evidence", REV)
        self.assertIn("does not resolve", str(caught.exception))

    def test_a_lane_path_that_loops_or_a_tree_that_cannot_be_listed_is_refused(self):
        (self.root / "loop").symlink_to(self.root / "loop")
        with self.assertRaises(rd.Refusal):
            self.judges.lane("workspace", None, str(self.root / "loop"), REV)
        tree = self.root / "lane"
        (tree / "sealed").mkdir(parents=True)
        (tree / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        if os.geteuid() == 0:
            self.skipTest("root lists a directory of mode 000")
        (tree / "sealed").chmod(0)
        try:
            with self.assertRaises(rd.Refusal) as caught:
                self.judges.lane("workspace", None, str(tree), REV)
        finally:
            (tree / "sealed").chmod(0o700)
        self.assertIn("cannot be listed", str(caught.exception))
        self.assertEqual(self.judges.seen, {})

    def test_a_lane_path_of_the_acceptance_inputs_that_loops_is_refused_evidence_and_the_receipt_is_built(self):
        loop = self.root / "loop"
        loop.symlink_to(loop)
        try:
            loop.resolve()
        except RuntimeError:
            looping = [{"job": "workspace", "module": None, "evidence": str(loop)}]
        else:
            looping = None
        for lanes in (5, looping):
            if lanes is None:
                self.skipTest("this Python resolves a symbolic link loop to itself, which the lane runner judges")
            acceptance = self.write("acc.json", {"revision": REV, "lanes": lanes})
            receipt = rd.judge(RECORD, {"revision": REV, "acceptance": acceptance}, LIVE, self.judges, "a" * 64,
                               "b" * 64)
            refused = receipt["evidence"]["acceptance"]
            self.assertTrue(refused["refused"].startswith("refused: Refusal: "), refused)
            self.assertEqual(refused["read"], {acceptance: sha(Path(acceptance).read_bytes())})
            self.assertEqual(receipt["items"]["host-loss-safety"]["grade"], "UNVERIFIED")
            self.assertEqual(receipt["recommended_verdict"], "NOT READY")

    def test_the_episode_is_judged_under_the_pinned_manifest_bytes_the_hardware_lane_checks(self):
        real = gate.lane_module()

        class Lane:
            Stop, ENVELOPE = real.Stop, real.ENVELOPE

            def __init__(self, refuse=None):
                self.refuse, self.checked = refuse, 0

            def read_judged_manifest(self, path):
                raise AssertionError("the manifest was read again")

            def check_manifest(self, document):
                self.checked += 1
                if self.refuse == "manifest":
                    raise real.Stop(real.REJECTED, "malformed hardware manifest: x")
                return real.check_manifest(document)

            def registry_rows(self, profiles):
                if self.refuse == "registry":
                    raise real.Stop(real.REJECTED, "the registry differs")
                return real.registry_rows(profiles)

            def judge_profile(self, *args):
                return real.judge_profile(*args)

        episode = self.write("e.json", {"envelope": EPISODE_ENVELOPE, "fis": {
            "profile": "fis-pause", "episode": "ep-1", "status": "COMPLETED", "verdict": "HELD"}})
        lane = self.write("l.json", {"envelope": LANE_ENVELOPE, "hardware": {
            "episode": "ep-1", "revision": REV, "profile": "fis-read", "role": "owner"}})
        for refuse in ("manifest", "registry"):
            judges = rd.Judges(LIVE, Lane(refuse))
            for _ in range(2):
                with self.assertRaises(rd.Refusal) as caught:
                    judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV)
                self.assertIn("the hardware lane refuses its manifest", str(caught.exception))
                self.assertEqual(set(judges.seen), {episode, lane})
        stub = Lane()
        judges = rd.Judges(LIVE, stub)
        for _ in range(2):
            judges.fis("fis-pause", {"episode": episode, "lane": lane}, REV)
        self.assertEqual(stub.checked, 1)

    def test_a_run_record_with_a_repeated_key_or_a_field_off_its_type_is_refused(self):
        path = self.root / "dup.json"
        path.write_bytes(b'{"id": "GD-9", "verdict": "DISPROVEN", "verdict": "HELD"}')
        with self.assertRaises(rd.FAULTS) as caught:
            self.judges.gameday(str(path))
        self.assertIn("repeats an object key", str(caught.exception))
        for field in ("id", "mode", "revision", "run_status", "verdict", "package_sha256", "catalog_sha256",
                      "executor", "author"):
            with self.assertRaises(rd.Refusal, msg=field) as caught:
                self.judges.gameday(self.write("typed.json", {"id": "GD-9", field: ["HELD"]}))
            self.assertIn(f"the game-day run record's ['{field}'] are not text", str(caught.exception))

    def test_the_real_acceptance_and_hit_gate_judges_grade_a_bare_input(self):
        path = self.write("acc.json", {"revision": REV})
        accepted = self.judges.acceptance(path)
        self.assertEqual((accepted["revision"], accepted["identity"]["accepted"]), (REV, False))
        self.assertEqual(accepted["identity"], {"inputs_sha256": sha(Path(path).read_bytes()), "accepted": False,
                                                "receipt_sha256": mf.canonical(accepted["receipt"])})
        cell = rd.acceptance_cell(accepted, "host-loss", "safety", "simulation", REV)
        self.assertEqual(cell["grade"], "MISSING")
        path = self.write("hit.json", {"campaign": "hit-gate-x", "main": "a" * 40, "candidate": REV, "runs": []})
        campaign = self.judges.hit_gate(path)
        self.assertEqual(campaign["identity"], {"campaign_sha256": sha(Path(path).read_bytes()),
                                                "receipt_sha256": mf.canonical(campaign["receipt"])})
        self.assertEqual(campaign["receipt"]["verdict"], "handoff")
        self.assertEqual(rd.hit_grade(campaign, REV, "publish")["grade"], "UNVERIFIED")
        self.assertIn("handoff", campaign["receipt"])

    def test_an_output_naming_a_file_or_a_lane_tree_a_judge_read_is_refused(self):
        record = self.write("gd.json", {"id": "GD-9"})
        for name in ("lane", "nested"):
            (self.root / name).mkdir()
            (self.root / name / "receipt.json").write_text(json.dumps({"revision": "d" * 40}))
        acceptance = self.write("acc.json", {"revision": REV, "lanes": [
            5, {"job": "workspace", "module": None}, {"job": "workspace", "module": None, "evidence": None},
            {"job": "workspace", "module": None, "evidence": str(self.root / "nested")}]})
        free = str(self.root / "receipt.json")
        rd.guard_output(free, self.judges)
        self.judges.gameday(record)
        self.judges.lane("workspace", None, str(self.root / "lane"), REV)
        with mock.patch.object(rd.acc, "judge", return_value={"revision": REV, "accepted": False}):
            self.judges.acceptance(acceptance)
        rd.guard_output(free, self.judges)
        for output in (record, acceptance, str(self.root / "lane" / "out.json"),
                       str(self.root / "lane" / "deep" / "out.json"), str(self.root / "nested" / "out.json"),
                       str(self.root / "lane" / "receipt.json")):
            with self.assertRaises(rd.Refusal, msg=output) as caught:
                rd.guard_output(output, self.judges)
            self.assertIn("names evidence this run read", str(caught.exception))
        with self.assertRaises(rd.Refusal) as caught:
            rd.guard_output("receipt\x00.json", self.judges)
        self.assertIn("does not resolve", str(caught.exception))
        # A file no adapter recorded, as one a campaign names in turn is, a directory and a dangling link each
        # exist at their path, so none can be the output; the path beside them holds no entry and is admitted.
        samples, dangling = self.root / "samples.jsonl", self.root / "dangling.json"
        samples.write_text("{}\n")
        dangling.symlink_to(self.root / "absent.json")
        (self.root / "evidence").mkdir()
        for output in (samples, dangling, self.root / "evidence"):
            with self.assertRaises(rd.Refusal, msg=output) as caught:
                rd.guard_output(str(output), self.judges)
            self.assertIn("names an existing entry", str(caught.exception))
        self.assertEqual(samples.read_text(), "{}\n")
        rd.guard_output(free, self.judges)

    def test_an_output_naming_a_committed_input_or_a_file_the_acceptance_inputs_name_is_refused(self):
        named = {key: str(self.root / f"{key}.json") for key in ("package", "comparison", "sizing")}
        acceptance = self.write("acc.json", {"revision": REV, "packages": {"host-loss": named["package"]},
                                             "comparisons": {"host-loss": named["comparison"]},
                                             "sizing": named["sizing"]})
        # Pin INPUT_KEYS so each new key prompts a check for evidence paths that `guard_output` must protect.
        self.assertEqual(rd.acc.INPUT_KEYS, {"revision", "lanes", "packages", "comparisons", "sizing"})
        with mock.patch.object(rd.acc, "judge", return_value={"revision": REV, "accepted": False}):
            self.judges.acceptance(acceptance)
        committed = [*(ROOT / path for path, _ in rd.PINS.values()), ROOT / "scripts/readiness.py",
                     *(ROOT / "scripts" / name for name in rd.OWNING)]
        for output in (*named.values(), *map(str, committed)):
            with self.assertRaises(rd.Refusal, msg=output) as caught:
                rd.guard_output(output, self.judges)
            self.assertIn("names evidence this run read", str(caught.exception))
        rd.guard_output(str(self.root / "receipt.json"), self.judges)

    def test_acceptance_inputs_naming_files_off_their_type_reach_the_acceptance_judge(self):
        for named in ({"packages": 5, "comparisons": ["c.json"], "sizing": 5},
                      {"packages": {"host-loss": 5}, "comparisons": {"host-loss": None}, "sizing": None}):
            acceptance = self.write("acc.json", {"revision": REV, **named})
            with mock.patch.object(rd.acc, "judge", return_value={"revision": REV, "accepted": False}) as judge:
                self.judges.acceptance(acceptance)
            self.assertEqual(judge.call_args.args[1], {"revision": REV, **named})
            self.assertEqual(self.judges.opened, {Path(acceptance).resolve()})
        for named in ({"sizing": "sizing\x00.json"}, {"packages": {"host-loss": "package\x00.json"}}):
            with mock.patch.object(rd.acc, "judge", side_effect=AssertionError("acceptance judge ran")), \
                    self.assertRaises(rd.Refusal) as caught:
                self.judges.acceptance(self.write("acc.json", {"revision": REV, **named}))
            self.assertIn("does not resolve", str(caught.exception))


class Command(unittest.TestCase):
    def main(self, *argv, checkout=REV, modified=()):
        """The command's status, output and error text, run as from a checkout at commit `checkout` whose tracked
        files `modified` differ from it."""
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err), \
                mock.patch.object(rd, "checkout_commit", return_value=checkout), \
                mock.patch.object(rd, "modified_files", return_value=list(modified)):
            status = rd.main(list(argv))
        return status, out.getvalue(), err.getvalue()

    def test_judge_refuses_a_checkout_with_a_tracked_file_that_differs_from_its_commit(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            inputs, output = Path(temp) / "inputs.json", Path(temp) / "receipt.json"
            inputs.write_text(json.dumps({"revision": REV}))
            # A checker the lane's child process loads, modified at the right commit, is named by no digest.
            with mock.patch.object(rd, "judge") as judge:
                status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(output),
                                             modified=["scripts/judge-kani.py"])
            self.assertEqual((status, out, judge.call_count, output.exists()), (2, "", 0, False))
            self.assertIn("readiness: refused: ", err)
            self.assertIn("scripts/judge-kani.py", err)
            # `check` judges no revision and reads no tree state.
            with mock.patch.object(rd, "modified_files", side_effect=AssertionError("check read the tree")), \
                    redirect_stdout(io.StringIO()):
                self.assertEqual(rd.main(["check"]), 0)

            def git(*args):
                subprocess.run(["git", "-C", temp, "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                                *args], capture_output=True, check=True)

            # The tree state is git's: an untracked file is admitted, and a tracked file edited in the working tree
            # or in the index is listed.
            tracked = Path(temp) / "tracked.txt"
            tracked.write_text("committed\n")
            git("init", "--quiet")
            git("add", "tracked.txt")
            git("commit", "--quiet", "-m", "one")
            self.assertEqual(rd.modified_files(Path(temp)), [])
            tracked.write_text("edited\n")
            self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"])
            git("add", "tracked.txt")
            self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"])
            # A file git is told to leave out of its comparison is listed whatever its bytes: the two index flags
            # hide an edit from `git status`.
            git("commit", "--quiet", "-m", "two")
            self.assertEqual(rd.modified_files(Path(temp)), [])
            for flag, clear in (("--assume-unchanged", "--no-assume-unchanged"),
                                ("--skip-worktree", "--no-skip-worktree")):
                git("update-index", flag, "tracked.txt")
                self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"], flag)
                tracked.write_text(f"edited under {flag}\n")
                self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"], flag)
                git("update-index", clear, "tracked.txt")
                git("commit", "--quiet", "-am", flag)
                self.assertEqual(rd.modified_files(Path(temp)), [], flag)
            with self.assertRaises(rd.Refusal) as caught:
                rd.modified_files(Path(temp) / "absent")
            self.assertIn("cannot be read: git status exited 128: ", str(caught.exception))
            self.assertIn(str(Path(temp) / "absent"), str(caught.exception))
            # Calling libc.signal directly leaves Python's recorded SIGCHLD handler unchanged. The kernel then
            # discards git's exit status because SIG_IGN is the active SIGCHLD disposition.
            tracked.write_text("edited again\n")
            libc = ctypes.CDLL(None)
            libc.signal.restype, libc.signal.argtypes = ctypes.c_void_p, (ctypes.c_int, ctypes.c_void_p)
            self.assertEqual(rd.modified_files(Path(temp)), ["tracked.txt"])
            undecodable = os.path.join(os.fsencode(temp), b"\xff")
            Path(os.fsdecode(undecodable)).write_bytes(b"committed")
            git("config", "core.quotePath", "false")
            git("add", "--all")
            git("commit", "--quiet", "-m", "a name off UTF-8")
            Path(os.fsdecode(undecodable)).write_bytes(b"edited")
            previous = signal.getsignal(signal.SIGCHLD)
            libc.signal(signal.SIGCHLD, 1)
            try:
                with self.assertRaises(rd.Refusal) as caught:
                    rd.modified_files(Path(temp))
            finally:
                signal.signal(signal.SIGCHLD, previous)
            self.assertEqual(str(caught.exception), "the checkout's state cannot be read: the exit status of git "
                             "status was lost")

    def test_a_wait_that_raises_ends_the_git_child_before_the_error_goes_on(self):
        """A stand-in git that closes its two streams and sleeps. An interrupt of the wait for it, and an interrupt of
        the read of its streams, each end the child before the interrupt goes on."""
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            stand_in = Path(temp) / "git"
            stand_in.write_text(f"#!/bin/sh\nexec {shutil.which('sleep')} 600 >/dev/null 2>&1\n")
            stand_in.chmod(0o755)
            started, calls, real_popen, real_wait = [], [], subprocess.Popen, os.waitpid

            def popen(*args, **kwargs):
                started.append(real_popen(*args, **kwargs))
                return started[-1]

            def waitpid(pid, options):
                calls.append(pid)
                if len(calls) == 1:
                    raise KeyboardInterrupt
                return real_wait(pid, options)

            try:
                with mock.patch.dict(os.environ, {"PATH": f"{temp}:{os.environ['PATH']}"}), \
                        mock.patch.object(subprocess, "Popen", popen), mock.patch.object(os, "waitpid", waitpid), \
                        self.assertRaises(KeyboardInterrupt):
                    rd.modified_files(Path(temp))
                child, = started
                self.assertEqual((calls[0], child.returncode), (child.pid, -signal.SIGKILL))
                with mock.patch.dict(os.environ, {"PATH": f"{temp}:{os.environ['PATH']}"}), \
                        mock.patch.object(subprocess, "Popen", popen), \
                        mock.patch.object(rd, "drained", side_effect=KeyboardInterrupt), \
                        self.assertRaises(KeyboardInterrupt):
                    rd.modified_files(Path(temp))
                self.assertEqual([child.returncode for child in started], [-signal.SIGKILL] * 2)
            finally:
                for child in started:
                    if child.returncode is None:
                        child.kill()
                        child.wait()

    def test_a_checkout_is_read_under_a_file_size_limit_of_zero_bytes(self):
        """A child of this case loads the script, sets the size limit of the files it and its children write to zero
        bytes and reads a checkout: git's listing reaches it through pipes, so a clean checkout reads as clean, and
        the same checkout with an edited file names that file."""
        script = ("import importlib.util, json, resource, sys\nfrom pathlib import Path\n"
                  "spec = importlib.util.spec_from_file_location('readiness', sys.argv[1])\n"
                  "rd = importlib.util.module_from_spec(spec)\nspec.loader.exec_module(rd)\n"
                  "resource.setrlimit(resource.RLIMIT_FSIZE, (0, 0))\n"
                  "print(json.dumps(rd.modified_files(Path(sys.argv[2]))))\n")
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            tracked = Path(temp) / "tracked.txt"
            tracked.write_text("committed\n")
            for args in (("init", "--quiet"), ("add", "tracked.txt"), ("commit", "--quiet", "-m", "one")):
                subprocess.run(["git", "-C", temp, "-c", "user.name=t", "-c", "user.email=t@example.invalid", *args],
                               capture_output=True, check=True)

            def limited():
                child = subprocess.run([sys.executable, "-c", script, str(ROOT / "scripts/readiness.py"), temp],
                                       stdin=subprocess.DEVNULL, capture_output=True, text=True, check=False)
                return child.returncode, child.stdout, child.stderr

            self.assertEqual(limited(), (0, "[]\n", ""))
            tracked.write_text("edited\n")
            self.assertEqual(limited(), (0, '["tracked.txt"]\n', ""))

    def test_a_process_that_git_leaves_holding_its_standard_error_is_not_waited_for(self):
        """A stand-in git that starts a holder, prints one changed file for `status` and exits 0. The holder keeps the
        stand-in's standard error open while a file of this case stands, for 30 seconds at most. The checkout is read
        with the printed file inside ten seconds, and both holders still run then."""
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            stand_in, holder = Path(temp) / "git", Path(temp) / "git.holder"
            live, started = Path(temp) / "git.holder.live", Path(temp) / "git.started"
            holder.write_text("#!/bin/sh\nn=0\nwhile [ -e \"$0.live\" ] && [ $n -lt 300 ]; do\n"
                              f"  {shutil.which('sleep')} 0.1\n  n=$((n + 1))\ndone\n")
            stand_in.write_text("#!/bin/sh\n\"$0.holder\" >/dev/null &\necho $! >>\"$0.started\"\n"
                                "case \" $* \" in *' status '*) printf ' M seen.txt\\n' ;; esac\n")
            holder.chmod(0o755)
            stand_in.chmod(0o755)
            live.write_text("")
            try:
                began = time.monotonic()
                with mock.patch.dict(os.environ, {"PATH": f"{temp}:{os.environ['PATH']}"}):
                    listed = rd.modified_files(Path(temp))
                took = time.monotonic() - began
                holders = [int(pid) for pid in started.read_text().split()]
                self.assertEqual((listed, len(holders)), (["seen.txt"], 2))
                self.assertLess(took, 10)
                for pid in holders:
                    self.assertIsNone(os.kill(pid, 0), "a holder runs on behind the read")
            finally:
                live.unlink()

    def test_a_tracked_name_that_is_no_utf8_is_read_as_git_writes_it(self):
        """A checkout that tracks a file whose name is no UTF-8. Clean, it reads as clean. Edited, `git status` names
        the file in its quoted form and, with `core.quotePath` off, by its bytes. Hidden by an index flag,
        `git ls-files` names it by its bytes. A refusal passes git's standard error on with such a byte escaped."""
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            def git(*args):
                subprocess.run(["git", "-C", temp, "-c", "user.name=t", "-c", "user.email=t@example.invalid",
                                *args], capture_output=True, check=True)

            name = os.fsdecode(b"caf\xe9.txt")
            named = Path(temp) / name
            named.write_bytes(b"committed\n")
            git("init", "--quiet")
            git("add", "--all")
            git("commit", "--quiet", "-m", "one")
            self.assertEqual(rd.modified_files(Path(temp)), [])
            named.write_bytes(b"edited\n")
            self.assertEqual(rd.modified_files(Path(temp)), ['"caf\\351.txt"'])
            git("config", "core.quotePath", "false")
            self.assertEqual(rd.modified_files(Path(temp)), [name])
            git("commit", "--quiet", "-am", "two")
            self.assertEqual(rd.modified_files(Path(temp)), [])
            git("update-index", "--assume-unchanged", name)
            self.assertEqual(rd.modified_files(Path(temp)), [name])
            with self.assertRaises(rd.Refusal) as caught:
                rd.modified_files(Path(temp) / os.fsdecode(b"absent\xff"))
            self.assertIn("cannot be read: git status exited 128: ", str(caught.exception))
            self.assertIn("absent\\xff", str(caught.exception))

    def test_judge_refuses_a_checkout_at_another_commit_than_the_inputs_revision(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            inputs, output = Path(temp) / "inputs.json", Path(temp) / "receipt.json"
            inputs.write_text(json.dumps({"revision": REV}))
            other = "d" * 40
            with mock.patch.object(rd, "judge") as judge:
                status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(output), checkout=other)
            self.assertEqual((status, out, judge.call_count, output.exists()), (2, "", 0, False))
            self.assertIn("readiness: refused: ", err)
            self.assertIn(REV, err)
            self.assertIn(other, err)
            # The commit is read from the checkout this script runs in, and a checkout git cannot read is refused.
            head = subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True,
                                  check=True).stdout.strip()
            lane = gate.lane_module()
            self.assertEqual(rd.checkout_commit(lane), head)
            with mock.patch.object(lane, "git_revision", side_effect=lane.Stop(2, "git rev-parse HEAD exited 128")), \
                    self.assertRaises(rd.Refusal) as caught:
                rd.checkout_commit(lane)
            self.assertIn("exited 128", str(caught.exception))
            # `check` judges no revision and reads no commit.
            with mock.patch.object(rd, "checkout_commit", side_effect=AssertionError("check read the commit")), \
                    redirect_stdout(io.StringIO()):
                self.assertEqual(rd.main(["check"]), 0)

    def test_check_prints_the_open_gates_and_the_line_not_ready(self):
        status, out, err = self.main("check")
        self.assertEqual((status, err), (0, ""))
        body, _, verdict = out.rstrip("\n").rpartition("\n")
        self.assertEqual(verdict, "NOT READY")
        try:
            report = json.loads(body)
        except ValueError as error:
            self.fail(f"check printed no JSON report before its verdict line: {error}")
        self.assertEqual(report["gates"], [name for name in GATES if not RECORD["gates"][name]["lifted"]])
        self.assertEqual(report["verdict"], "NOT READY")
        self.assertEqual(body, json.dumps(report, indent=1))

    def test_a_command_line_without_its_command_or_inputs_is_a_usage_error(self):
        for argv in ([], ["judge"], ["verdict"]):
            with self.assertRaises(SystemExit) as caught, redirect_stderr(io.StringIO()) as err:
                rd.main(argv)
            self.assertEqual(caught.exception.code, 2, argv)
            self.assertIn("usage:", err.getvalue())

    def write(self, temp, text):
        path = Path(temp) / "failover.json"
        path.write_text(text)
        return str(path)

    def test_judge_exits_1_with_no_evidence_and_writes_its_receipt(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            inputs, output = Path(temp) / "inputs.json", Path(temp) / "receipt.json"
            inputs.write_text(json.dumps({"revision": REV}))
            status, out, _ = self.main("judge", "--inputs", str(inputs), "--output", str(output))
            try:
                receipt = json.loads(output.read_text())
            except (OSError, ValueError) as error:
                self.fail(f"judge wrote no JSON receipt: {error}")
            self.assertEqual((status, out, receipt["ready"], receipt["recommended_verdict"]),
                             (1, "", False, "NOT READY"))
            self.assertEqual(output.read_text(), json.dumps(receipt, indent=1, sort_keys=True) + "\n")
            self.assertEqual((receipt["inputs_sha256"], receipt["record_sha256"]), (
                hashlib.sha256(inputs.read_bytes()).hexdigest(), hashlib.sha256(rd.RECORD.read_bytes()).hexdigest()))
            before = inputs.read_bytes()
            status, _, err = self.main("judge", "--inputs", str(inputs), "--output", str(inputs))
            self.assertEqual((status, inputs.read_bytes()), (2, before))
            self.assertIn("names evidence this run read", err)
            # A second run names the first run's receipt: the judge creates its receipt and replaces no file.
            written = output.read_bytes()
            with mock.patch.object(rd.gate, "write_receipt") as write:
                status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(output))
            self.assertEqual((status, out, write.call_count, output.read_bytes()), (2, "", 0, written))
            self.assertIn("names an existing entry", err)
            # The mock keeps the pinned file intact when the guard admits it, so the case checks `write.call_count`.
            with mock.patch.object(rd.gate, "write_receipt") as write:
                status, _, err = self.main("judge", "--inputs", str(inputs), "--output",
                                           str(ROOT / rd.PINS["fis_profiles_sha256"][0]))
            self.assertEqual((status, write.call_count), (2, 0))
            self.assertIn("names evidence this run read", err)
            loop = Path(temp) / "loop.json"
            loop.symlink_to(loop)
            status, out, err = self.main("judge", "--inputs", str(inputs), "--output", str(loop))
            self.assertEqual((status, out), (2, ""))
            self.assertIn("readiness: refused: ", err)
            for ready, verdict, code in ((True, "READY", 0), (False, "READY", 1)):
                with mock.patch.object(rd, "judge", return_value={"ready": ready, "recommended_verdict": verdict}):
                    status, out, _ = self.main("judge", "--inputs", str(inputs))
                try:
                    printed = json.loads(out)
                except ValueError as error:
                    self.fail(f"judge printed no JSON receipt: {error}")
                self.assertEqual((status, printed["ready"]), (code, ready))
            inputs.write_text(json.dumps({"revision": "x"}))
            status, _, err = self.main("judge", "--inputs", str(inputs))
        self.assertEqual(status, 2)
        self.assertIn("malformed inputs file", err)

    def test_check_exits_2_on_a_refused_record(self):
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            record = copy.deepcopy(RECORD)
            record["gates"].pop("authority")
            status, out, err = self.main("check", "--record", self.write(temp, json.dumps(record)))
        self.assertEqual((status, out), (2, ""))
        self.assertIn("readiness: refused: malformed readiness record: gates are not", err)

    def test_the_script_run_as_a_command_exits_with_the_status_of_its_check(self):
        script = str(ROOT / "scripts/readiness.py")
        done = subprocess.run([sys.executable, script, "check"], capture_output=True, text=True, check=False)
        self.assertEqual((done.returncode, done.stderr), (0, ""))
        self.assertTrue(done.stdout.endswith("\nNOT READY\n"), done.stdout[-80:])
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            record = copy.deepcopy(RECORD)
            record["gates"].pop("authority")
            done = subprocess.run([sys.executable, script, "check", "--record", self.write(temp, json.dumps(record))],
                                  capture_output=True, text=True, check=False)
        self.assertEqual((done.returncode, done.stdout), (2, ""))
        self.assertIn("readiness: refused: malformed readiness record: gates are not", done.stderr)

    def test_check_exits_2_on_a_repeated_key(self):
        text = json.dumps(RECORD)
        model = '"model": ["acceptance:host-loss"]'
        repeated = {"class": ('"successor-death": {', '"successor-death": {}, "successor-death": {'),
                    "kind": (model, '"model": [], ' + model)}
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            path = Path(temp) / "failover.json"
            path.write_text(text)
            self.assertEqual(self.main("check", "--record", str(path))[0], 0)
            for name, (old, new) in repeated.items():
                self.assertEqual(text.count(old), 1, name)
                path.write_text(text.replace(old, new))
                status, out, err = self.main("check", "--record", str(path))
                self.assertEqual((status, out), (2, ""), name)
                self.assertIn("readiness: refused: readiness record repeats an object key", err)

    def test_check_exits_2_on_a_record_over_its_byte_limit(self):
        data = rd.RECORD.read_bytes()
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp:
            path = self.write(temp, data.decode())
            with mock.patch.object(rd, "RECORD_LIMIT", len(data)):
                self.assertEqual(self.main("check", "--record", path)[0], 0)
            with mock.patch.object(rd, "RECORD_LIMIT", len(data) - 1), \
                    mock.patch.object(gate.os, "fdopen", side_effect=AssertionError("a file was read")):
                status, out, err = self.main("check", "--record", path)
        self.assertEqual((status, out), (2, ""))
        self.assertIn(f"exceeds {len(data) - 1} bytes", err)

    def test_check_exits_2_when_the_report_cannot_be_rendered(self):
        """The serializer fails for `readiness.py` alone: the acceptance context serializes with the shared `json`
        module while it is built, so the failing call is the one that renders the finished report."""
        renderer = mock.Mock(wraps=json)
        renderer.dumps.side_effect = MemoryError
        with mock.patch.object(rd, "json", renderer):
            status, out, _ = self.main("check")
        self.assertEqual((status, out), (2, ""))
        renderer.dumps.assert_called_once()
        self.assertEqual(renderer.dumps.call_args.args[0]["verdict"], "NOT READY")

    def test_check_refuses_a_repeated_key_or_an_unreadable_record_before_it_builds_the_context(self):
        text = json.dumps(RECORD, indent=1)
        repeated = (text.replace('"lifted": false', '"lifted": true, "lifted": false', 1),
                    text.replace('"gates": {', '"gates": {\n  "models": {}, ', 1))
        with tempfile.TemporaryDirectory(prefix="readiness-") as temp, \
                mock.patch.object(rd, "context", side_effect=AssertionError("context built")):
            for body in repeated:
                status, out, err = self.main("check", "--record", self.write(temp, body))
                self.assertEqual((status, out), (2, ""))
                self.assertIn("readiness record repeats an object key", err)
            status, out, err = self.main("check", "--record", str(Path(temp) / "absent.json"))
        self.assertEqual((status, out), (2, ""))
        self.assertIn("readiness record", err)
        self.assertIn("is unreadable", err)


PIN_FILES = {"acceptance_sha256": "verification/measurement/acceptance.json",
             "hardware_profiles_sha256": "scripts/hardware-profiles.json",
             "fis_profiles_sha256": "scripts/fis-profiles.json",
             "gamedays_sha256": "verification/readiness/gamedays.json",
             "runbooks_sha256": "docs/runbooks/failover/index.json", "alarms_sha256": ALARMS}


class Pin(unittest.TestCase):
    """`readiness.py pin` over copies of the committed record under a temp directory, with the context `check` builds
    forbidden. The cases that change or remove a pinned file read copies of the six files under a temp root that
    stands in for the repository's; the others read the committed files. Each expected digest is this test's own
    SHA-256 of the file PIN_FILES names, and each expected record is the committed bytes with one value replaced."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="readiness-pin-")
        self.addCleanup(self.temp.cleanup)
        self.path = Path(self.temp.name) / "failover.json"
        self.committed = rd.RECORD.read_bytes()
        self.digests = {key: sha((ROOT / path).read_bytes()) for key, path in PIN_FILES.items()}
        self.assertEqual({key: path for key, (path, _) in rd.PINS.items()}, PIN_FILES)
        self.assertEqual(list(RECORD["pins"]), list(PIN_FILES))

    def pin(self, data, record=None):
        """Write `data` as the record and run `pin` on it, named as `record` when given; return the command's
        status, output and error text and the record's bytes after it."""
        self.path.write_bytes(data)
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err), \
                mock.patch.object(rd, "context", side_effect=AssertionError("pin built the context of check")):
            status = rd.main(["pin", "--record", str(record or self.path)])
        return status, out.getvalue(), err.getvalue(), self.path.read_bytes()

    def off(self, key, value='"' + "0" * 64 + '"', data=None):
        """The committed record's bytes, or `data`, with the JSON text `value` in place of the committed value of
        pin `key`, which stands once in them."""
        data = self.committed if data is None else data
        old = f'"{key}": {json.dumps(RECORD["pins"][key])}'.encode()
        self.assertEqual(data.count(old), 1, key)
        return data.replace(old, f'"{key}": {value}'.encode())

    def right(self, key, data=None):
        """The committed record's bytes, or `data`, with pin `key` at the digest of its committed file."""
        return self.off(key, f'"{self.digests[key]}"', data)

    def line(self, key, digest=None):
        return f"wrote pin {key}: {digest or self.digests[key]} of {PIN_FILES[key]}\n"

    def refused(self, data, *messages):
        """Assert that `pin` exits 2 on the record `data` with `messages` on standard error, prints nothing on
        standard output and leaves the record's bytes as they were."""
        status, out, err, after = self.pin(data)
        self.assertEqual((status, out, after), (2, "", data), err)
        self.assertTrue(err.startswith("readiness: refused: "), err)
        for message in messages:
            self.assertIn(message, err)

    def tree(self):
        """A root holding a copy of each file PIN_FILES names."""
        root = Path(self.temp.name) / "root"
        for path in PIN_FILES.values():
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / path, root / path)
        return root

    def test_a_wrong_pin_fails_check_and_the_pin_the_command_writes_passes(self):
        for key, path in PIN_FILES.items():
            with self.subTest(pin=key):
                wrong = self.off(key)
                with self.assertRaises(rd.Refusal) as caught:
                    rd.check(rd.parse(wrong, "readiness record"), LIVE)
                self.assertEqual(str(caught.exception),
                                 f"malformed readiness record: pin {key} is not the SHA-256 of {path}")
                status, out, err, written = self.pin(wrong)
                self.assertEqual((status, out, err), (0, self.line(key), ""))
                # The record is the committed one byte for byte, but for the value of a pin the committed record
                # leaves null.
                self.assertEqual(written, self.right(key))
                if RECORD["pins"][key] is not None:
                    self.assertEqual(written, self.committed)
                self.assertEqual(rd.check(rd.parse(written, "readiness record"), LIVE)["verdict"], "NOT READY")

    def test_pin_changes_no_byte_of_a_record_whose_pins_are_right(self):
        self.assertEqual(self.pin(self.committed), (0, "", "", self.committed))
        # A null pin of a file that exists stays null, since pinning an optional file is a line of the record and no
        # digest; so does the same pin at the file's digest.
        self.assertTrue((ROOT / ALARMS).is_file())
        for data in (self.off("alarms_sha256", "null"), self.right("alarms_sha256")):
            self.assertEqual(self.pin(data), (0, "", "", data))
        # A record whose pins agree is not written at all.
        with mock.patch.object(gate, "write_receipt", side_effect=AssertionError("the record was written")):
            self.assertEqual(self.pin(self.committed), (0, "", "", self.committed))

    def test_pin_writes_every_pin_check_reads(self):
        """Every pin wrong at once, each another JSON value of its own length, so a pin the command leaves out and
        a value written at another place than its pin's both show."""
        values = ('""', "7", "false", '[1, {"a": "}"}]', '{"sha256": null}', '"' + "f" * 64 + '"')
        wrong = self.committed
        for key, value in zip(PIN_FILES, values):
            wrong = self.off(key, value, wrong)
        with self.assertRaises(rd.Refusal):
            rd.check(rd.parse(wrong, "readiness record"), LIVE)
        status, out, err, written = self.pin(wrong)
        self.assertEqual((status, out, err), (0, "".join(self.line(key) for key in PIN_FILES), ""))
        self.assertEqual(written, self.right("alarms_sha256"))
        record = rd.parse(written, "readiness record")
        self.assertEqual(record["pins"], self.digests)
        self.assertEqual(rd.check(record, LIVE)["verdict"], "NOT READY")

    def test_each_pin_is_written_from_the_bytes_its_own_file_holds(self):
        """One file changed after every pin was right, as a merge leaves a file both sides changed: the command
        writes that file's pin alone, at the digest of the bytes the file holds."""
        root, every = self.tree(), self.right("alarms_sha256")
        with mock.patch.object(rd, "ROOT", root):
            self.assertEqual(self.pin(every), (0, "", "", every))
            for key, path in PIN_FILES.items():
                with self.subTest(pin=key):
                    merged = (ROOT / path).read_bytes() + b"\n"
                    (root / path).write_bytes(merged)
                    status, out, err, written = self.pin(every)
                    self.assertEqual((status, out, err), (0, self.line(key, sha(merged)), ""))
                    self.assertEqual(every.count(self.digests[key].encode()), 1)
                    self.assertEqual(written, every.replace(self.digests[key].encode(), sha(merged).encode()))
                    shutil.copyfile(ROOT / path, root / path)

    def test_an_absent_file_is_refused_unless_its_pin_reads_null_and_the_record_stays_as_it_was(self):
        root, wrong = self.tree(), self.off("gamedays_sha256")
        with mock.patch.object(rd, "ROOT", root):
            # An optional file whose pin is not null: the other wrong pin is not written either.
            index = root / PIN_FILES["runbooks_sha256"]
            index.unlink()
            self.refused(wrong, "malformed readiness record: pin runbooks_sha256 names "
                         "docs/runbooks/failover/index.json, which is absent\n")
            # The same absent file under a null pin is no refusal: the null stays and the wrong pin is written.
            unpinned = self.off("runbooks_sha256", "null", wrong)
            self.assertEqual(self.pin(unpinned), (0, self.line("gamedays_sha256"), "",
                                                  self.off("runbooks_sha256", "null")))
            shutil.copyfile(ROOT / PIN_FILES["runbooks_sha256"], index)
            # An always-pinned file.
            (root / PIN_FILES["acceptance_sha256"]).unlink()
            self.refused(wrong, "verification/measurement/acceptance.json", "is unreadable")
        # A null pin of an always-pinned file is refused as `check` refuses it, and no digest is written over it.
        self.refused(self.off("acceptance_sha256", "null", wrong), "malformed readiness record: pin "
                     "acceptance_sha256 is null: verification/measurement/acceptance.json is always pinned\n")

    def test_pin_refuses_a_malformed_or_unwritable_record_and_leaves_it_as_it_was(self):
        wrong = self.off("gamedays_sha256")
        self.refused(wrong.replace(b'"pins": {', b'"pins": {"extra_sha256": null,'),
                     "malformed readiness record: pins are not")
        self.refused(b"[]\n", "malformed readiness record: pins are not")
        self.refused(wrong.replace(b'"pins": {', b'"pins": {}, "pins": {'), "readiness record repeats an object key")
        self.refused(wrong[:-2], "readiness record is not JSON")
        # A byte outside ASCII is one the write would encode as the process's locale does.
        named = wrong.replace(b'"record": "failover-readiness"', '"record": "failover-readiness", "\u00e9": 1'.encode())
        self.assertEqual(rd.parse(named, "readiness record")["\u00e9"], 1)
        self.refused(named, "malformed readiness record: the record holds a byte outside ASCII")
        with mock.patch.object(rd, "RECORD_LIMIT", len(wrong) - 1):
            self.refused(wrong, f"exceeds {len(wrong) - 1} bytes")
        # A span that is not the pin's own value would change the record elsewhere: the result is compared with
        # the record before anything is written.
        spans = rd.pin_spans

        def swapped(text):
            found = spans(text)
            return {**found, "gamedays_sha256": found["fis_profiles_sha256"]}

        with mock.patch.object(rd, "pin_spans", swapped):
            self.refused(wrong, "malformed readiness record: `pin` would change the record outside its pins' values")
        # A write that fails prints no pin as written.
        with mock.patch.object(gate, "write_receipt", side_effect=OSError("no space left")):
            self.refused(wrong, "no space left")
        self.path.unlink()
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            self.assertEqual(rd.main(["pin", "--record", str(self.path)]), 2)
        self.assertEqual(out.getvalue(), "")
        self.assertIn("is unreadable", err.getvalue())
        self.assertEqual(os.listdir(self.temp.name), [])

    def test_pin_replaces_the_record_at_the_path_its_links_and_parent_steps_resolve_to(self):
        wrong, folder = self.off("runbooks_sha256"), Path(self.temp.name) / "folder"
        folder.mkdir()
        link = folder / "link.json"
        link.symlink_to(self.path)
        for record in (f"{folder}/../failover.json", link):
            self.assertEqual(self.pin(wrong, record), (0, self.line("runbooks_sha256"), "", self.committed), record)
        self.assertTrue(link.is_symlink() and not self.path.is_symlink())
        # The write leaves the record alone in its directory: no sibling file stays behind.
        self.assertEqual(sorted(os.listdir(self.temp.name)), ["failover.json", "folder"])

    def test_check_and_pin_take_each_digest_from_one_function(self):
        digests = rd.pin_digests

        def reversed_digests(pins, files):
            for key, digest in digests(pins, files):
                yield key, digest and digest[::-1]

        expected = {key: value and value[::-1] for key, value in RECORD["pins"].items()}
        with mock.patch.object(rd, "pin_digests", reversed_digests):
            with self.assertRaises(rd.Refusal) as caught:
                rd.check_pins(RECORD, {"files": LIVE["files"]})
            self.assertIn("pin acceptance_sha256 is not the SHA-256 of", str(caught.exception))
            status, _, _, written = self.pin(self.committed)
            record = rd.parse(written, "readiness record")
            self.assertEqual((status, record["pins"]), (0, expected))
            rd.check_pins(record, {"files": LIVE["files"]})

    def test_the_script_run_as_a_command_writes_the_pins_with_no_rust_toolchain_and_exits_0_or_2(self):
        """The command as a process whose search path holds no program, so neither `cargo` nor `git`: exit 0 with
        the pins written or already right, exit 2 with the refusal on standard error and the record as it was."""
        command = [sys.executable, str(ROOT / "scripts/readiness.py"), "pin", "--record", str(self.path)]
        empty = Path(self.temp.name) / "bin"
        empty.mkdir()

        def run(data):
            self.path.write_bytes(data)
            done = subprocess.run(command, capture_output=True, text=True, check=False,
                                  env={**os.environ, "PATH": str(empty)})
            return done.returncode, done.stdout, done.stderr, self.path.read_bytes()

        self.assertEqual(run(self.off("runbooks_sha256")), (0, self.line("runbooks_sha256"), "", self.committed))
        self.assertEqual(run(self.committed), (0, "", "", self.committed))
        unpinned = self.off("acceptance_sha256", "null")
        self.assertEqual(run(unpinned), (2, "", "readiness: refused: malformed readiness record: pin "
                                         "acceptance_sha256 is null: verification/measurement/acceptance.json is "
                                         "always pinned\n", unpinned))


if __name__ == "__main__":
    unittest.main()
