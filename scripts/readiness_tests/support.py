"""The fixtures and helpers the readiness cases share. This file holds no case.

The cases exercise readiness.py check over mutated copies of a base record (the committed record with every
gate unlifted, the alarm catalog pin null and the runbook index pin on the test's empty index EMPTY_INDEX)
against contexts whose evidence each case fixes: the acceptance check's open gates, the Quint cases of the
END obligation that stay blocked, the acceptance record's unrun domains, the open items of the hit-gate
check, the hit-gate profile's disposition, the preservation qualification, the platform rows and the
optional pinned files. Every context carries the committed game-day catalog with each package's runbooks
emptied, since EMPTY_INDEX holds no entry, so an edit to it can change the base and game-day cases; a
sibling landing the alarm catalog, an index entry or setting a platform row supported changes none of
them, a change to a file whose pin is not null still needs its pin updated, and the live cases and the
command line read the committed record and files. The judge cases run readiness.py judge over the results
a Fake supplies in place of the owning judges.

RecordCase and RunbookCase, at the end, hold the helper methods that the cases of more than one file
call. A helper method that the cases of one file alone call stands in that file's class."""

import copy
import functools
import hashlib
import importlib.util
import io
import json
import os
import posixpath
import re
import shutil
import subprocess
import sys
import tempfile
import types
import unittest
from contextlib import contextmanager, nullcontext, redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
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

ANCHOR = {"path": "scripts/readiness.py", "symbol": "def check"}
# An anchor in test code, for the cases that read one refused. The check reads an action source of at most
# INPUT_LIMIT bytes ahead of its anchor, so the cases name a small test file outside the self-test: they hold at
# any size of the self-test's own files.
TEST_ANCHOR = {"path": "scripts/test-run-receipt-selftests.py", "symbol": "class ReceiptRunner", "sha256": None}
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


def packages(*edits):
    """A context whose game-day catalog is the committed one after `edits`; the rest of the context is shared."""
    ctx = {**CTX, "gamedays": copy.deepcopy(CTX["gamedays"])}
    for edit in edits:
        edit(ctx["gamedays"])
    return ctx


def package(catalog, name):
    return next(e for e in catalog["entries"] if e["id"] == name)


def lacking(text, marks):
    """The marks of `marks` that `text` lacks, and each one it holds ahead of a mark listed before it. `marks` stands
    in the order the text's procedure runs, so an empty answer shows every clause, each after the ones before it."""
    at = [text.find(mark) for mark in marks]
    return [mark for n, mark in enumerate(marks) if at[n] == -1 or 0 <= at[n] < max(at[:n], default=-1)]


LAPSED = "after the wave's authorization has lapsed with dispatch still stopped"
WAVE_ABORT = (
    "stops the reconciler's actuation",
    "Where one counts as queued, the operator restarts the reconciler's process with its actuation still stopped",
    "a reopened deploy phase takes the queued commands over (`ZoneLoop::open_deploy`)",
    "The plan sends no `Handoff` command, but the gate admits one beside an installed wave",
    "a transfer needs no authorization",
    "an operator therefore queues its `Abandon` before actuation starts",
    "`ZoneLoop::command` queues it while the gate does not tick",
    "the first tick takes it before the phase sends",
    "The loop's queue takes 64 commands (`COMMANDS_MAX`)",
    "before any transfer's `Abandon` is queued the operator counts the transfers the readback lists",
    "where they are more than 64, their abandons do not fit the queue",
    "the tick that takes a part of them can send one of the rest (`ZoneLoop::deploy`)",
    "actuation and dispatch stay stopped and the operator escalates to RB-emergency-stop's escalation owner",
    "The gate admits a transfer only while it holds fewer than `{wave_handoffs}` in flight (`Reason::HandoffCap`)",
    "the filled package names a `{wave_handoffs}` of at most 64",
    "the gate's own admissions stay within the queue",
    "every gate's rebuild, at its opening as after a restart, restores each row of the controller's action log under "
    "no handoff cap (`Gate::rebuild`)",
    "so the count decides",
    "The reconciler's actuation starts again only after those reads",
    "with no sent command left queued but such an `Abandon`",
    LAPSED,
    "an operator then abandons the wave's unreleased actions at the deploy gate (`Abandon`)",
    "Where the gate is new, as after a restart of the reconciler's process or a reopened deploy phase",
    "sends each `Abandon` only after that gate's rebuild from the controller's action log",
    "a tick that decides an `Abandon` before the rebuild finds no action and refuses it",
    "the rebuild then restores the action unreleased",
    "The count of the transfers is then taken on the rebuilt gate's readback",
    "a transfer's `Abandon` is queued after the rebuild and before actuation starts")
HANDOFF_SENT = "the injection sends a handoff, which the abort says the plan does not"
ABANDON_EARLY = "an abandon ahead of the authorization's lapse that is not a transfer's"


def wave_abort_faults(entry):
    """What keeps the abort of the wave package `entry` from its order: each clause of WAVE_ABORT it lacks or holds
    ahead of an earlier one, ABANDON_EARLY where the text ahead of LAPSED names an abandon outside those clauses, and
    HANDOFF_SENT where the injection names a handoff. Ahead of the lapse the clauses abandon a transfer alone, so any
    other abandon there is one a current authorization can undo."""
    abort = entry["restoration"]["steps"].partition("On an abort")[2]
    ahead, lapse, _ = abort.partition(LAPSED)
    for mark in WAVE_ABORT:
        ahead = ahead.replace(mark, "")
    early = bool(lapse) and "abandon" in ahead.lower()
    sent = "handoff" in entry["injection"]["action"].lower()
    return lacking(abort, WAVE_ABORT) + [ABANDON_EARLY] * early + [HANDOFF_SENT] * sent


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
VARIANT = re.compile(r"`([A-Z][A-Za-z]*)`")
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
    quote or list marker opens no step here, and `RunbookCase.step`, which ends a step at a heading of any level and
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
WATERMARK = "entries.watermark"
READS_AFTER = ("reads `clear` on a later report", "or that a later report no longer holds")


def read_as_ended(rows, entries, read):
    """Each cause of a host watermark row, as (id, cause, file): a value of the condition of an alarm row that reads
    `entries.watermark` and whose index entry is an investigation guide, where the Deviation field of that guide's
    step G1 does not name the row and the cause in the sentence that states both later reads (READS_AFTER): the entry
    reads `clear`, and no report holds the entry. A host owner's store client that withdrew ends with its
    incarnation under every cause, and the next client starts admitted, so neither read shows a repair under any of
    them, and the sentence that says so names each. `read` maps a guide's repository path to its text."""
    guides = {e["id"]: e["file"] for e in entries if e["kind"] == "investigation"}
    found = []
    for row in rows:
        path = guides.get(row["runbook"])
        if path is None or row["signal"] != WATERMARK:
            continue
        step = STEP_G1.search(read(path))
        deviation = step and STEP_DEVIATION.search(step.group())
        rule = [part for part in sentences(" ".join(deviation.group(1).split()))
                if all(mark in part for mark in READS_AFTER)] if deviation else []
        named = set(NAMED_ID.findall(" ".join(rule)))
        found += [(row["id"], cause, path) for cause in row["condition"]["values"]
                  if not {row["id"], cause} <= named]
    return found


def decision_cells(text, alarm):
    """The cells of the one decision-table line of `text` that leads with `alarm` (`table_lines`), each stripped: its
    id, severity, meaning, first read and procedure. None where no line leads with it, or more than one."""
    lines = [line for found, line in table_lines(text) if found == alarm]
    return [cell.strip() for cell in lines[0].strip().strip("|").split("|")] if len(lines) == 1 else None


def named_routes(part):
    """The plain links a run of routes gives each variant it names: variant -> [(file, anchor)], as `GUIDE_LINK`
    reads a link. `part` is a Procedure cell or a piece of one: clauses that semicolons part, each naming one variant
    or more of an enum as code spans (`VARIANT`: letters behind a capital, so a field's name in lower case is none)
    ahead of the link that routes them. A clause's lead-in, up to its last colon with a blank behind it, names no
    variant. A clause with no link gives its variants an empty list, and a variant two clauses name holds the
    links of both."""
    found = {}
    for clause in part.split(";"):
        route = clause.rpartition(": ")[2]
        links = GUIDE_LINK.findall(rd.SPAN.sub("", route))
        for name in VARIANT.findall(route):
            found.setdefault(name, []).extend(links)
    return found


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


def indexed_runbooks():
    """The committed text of each file an entry of the runbook index names, by its repository path. The index admits
    a runbook at any path below the runbook directory and under any name (`rd.runbook_file`), so a pattern over the
    directory's own files could leave an indexed runbook unread by a rule that holds for every runbook."""
    return {file: committed(file) for file in sorted(set(indexed_files().values()))}


READ_TOOLS = ("the operator's read tools its runbooks' steps use, as the runbook README names them (the store-record "
              "decoder, the host-report viewer, the sealed-status reader)")
READ_TOOLS_EXEMPT = {"GD-7": "the steps its run walks read status.json, the journal and the EC2 CLI, which no README "
                             "section marks blocked"}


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

HELD_EVIDENCE = ROOT / "scripts/gameday-fixtures/held"
GD2_ITEMS = ("host-loss-multi-shard-staging", "host-loss-multi-shard-staging-safety")
# GD-2's two budgets at values under which the game-day judge reads its held fixture HELD, as its self-test sets them.
HOLDING = {"re-enrollment-drain": 100, "origin-load": 2}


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


PIN_FILES = {"acceptance_sha256": "verification/measurement/acceptance.json",
             "hardware_profiles_sha256": "scripts/hardware-profiles.json",
             "fis_profiles_sha256": "scripts/fis-profiles.json",
             "gamedays_sha256": "verification/readiness/gamedays.json",
             "runbooks_sha256": "docs/runbooks/failover/index.json", "alarms_sha256": ALARMS}


class RecordCase(unittest.TestCase):
    """The refusal assertion that the cases of more than one file make on readiness.py check."""

    def refused(self, record, message, ctx=None):
        with self.assertRaises(rd.Refusal) as caught:
            rd.check(record, ctx or CTX)
        self.assertIn(message, str(caught.exception))


class RunbookCase(RecordCase):
    """What the files of runbook cases share: a temp root that holds one runbook, the record and context over
    an index under that root, and the reads of a committed runbook's step and of the capacity proof."""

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
