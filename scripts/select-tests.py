#!/usr/bin/env python3
"""Credit a Rust test run only when it ran the declared inventory.

Usage:
  select-tests.py listing --cfg loom --module NAME --list FILE --ignored FILE
  select-tests.py listing --cfg ordinary [--arch ARCH] [--crate NAME]... [--target NAME]...
      --list FILE --ignored FILE
  select-tests.py listing --cfg miri|miri-sweep --list FILE --ignored FILE
  select-tests.py listing --cfg qualified --module LANE --list FILE --ignored FILE
  select-tests.py listing --cfg asan --list FILE --ignored FILE
  select-tests.py listing --cfg qemu --list FILE --ignored FILE
  select-tests.py run <listing flags> --output FILE --exit CODE

Every input is cargo's combined stdout and stderr (`2>&1`), with ANSI color
sequences stripped before parsing: `--list` and
`--ignored` hold `cargo test ... -- --list` and `-- --list --ignored`, and
`--output` holds the run. The `Running` and `Doc-tests` headers name each
target, and cargo prints every header in both listings, so a test line before
any header or an `--ignored` capture that lacks a listed target's header is a
tool failure. Each listed target ends in libtest's `N tests, M benchmarks`
footer, whose count must equal the names parsed for it; a doc-test target
prints a merged and a standalone footer, which are summed like its two
summaries; a listing cut short by a kill or timeout lacks that footer. The
inventory is the committed `test-inventory.json` beside this script. Its
`baseline` names the revision its census was reconciled against, and
each report repeats it. The inventory declares no ignores: each cfg's
declared ignores are the registry rows for its targets, Loom modules or Miri
target, and a row for a target the inventory does not declare is an
inventory mismatch.

An ordinary crate may declare `required` witnesses per target: `modules`,
each of which must list at least one runnable test under its `::` prefix, and
`tests`, named controls that must be listed and runnable. A target whose
witnesses name a `catalog` job also requires every test and control that
job's records in the committed `verification/obligations.json` cite, except
those another required target of its crate lists; its own `tests` list holds
only anchors the catalog does not cite. After the ignore and
zero-selection checks, a selected target that omits a module witness or a
control is an inventory mismatch that names it; a listing of unrelated tests
alone is refused. After a run every control must report `ok` and every witness
module must execute a test, which the run's exact outcome identity check
enforces. The target's `witnesses` report names the
controls and counts each module's runnable tests under `runnable_modules`
and, once a run is judged, its executed tests under `executed_modules`.
Witnesses bind the targets a command selects; `--target` names the targets
to judge and the lanes pass none. A target's witnesses may name under
`unbuilt`, per architecture of `ISA_ARCHES`, the modules whose tests a build
for that architecture does not compile. `--arch ARCH` judges a listing built
for ARCH: it refuses a listed test of those modules, requires no control
under them and no runnable test of a required module at or below them, and
expects no ignored test of the registry under them. Without `--arch` every
witness and every ignore is required, which is how the lanes and the
receipts judge. A declaration under which no cited test of a record of the
target's catalog job is a runnable control of the architecture, each being
under such modules or ignored by the registry, is an inventory mismatch
that names the record, since no control would hold the record there.
Every other witness compiles on both architectures: for each libtest target
that declares witnesses, `scripts/test-select-tests.py` reads the `cfg`
attributes on the way to each control, each ignored test and a test of each
required module, and has this judge credit, under `--arch`, the listing each
architecture's build compiles.

A crate's unit tests may build as several targets from one module tree, each
test in the one target that keeps it, as Kestrike's do in its library
target, `net_unit` and `failover_unit`. Such a crate names those targets as
its `unit_tests`,
two or more of its `targets`. A test name that two of them list is an
inventory mismatch that names the test and its targets: the test was compiled
into both, as one whose attribute goes around the tree's `#[test]` is, and
would run twice.

Every ignored test in the listing needs one row in the committed
`test-registry.json` beside this script for its cfg, target and ID, with one
class; a missing, repeated or unknown-class row is an inventory mismatch. The
registry's `baseline` names the revision its rows were reconciled against and
must equal the inventory's; a registry at another revision is an inventory
mismatch, and a registry or inventory whose `baseline` is missing or is not a
40-digit lowercase hexadecimal revision is a tool failure. A flaky row that
lacks text for its ticket, date, expiry, recipe or first failure, is dated
after `--today`, expires before its date or after `--today`, or expires more
than 90 days after its date is listed under `policy_gaps` and on stderr
without changing the exit code.

`listing` judges the listings before a run. `run` repeats that judgment, then
judges the run's `test result:` summaries and exit code. A unit or integration
target reports one summary; a doc-test target may report a merged and a
standalone summary, which are summed. After its arguments parse, each command
prints one JSON report on stdout with `cfg`, `baseline`, `code`, `verdict`,
`credited`, `reason`, `policy_gaps` and per-target counts: `listed`, `runnable`, `declared_ignored` and, after a
run, `executed`, `failed`, `observed_ignored` and `filtered`, plus `witnesses` for
a target that declares them and `mixed` for a target with a case counted from
a mixed outcome line. Loom reports are
keyed by module, ordinary reports by target. An ordinary run names no filter,
so its summaries must report zero filtered out: the same `--skip` on both
listings and the run would otherwise drop a runnable test from each and keep
listed and executed in agreement. A Loom run filters by module name, so its
filtered count is reported for information only, and its listing must name
the module's declared binary. In both cfgs the run's per-test outcome lines,
`test NAME ... ok|FAILED|ignored`, must agree with each target's summary in
number, hold only `ok` and `ignored` results, execute exactly the listed
runnable names and ignore exactly the declared ignores. libtest appends a
mode suffix to some outcome lines, ` - should panic` for a `should_panic`
test and ` - compile fail` or ` - compile` for a `compile_fail` or `no_run`
doc-test, while both listings carry the bare name, so the outcome parser
drops the suffix before the comparison. A selection with zero
runnable tests is refused as a zero selection. The identity check ties a run to its listing
when another selection matches its counts.

A run's two streams are one file or one pipe, so a writer on one can write
into a line of the other. libtest writes an outcome line in three writes,
`test NAME ... `, the word and the line break, and a child of some case that
writes on the standard error it inherits can write ahead of the first and
between any two: the run holds `campaign disposetest NAME ... : okthe record
is no JSON` where the case passed. Each of libtest's three writes stands whole
in such a line. The judge counts a listed case with no outcome line that
reads, as passed, or as ignored where the listings ignore it, when three
things hold. libtest's write of its name stands on a line of its target. The
word, `ok` or `ignored`, stands behind the name, on that line or on a later
one ahead of libtest's next line: an outcome line, another line that may
hold such a write, one with `test ` and ` ...` in it, a summary or a target
header. And the names that read plus the names found so equal the count of
the target's summaries. The report names each such case under its target's
`mixed`. A case no line names, a name with no word behind it and a case the
summaries do not count are refused as a missing outcome is, so a run that
skipped or filtered a test, or lost a case's outcome, is refused: only a
count of libtest's own, for a case libtest named, stands in for the word.
The run's text is read a second time for such lines, and only where a
listed case lacks an outcome. A failed case is not read so: a
summary that counts a failure refuses the run. A summary line with another
writer's text in it is refused as malformed, and a target header with text
ahead of it is no header, so the lines behind it count for the target ahead
and that run is refused. The qualified cfg counts no mixed line: its rows
give a case the lines up to its outcome line, and a mixed line bounds no
case. The qemu cfg counts none either. The word is read by its letters,
because another writer's text can stand against it on both sides, so text
that holds those letters reads as the word, and the summary's count is what
holds a counted case to libtest. On a guest console under `--nocapture` the
case's own lines and the kernel's stand between a name and its word, and a
console can lose the word and keep the summary: a case whose outcome never
arrived there is refused whatever the lines behind its name hold. A listing
line is one write of libtest. Under `--list` no case runs,
so no child of a case writes, and Cargo writes each header between two test
binaries. A listed line with text ahead of its name names a test the run
does not execute, and that run is refused.

The miri cfg judges one scoped selection: the inventory's `miri` entry names
one crate, its library target, the exact test IDs the interpreter runs and the
tests it ignores. Both listings are of the whole library target under
`cargo miri test`, so `--ignored` holds every test the interpreter ignores.
Each selected ID must be listed once and runnable; a missing ID, a selected ID
in the `--ignored` listing, a listing that spans another target and an empty
listing are refused, the last as a zero selection. The interpreter's ignores
are reconciled whole: the `--ignored` listing must equal the declared ignores,
so each needs its one `miri` registry row, and a `miri` row for a test the
listing does not ignore is an inventory mismatch. The run filters by the exact
IDs, so its one summary must execute exactly the selected IDs, ignore none and
filter out every other listed test, with outcome lines that agree.

The miri-sweep cfg judges the same listings against the inventory's
`miri_sweep` entry, the exact kernel IDs and the seed count, and a run under
`-Zmiri-many-seeds=0..N` with one rustc thread, which prints `Trying seed: S`
before each seed's libtest run. The run must hold one block per seed from 0
to N - 1 in order, each executing exactly the kernel IDs with `ok` in one
summary that filters out every other listed test, so a partial range, a
repeated or skipped seed, a substitute or duplicate ID, a `FAILING SEED`
line and a nonzero exit are execution mismatches, and an `unsupported
operation` is a tool failure. Its report counts every seed's executions.

The qualified cfg judges the test lane `--module` names in the inventory's
`qualified` map: one crate and target, whether it runs among the target's
declared ignores (`ignored`), its `tier` (`pr` or `nightly`) and rows. A
fuzz lane names its tier and fuzz rows, each a `target` and `seconds`; the
fuzz lanes judge those. Every row has an `id` unique across the map; a
fuzz lane has one row per fuzz target, each with a positive `executions`.
A lane of `isa` rows, an architecture qualification lane, holds no other
kind and names its `arch` (`x86_64` or `aarch64`) and the unique CPU
`features`, in `/proc/cpuinfo`'s names, its host must report.
A test row's `kind` is `campaign`, `search`, `cohort` or `isa`; it lists its exact
`tests` and the expressions its
output must match on exactly one line each, any `witnesses` and its
`bound`, which a `search` row needs; a row's lines are matched among the
output of its own tests alone: the lines a case prints between its start
line and its last outcome, published when the case's outcome counts, or, in
a lane of a target its crate's manifest declares `harness = false`, whose
harness runs one case at a time, for an outcome that arrives on the start
line, the lines since the run's previous outcome, start line, target header,
`running` banner or summary. Every other lane runs libtest on one test
thread, so libtest prints each case's start line, and its cases take no line
printed outside a start and its outcome. Its `member`
expression's one group
must name each of its `members` once, each followed by ` seed N` for every
N below its `seeds` when declared; a `cohort` row needs members and every
test row a witness or members. Both listings are of the lane's target
alone, and their ignores reconcile with the target's declared ignores and
their `ordinary` registry rows; an empty listing is a zero selection, and
a selected test on the wrong side of the ignores is an inventory mismatch.
The run's one summary must execute exactly every row's tests with `ok`,
filter out every other listed test and exit 0, and the report's `rows`
names each row blocked by a test that did not pass or ran more than once,
an incomplete bound such as a capped search, a missing or repeated witness,
or a skipped, repeated or unexpected member, which refuses the run as an
execution mismatch, as an interruption does.

The qemu cfg judges the inventory's `qemu` entry: one crate, one target and
the exact ignored IDs the guest lane runs by exact ID inside its disposable
guest, judged as a qualified lane's selection among its ignores. The
listings are the host build of that target at the same revision, so the
guest's filtered-out count must equal the host's listing less the selection,
which binds the guest's test executable to the revision's census.

The asan cfg judges the inventory's `asan` entry: the lane's targets, each
an ordinary target of some crate, and that entry's own `required` witnesses
per target, judged as the ordinary cfg judges a crate's. The targets' ignores
are their `ordinary` registry rows, since the sanitized build compiles the
same library test targets, plus their `asan` rows, which declare the ignored
tests that only the sanitized build compiles; an `asan` row that repeats an
`ordinary` ignore of its target is an inventory mismatch. The witnesses name the
sanitized build's own controls and the modules whose tests the run attributes
beside the unfiltered run; a listing from an unsanitized build omits those
controls and is refused.

Exit 0 credits the selection or run, 1 is an inventory mismatch, 2 is a tool
failure, 3 is a zero selection and 4 is an execution mismatch. An argument
error exits 2 without a report.
"""

import argparse
import copy
import json
import os
import re
import stat
import sys
import time
from collections import Counter
from datetime import date, timedelta
from functools import partial

INVENTORY = os.path.join(os.path.dirname(os.path.realpath(__file__)), "test-inventory.json")
REGISTRY = os.path.join(os.path.dirname(os.path.realpath(__file__)), "test-registry.json")
CATALOG = os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(__file__))), "verification", "obligations.json")
CRATES = os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(__file__))), "crates")
CLASSES = {
    "flaky-quarantine",
    "diagnostic-replay",
    "hardware-privileged",
    "guest-privileged",
    "compatibility-exclusion",
    "brittle-bound",
    "interpreter-exclusion",
    "search-bound",
}
QUARANTINE_FIELDS = ("ticket", "date", "expiry", "recipe", "first_failure")
MAX_QUARANTINE_DAYS = 90

CREDITED, INVENTORY_MISMATCH, TOOL_FAILURE, ZERO_SELECTION, EXECUTION_MISMATCH = 0, 1, 2, 3, 4
# The sanitized lane's cfg and the inventory entry it judges.
ASAN = "asan"
REGISTRY_ROWS = {"qualified": ("ordinary",), ASAN: ("ordinary", ASAN), "qemu": ("ordinary",)}
# The cfgs that select exact ignored IDs of one ordinary target, keyed by the inventory entry each judges.
SCOPED = {"qemu": "qemu"}
VERDICTS = {
    CREDITED: "credited",
    INVENTORY_MISMATCH: "inventory mismatch",
    TOOL_FAILURE: "tool failure",
    ZERO_SELECTION: "zero selection",
    EXECUTION_MISMATCH: "execution mismatch",
}

RUNNING = re.compile(r"^\s*Running (?:unittests )?(\S+) \((?:.*/)?([^/()]+?)(?:-[0-9a-f]+)?(?:\.exe)?\)\s*$")
DOC_TESTS = re.compile(r"^\s*Doc-tests (\S+)\s*$")
LISTED = ": test"
FOOTER = re.compile(r"^(\d+) tests?, \d+ benchmarks?$")
OUTCOME = re.compile(r"^test (.+?)( - (?:should panic|compile fail|compile))? \.\.\. (ok|FAILED|ignored)(?:, .*)?$")
# Under `--nocapture`, libtest prints `test NAME ... ` before the case runs, the case's own output after it on
# that line and the following ones, and the outcome alone on a later line.
STARTED = re.compile(r"^test (.+?)( - (?:should panic|compile fail|compile))? \.\.\.(?: (.*))?$")
FINISHED = re.compile(r"^(ok|FAILED|ignored)(?:, .*)?$")
# The outcome words that count a case; `read_mixed` looks for each behind a case's name.
COUNTED = ("ok", "ignored")
# The close of libtest's write of a case's name, and the mode libtest appends to a name ahead of it.
CLOSE = re.compile(r" \.\.\.")
MODE = re.compile(r" - (?:should panic|compile fail|compile)$")
# The line a harness prints before a target's first case.
BANNER = re.compile(r"^running [0-9]+ tests?$")
SUMMARY = re.compile(
    r"^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; "
    r"(\d+) measured; (\d+) filtered out; finished in [0-9.]+s$"
)
INTERRUPTED = re.compile(
    r"##\[error\].*(?:was canceled|timed out)"
    r"|.*\(signal: \d+, SIG(?:KILL|TERM)"
    r"|(?:Killed|Terminated)$"
)
DEFAULT_TARGET = "<listing>"
DOC_PREFIX = "doc:"
REVISION = re.compile(r"^[0-9a-f]{40}$")
ANSI = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]")


class Refusal(Exception):
    def __init__(self, code, reason, report=None):
        super().__init__(reason)
        self.code = code
        self.report = report or {}


def target_of(stripped):
    if stripped.startswith("Running "):
        running = RUNNING.match(stripped)
        return running.group(2) if running else None
    if stripped.startswith("Doc-tests "):
        doc = DOC_TESTS.match(stripped)
        return DOC_PREFIX + doc.group(1) if doc else None
    return None


def parse_listing(text, source):
    targets, footers = {}, {}
    current = DEFAULT_TARGET
    for line in text.splitlines():
        if line.endswith(LISTED) and len(line) > len(LISTED):
            targets.setdefault(current, []).append(line[: -len(LISTED)])
            continue
        footer = FOOTER.match(line)
        if footer is not None:
            targets.setdefault(current, [])
            if current in footers and not current.startswith(DOC_PREFIX):
                raise Refusal(TOOL_FAILURE, f"{source} prints two test count footers for {current}")
            footers[current] = footers.get(current, 0) + int(footer.group(1))
            continue
        header = target_of(line.strip())
        if header is not None:
            current = header
            targets.setdefault(current, [])
    if DEFAULT_TARGET in targets:
        raise Refusal(TOOL_FAILURE, f"{source} lists {targets[DEFAULT_TARGET]} before any Running header")
    for target, names in targets.items():
        if target not in footers:
            raise Refusal(TOOL_FAILURE, f"{source} lacks the test count footer for {target}")
        if footers[target] != len(names):
            raise Refusal(TOOL_FAILURE, f"{source} counts {footers[target]} tests in {target} but lists {len(names)}")
        repeated = sorted(name for name, count in Counter(names).items() if count > 1)
        if repeated:
            raise Refusal(INVENTORY_MISMATCH, f"{source} lists {repeated} twice in {target}")
    return targets


def new_summary():
    return {"lines": 0, "passed": 0, "failed": 0, "ignored": 0, "filtered": 0, "ok": [], "FAILED": [], "ignored_names": [],
            "mixed": []}


def parse_summaries(text):
    """Parse each target's outcome lines and `test result:` summaries. A case run under `--nocapture` counts
    with the last outcome that arrives alone after it starts, committed when the next case starts, a target
    header or a summary follows, or the text ends; an outcome alone with no started case counts nothing."""
    summaries = {}
    current = DEFAULT_TARGET
    started = verdict = None

    def record(target, name, outcome):
        names = summaries.setdefault(target, new_summary())
        names["ignored_names" if outcome == "ignored" else outcome].append(name)

    def commit():
        nonlocal started, verdict
        if started is not None and verdict is not None:
            record(current, started, verdict)
        started = verdict = None

    for line in text.splitlines():
        stripped = line.strip()
        header = target_of(stripped)
        if header is not None:
            commit()
            current = header
            continue
        if INTERRUPTED.match(stripped):
            raise Refusal(EXECUTION_MISMATCH, f"cancel or timeout marker: {stripped!r}")
        outcome = OUTCOME.match(stripped)
        if outcome is not None:
            commit()
            record(current, outcome.group(1), outcome.group(3))
            continue
        finished = FINISHED.match(stripped) if started is not None else None
        if finished is not None:
            verdict = finished.group(1)
            continue
        begun = STARTED.match(stripped)
        if begun is not None:
            commit()
            started = begun.group(1)
            continue
        if not stripped.startswith("test result:"):
            continue
        commit()
        summary = SUMMARY.match(stripped)
        if summary is None:
            raise Refusal(EXECUTION_MISMATCH, f"malformed summary in {current}: {stripped!r}")
        if (summary.group(1) == "FAILED") != (int(summary.group(3)) != 0):
            raise Refusal(EXECUTION_MISMATCH, f"summary status disagrees with its failed count in {current}: {stripped!r}")
        counts = summaries.setdefault(current, new_summary())
        counts["lines"] += 1
        for key, group in (("passed", 2), ("failed", 3), ("ignored", 4), ("filtered", 6)):
            counts[key] += int(summary.group(group))
    commit()
    return summaries


def named_on(line, longest):
    """Each name of at most `longest` characters that `line` may hold in libtest's write `test NAME ... `, without
    the mode suffix libtest appends, and the place in the line where the text behind that write starts. A name
    longer than the longest one sought is none of them, so each `test ` is read for the ` ...` within that reach
    alone: the names of a line grow with its length and not with the pairs of its `test ` and ` ...`."""
    reach = longest + len(" - should panic ...")
    for start in (found.end() for found in re.finditer("test ", line)):
        for close in CLOSE.finditer(line, start, start + reach):
            if line[close.end():close.end() + 1] in ("", " "):
                yield MODE.sub("", line[start:close.start()]), close.end() + 1


def unread_lines(text):
    """Each target's lines of the run `text` that may hold libtest's `test NAME ... ` for some name, a line with
    `test ` and ` ...` in it, and are no outcome line, each with the words of `COUNTED` that stand on the lines
    behind it up to libtest's next line: an outcome line, the next such line, a summary or a target header."""
    unread, current, behind = {}, DEFAULT_TARGET, None
    for line in text.splitlines():
        stripped = line.strip()
        header = target_of(stripped)
        if header is not None:
            current, behind = header, None
        elif OUTCOME.match(stripped) or stripped.startswith("test result:"):
            behind = None
        elif " ..." in stripped and "test " in stripped:
            behind = set()
            unread.setdefault(current, []).append((stripped, behind))
        elif behind is not None:
            behind.update(word for word in COUNTED if word in stripped)
    return unread


def read_mixed(text, summaries, identities):
    """Count each case of `identities` whose outcome line in the run `text` another writer wrote into, in the
    `summaries` parsed from that text. libtest writes an outcome line in three writes, `test NAME ... `, the word
    and the line break, and a writer that shares its file or pipe, a child of some case on the standard error it
    inherits, can write ahead of the first and between any two. Each of the three then stands whole and the line
    reads as no outcome.

    A listed case with no outcome that reads counts as passed, or as ignored where the listing ignores it, when
    three things hold. Its name stands in libtest's own write on an unread line of its target. The word stands
    behind the name, on that line or a line up to libtest's next. And the names that read plus the names found so
    equal the count of the target's summaries, so no case is counted that libtest did not count: a case whose
    word was `FAILED` leaves the passed count one short of the names, and none of them counts. The summary's
    `mixed` names each case counted here. The text is read a second time only where a listed case lacks an
    outcome."""
    unread = None
    for target, listed in identities.items():
        summary = summaries.get(target)
        if summary is None:
            continue
        read = {*summary["ok"], *summary["FAILED"], *summary["ignored_names"]}
        if all(expected <= read for expected in listed):
            continue
        unread = unread_lines(text) if unread is None else unread
        missing = set().union(*listed) - read
        longest = max(map(len, missing))
        words = {}
        for line, behind in unread.get(target, []):
            last = {word: line.rfind(word) for word in COUNTED}
            for name, rest in named_on(line, longest):
                if name in missing:
                    words.setdefault(name, set()).update(
                        word for word in COUNTED if last[word] >= rest or word in behind)
        for word, names, count, expected in zip(COUNTED, (summary["ok"], summary["ignored_names"]),
                                                (summary["passed"], summary["ignored"]), listed):
            found = sorted(name for name in expected - read if word in words.get(name, ()))
            if found and len(names) + len(found) == count:
                names += found
                summary["mixed"] += found


def names_list(value):
    return isinstance(value, list) and all(isinstance(name, str) for name in value) and len(set(value)) == len(value)


def check_required(scope, declared, anchors=True):
    """Check `scope`'s `required` map: each target's witnesses name nonempty unique modules and a unique tests
    list and, with `anchors`, tests or a catalog job."""
    required = declared.get("required", {})
    if not isinstance(required, dict):
        return f"{scope} needs a required map"
    for target, witnesses in required.items():
        if (
            target not in declared["targets"]
            or not isinstance(witnesses, dict)
            or not {"modules", "tests"} <= set(witnesses) <= {"modules", "tests", "catalog", "unbuilt"}
            or not names_list(witnesses["modules"])
            or not witnesses["modules"]
            or not names_list(witnesses["tests"])
            or not isinstance(witnesses.get("catalog", ""), str)
            or not isinstance(witnesses.get("unbuilt", {}), dict)
            or not all(arch in ISA_ARCHES and names_list(names) and names for arch, names in witnesses.get("unbuilt", {}).items())
        ):
            return f"{scope} needs nonempty unique required modules and tests lists for a declared target, not {target}"
        if anchors and not (witnesses["tests"] or witnesses.get("catalog")):
            return f"{scope} needs required tests or a catalog job for {target}"
    return None


def check_asan(inventory, owners):
    """Check the asan entry: a nonempty list of declared ordinary targets and its required witnesses, which name
    every target it lists."""
    asan = inventory.get(ASAN)
    if not isinstance(asan, dict) or not names_list(asan.get("targets")) or not asan["targets"]:
        return "the asan entry needs a nonempty unique targets list"
    outside = sorted(set(asan["targets"]) - set(owners))
    if outside:
        return f"the asan entry names targets outside the ordinary crates: {outside}"
    problem = check_required("the asan entry", asan, anchors=False)
    if problem:
        return problem
    unrequired = sorted(set(asan["targets"]) - set(asan.get("required", {})))
    if unrequired:
        return f"the asan entry requires no witnesses of its targets {unrequired}"
    return None


def check_inventory(inventory):
    if not isinstance(inventory, dict) or not {"baseline", "loom", "ordinary", "miri"} <= inventory.keys():
        return "it lacks the baseline and the loom, ordinary and miri cfgs"
    if not isinstance(inventory["baseline"], str) or not REVISION.fullmatch(inventory["baseline"]):
        return "the baseline must be a 40-digit lowercase hexadecimal revision"
    if not isinstance(inventory["loom"], dict) or not isinstance(inventory["ordinary"], dict):
        return "the loom and ordinary cfgs must be maps"
    for module, declared in inventory["loom"].items():
        if not isinstance(declared, dict) or not isinstance(declared.get("target"), str) or not names_list(declared.get("tests")):
            return f"loom module {module} needs a target and a unique tests list"
    miri = inventory["miri"]
    if (
        not isinstance(miri, dict)
        or not isinstance(miri.get("crate"), str)
        or not isinstance(miri.get("target"), str)
        or not names_list(miri.get("tests"))
        or not miri["tests"]
    ):
        return "the miri cfg needs a crate, a target and a nonempty unique tests list"
    sweep = inventory.get("miri_sweep")
    if (
        not isinstance(sweep, dict)
        or not names_list(sweep.get("tests"))
        or not sweep["tests"]
        or not isinstance(sweep.get("seeds"), int)
        or isinstance(sweep["seeds"], bool)
        or sweep["seeds"] < 1
    ):
        return "the miri_sweep entry needs a nonempty unique tests list and a positive seed count"
    for entry in SCOPED.values():
        scoped = inventory.get(entry)
        if (
            not isinstance(scoped, dict)
            or not isinstance(scoped.get("crate"), str)
            or not isinstance(scoped.get("target"), str)
            or not names_list(scoped.get("tests"))
            or not scoped["tests"]
        ):
            return f"the {entry} entry needs a crate, a target and a nonempty unique tests list"
    owners, jobs = {}, {}
    for crate, declared in inventory["ordinary"].items():
        if not isinstance(declared, dict) or not names_list(declared.get("targets")):
            return f"crate {crate} needs a targets list"
        for target in declared["targets"]:
            if target in owners:
                return f"target {target} is declared by crates {owners[target]} and {crate}"
            owners[target] = crate
        problem = check_required(f"crate {crate}", declared)
        if problem:
            return problem
        shared = declared.get("unit_tests")
        if shared is not None and (not names_list(shared) or len(shared) < 2 or not set(shared) <= set(declared["targets"])):
            return f"crate {crate} needs two or more of its targets as the unit_tests that share its module tree"
        for target, witnesses in declared.get("required", {}).items():
            job = witnesses.get("catalog")
            if job and job in jobs:
                return f"targets {jobs[job]} and {target} both hold the catalog's {job} tests"
            if job:
                jobs[job] = target
    ignores = [name for name in ("ignored",) if name in miri]
    ignores += [f"loom {module}" for module, declared in inventory["loom"].items() if "ignored" in declared]
    ignores += [f"crate {crate}" for crate, declared in inventory["ordinary"].items() if "ignored" in declared]
    if ignores:
        return f"{', '.join(ignores)} declare ignores; the registry declares every ignore"
    for entry in SCOPED.values():
        scoped = inventory[entry]
        crate = inventory["ordinary"].get(scoped["crate"])
        if crate is None or scoped["target"] not in crate["targets"]:
            return f"the {entry} entry names target {scoped['target']} outside crate {scoped['crate']}"
    problem = check_qualified(inventory)
    if problem:
        return problem
    return check_asan(inventory, owners)


TEST_KINDS, FUZZ_TARGETS = ("campaign", "search", "cohort", "isa"), ("frame", "campaign", "record", "wire")
ISA_ARCHES = ("x86_64", "aarch64")


def positive(value):
    return isinstance(value, int) and not isinstance(value, bool) and value > 0


def compiled(value):
    try:
        return re.compile(value)
    except (re.error, TypeError):
        return None


def members_of(row):
    """The members a row's member lines must name: each member, followed by ` seed N` for each declared seed."""
    return [f"{member} seed {seed}" for member in row["members"] for seed in range(row["seeds"])] if "seeds" in row else row["members"]


def check_row(row, fuzz):
    """Return why a qualified row breaks the row schema, or None."""
    name = row.get("id") if isinstance(row, dict) else row
    if not isinstance(row, dict) or not isinstance(name, str):
        return f"qualified row {name!r} needs an id"
    if fuzz:
        good = row.get("target") in FUZZ_TARGETS and positive(row.get("seconds")) and positive(row.get("executions"))
        return None if good else f"fuzz row {name} needs a target of {list(FUZZ_TARGETS)}, positive seconds and positive executions"
    if row.get("kind") not in TEST_KINDS or not names_list(row.get("tests")) or not row["tests"]:
        return f"row {name} needs a kind of {list(TEST_KINDS)} and a unique tests list"
    witnesses = row.get("witnesses", [])
    if not isinstance(witnesses, list) or None in map(compiled, [*witnesses, row.get("bound", "")]):
        return f"row {name} needs regular expressions for its witnesses and bound"
    if row["kind"] == "search" and "bound" not in row:
        return f"search row {name} needs a bound"
    if "members" not in row and "member" not in row and row["kind"] != "cohort" and name not in FLEET_JUDGES:
        return None if witnesses else f"row {name} needs a witness or members"
    member = compiled(row.get("member"))
    if not names_list(row.get("members")) or not row["members"]:
        return f"row {name} needs unique members"
    if member is None or member.groups != 1:
        return f"row {name} needs a member expression with one group"
    if "seeds" in row and not positive(row["seeds"]):
        return f"row {name} needs positive seeds"
    return check_fleet_table(row) if name == "fleet-scenarios" else None


def check_qualified(inventory):
    """Return why the `qualified` map breaks its schema, or None."""
    lanes, ids = inventory.get("qualified"), Counter()
    if not isinstance(lanes, dict) or not lanes:
        return "the qualified entry needs a map of lanes"
    for lane, declared in lanes.items():
        if not isinstance(declared, dict) or declared.get("tier") not in ("pr", "nightly") or not isinstance(declared.get("rows"), list) or not declared["rows"]:
            return f"qualified lane {lane} needs a tier of pr or nightly and rows"
        fuzz = "target" not in declared
        problem = next(filter(None, (check_row(row, fuzz) for row in declared["rows"])), None)
        if problem:
            return problem
        ids.update(row["id"] for row in declared["rows"])
        names = [row["target"] for row in declared["rows"]] if fuzz else selection_of(declared)
        repeated = sorted(name for name, count in Counter(names).items() if count > 1)
        if repeated:
            return f"qualified lane {lane} names {repeated} in more than one row"
        if fuzz and sorted(names) != sorted(FUZZ_TARGETS):
            return f"fuzz lane {lane} needs one row for each target of {list(FUZZ_TARGETS)}"
        if fuzz:
            continue
        crate = inventory["ordinary"].get(declared.get("crate"))
        if crate is None or declared.get("target") not in crate["targets"] or not isinstance(declared.get("ignored"), bool):
            return f"qualified lane {lane} needs a crate, one of its targets and an ignored flag"
        isa = [row["kind"] == "isa" for row in declared["rows"]]
        if any(isa) and not (all(isa) and declared.get("arch") in ISA_ARCHES and names_list(declared.get("features"))
                             and declared["features"]):
            return f"qualified lane {lane} of isa rows needs only isa rows, an arch of {list(ISA_ARCHES)} and unique features"
    repeated = sorted(name for name, count in ids.items() if count > 1)
    return f"qualified row ids {repeated} repeat" if repeated else None


def cited_tests(record):
    """Return the test names a catalog record's `tests` list and its controls' `test` fields name."""
    tests = record.get("tests") if isinstance(record.get("tests"), list) else []
    controls = record.get("controls") if isinstance(record.get("controls"), list) else []
    return [t for t in tests if isinstance(t, str)] + [
        c["test"] for c in controls if isinstance(c, dict) and isinstance(c.get("test"), str)
    ]


def declare(inventory, registry, catalog):
    """Return the inventory with each cfg's ignores from the registry and each catalog target's controls from the catalog.

    A registry row's target names the ordinary target, the Loom module or the
    Miri target that ignores its test; a row for another target is an
    inventory mismatch. A required target that names a catalog job holds
    every test and control of that job's records that no other required
    target of its crate lists and the registry does not ignore for it, and
    its own list names only tests the catalog does not. A catalog test the
    registry ignores stays out so admission can refuse it by record. The
    target keeps its `catalog` job name, so a reader can tell the tests it
    derives from the ones the inventory lists itself. Each test lane of the
    `qualified` map selects only tests on its declared side of its target's
    registry rows: among them when it runs with `--ignored --exact`, outside
    them otherwise.
    """
    declared = copy.deepcopy(inventory)
    for declaration in declared["loom"].values():
        declaration["ignored"] = []
    declared["miri"]["ignored"] = []
    for crate in declared["ordinary"].values():
        crate["ignored"] = {}
    owners = {target: crate for crate in declared["ordinary"].values() for target in crate["targets"]}
    sanitized = {target: [] for target in declared[ASAN]["targets"]}
    for (cfg, target, name) in registry:
        if cfg == "loom" and target in declared["loom"]:
            declared["loom"][target]["ignored"].append(name)
        elif cfg == "miri" and target == declared["miri"]["target"]:
            declared["miri"]["ignored"].append(name)
        elif cfg == "ordinary" and target in owners:
            owners[target]["ignored"].setdefault(target, []).append(name)
        elif cfg == ASAN and target in sanitized:
            sanitized[target].append(name)
        else:
            raise Refusal(INVENTORY_MISMATCH, f"registry row {name} names {cfg} target {target}, which the inventory does not declare")
    for module, declaration in declared["loom"].items():
        if not set(declaration["ignored"]) <= set(declaration["tests"]):
            raise Refusal(INVENTORY_MISMATCH, f"loom module {module} ignores tests it does not declare")
    miri = declared["miri"]
    for scope, tests in (("miri cfg", miri["tests"]), ("miri sweep", declared["miri_sweep"]["tests"])):
        if set(tests) & set(miri["ignored"]):
            raise Refusal(INVENTORY_MISMATCH, f"the {scope} selects tests the interpreter ignores: {sorted(set(tests) & set(miri['ignored']))}")
    for crate, declaration in declared["ordinary"].items():
        derive_witnesses(f"crate {crate}", declaration.get("required", {}), declaration["ignored"], catalog)
    asan = declared[ASAN]
    asan["ignored"] = {}
    for target in asan["targets"]:
        ordinary = owners[target]["ignored"].get(target, [])
        repeated = sorted(set(sanitized[target]) & set(ordinary))
        if repeated:
            raise Refusal(INVENTORY_MISMATCH, f"the asan registry rows repeat ordinary ignores of {target}: {repeated}")
        asan["ignored"][target] = ordinary + sanitized[target]
    derive_witnesses("the asan entry", asan["required"], asan["ignored"], catalog)
    for entry in SCOPED.values():
        scoped = declared[entry]
        unignored = sorted(set(scoped["tests"]) - set(declared["ordinary"][scoped["crate"]]["ignored"].get(scoped["target"], [])))
        if unignored:
            raise Refusal(INVENTORY_MISMATCH, f"the {entry} entry selects tests its target does not ignore: {unignored}")
    for lane, declaration in declared["qualified"].items():
        if "target" not in declaration:
            continue
        names = set(selection_of(declaration))
        ignores = set(declared["ordinary"][declaration["crate"]]["ignored"].get(declaration["target"], []))
        wrong = sorted(names - ignores if declaration["ignored"] else names & ignores)
        if wrong:
            raise Refusal(INVENTORY_MISMATCH, f"qualified lane {lane} selects tests on the wrong side of its target's ignores: {wrong}")
    return declared


def unbuilt(witnesses, arch):
    """The name prefixes of the modules a target's `witnesses` declare `unbuilt` for `arch`: none for no `arch`."""
    return tuple(module + "::" for module in witnesses.get("unbuilt", {}).get(arch, []))


def derive_witnesses(scope, required, ignored, catalog):
    """Refuse a required control `scope` ignores and an `unbuilt` declaration under which no cited test of a
    record of the target's catalog job is a runnable control of the architecture, and extend each target that
    names a catalog job with that job's cited tests the other targets omit and the registry does not ignore."""
    for target, witnesses in required.items():
        ignored_controls = set(witnesses["tests"]) & set(ignored.get(target, []))
        if ignored_controls:
            raise Refusal(INVENTORY_MISMATCH, f"{scope} requires controls it ignores in {target}: {sorted(ignored_controls)}")
    for target, witnesses in required.items():
        job = witnesses.get("catalog")
        if not job:
            continue
        # A field of another shape contributes nothing here; admission refuses the record as malformed.
        named = list(dict.fromkeys(
            test for record in catalog.get("records", []) if isinstance(record, dict) and record.get("job") == job
            for test in cited_tests(record)
        ))
        repeated = sorted(set(witnesses["tests"]) & set(named))
        if repeated:
            raise Refusal(INVENTORY_MISMATCH, f"{scope} repeats catalog {job} tests in {target}: {repeated}")
        others = {name: w for other, w in required.items() if other != target for name in w["tests"]}
        for arch in sorted({arch for w in required.values() for arch in w.get("unbuilt", {})}):
            # A cited test holds its record on `arch` where a listing of `arch` must hold it as runnable: a test
            # this target does not ignore, outside the modules that the target requiring it declares unbuilt there.
            held = {
                test for test in named
                if test not in ignored.get(target, [])
                and not test.startswith(unbuilt(others.get(test, witnesses), arch))
            }
            bare = sorted(
                str(record.get("id")) for record in catalog.get("records", [])
                if isinstance(record, dict) and record.get("job") == job and cited_tests(record)
                and not held & set(cited_tests(record))
            )
            if bare:
                raise Refusal(INVENTORY_MISMATCH, f"{scope} declares unbuilt for {arch} every runnable test of the catalog {job} records {bare} in {target}")
        witnesses["tests"] += [name for name in named if name not in others and name not in ignored.get(target, [])]


def load_inventory(path):
    """Return the declared inventory: the committed file with its ignores from the registry and its catalog controls."""
    try:
        inventory = json.loads(read(path))
    except ValueError as error:
        raise Refusal(TOOL_FAILURE, f"unreadable inventory {path}: {error}") from error
    problem = check_inventory(inventory)
    if problem:
        raise Refusal(TOOL_FAILURE, f"malformed inventory {path}: {problem}")
    registry = load_registry(REGISTRY, inventory["baseline"])
    try:
        catalog = json.loads(read(CATALOG))
    except ValueError as error:
        raise Refusal(TOOL_FAILURE, f"unreadable catalog {CATALOG}: {error}") from error
    return declare(inventory, registry, catalog)


# The largest input `read` takes: a lane's run output, listing, inventory or manifest.
READ_BYTES = 256 << 20


def read(path):
    """The text of the regular file at `path`, its ANSI escapes removed, or a tool-failure Refusal: the open follows no
    link at the last component and never blocks, so a link, a FIFO or a device is refused unread, and a file over
    `READ_BYTES` is refused before any byte of it is read."""
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC)
        with os.fdopen(descriptor, "rb") as file:
            info = os.fstat(file.fileno())
            if not stat.S_ISREG(info.st_mode):
                raise Refusal(TOOL_FAILURE, f"unreadable input {path}: not a regular file")
            if info.st_size > READ_BYTES:
                raise Refusal(TOOL_FAILURE, f"unreadable input {path}: over {READ_BYTES} bytes")
            data = file.read(info.st_size + 1)
        if len(data) > info.st_size:
            raise Refusal(TOOL_FAILURE, f"unreadable input {path}: it grew while it was read")
        # Text mode's universal newlines, which the parsers read lines under.
        return ANSI.sub("", data.decode("utf-8").replace("\r\n", "\n").replace("\r", "\n"))
    except (OSError, UnicodeDecodeError) as error:
        raise Refusal(TOOL_FAILURE, f"unreadable input {path}: {error}") from error


def check_ignores(scope, names, listed_ignored, declared_ignored, report):
    undeclared = sorted(set(listed_ignored) - set(declared_ignored))
    if undeclared:
        raise Refusal(INVENTORY_MISMATCH, f"{scope} ignores undeclared tests {undeclared}", report)
    missing = sorted(set(declared_ignored) - set(listed_ignored))
    if missing:
        raise Refusal(INVENTORY_MISMATCH, f"{scope} declares ignores absent from the --ignored listing {missing}", report)
    absent = sorted(set(listed_ignored) - set(names))
    if absent:
        raise Refusal(INVENTORY_MISMATCH, f"{scope} ignores tests absent from the --list listing {absent}", report)


def check_ignored_capture(listing, ignored, report):
    lacking = sorted(set(listing) - set(ignored))
    if lacking:
        raise Refusal(TOOL_FAILURE, f"the --ignored listing lacks targets {lacking}", report)


def judge_loom(inventory, module, listing, ignored):
    declared = inventory["loom"].get(module)
    if declared is None:
        raise Refusal(TOOL_FAILURE, f"module {module!r} is not in the inventory")
    if len(set(listing) | set(ignored)) > 1:
        raise Refusal(INVENTORY_MISMATCH, f"module {module} listing spans targets {sorted(set(listing) | set(ignored))}")
    target = next(iter(listing), DEFAULT_TARGET)
    names = listing.get(target, [])
    report = {module: {"listed": len(names), "declared": len(declared["tests"]), "target": target}}
    if not names:
        raise Refusal(ZERO_SELECTION, f"module {module} listed no tests in --list", report)
    if target != declared["target"]:
        raise Refusal(INVENTORY_MISMATCH, f"module {module} listing names binary {target}, declared {declared['target']}", report)
    check_ignored_capture(listing, ignored, report)
    listed_ignored = ignored[target]
    missing = sorted(set(declared["tests"]) - set(names))
    if missing:
        raise Refusal(INVENTORY_MISMATCH, f"module {module} omits declared tests {missing}", report)
    extra = sorted(set(names) - set(declared["tests"]))
    if extra:
        raise Refusal(INVENTORY_MISMATCH, f"module {module} lists undeclared tests {extra}", report)
    check_ignores(f"module {module}", names, listed_ignored, declared["ignored"], report)
    report[module].update(
        runnable=len(names) - len(declared["ignored"]),
        declared_ignored=len(declared["ignored"]),
    )
    return report, {module: (set(names) - set(declared["ignored"]), set(declared["ignored"]))}


def module_counts(names, modules):
    return {module: sum(name.startswith(module + "::") for name in names) for module in modules}


def check_witnesses(target, runnable, required, report):
    """Refuse a listing whose runnable names omit a required module or control."""
    modules = module_counts(runnable, required["modules"])
    absent = sorted(module for module, count in modules.items() if count == 0)
    if absent:
        raise Refusal(INVENTORY_MISMATCH, f"{target} lists no runnable test of required modules {absent}", report)
    missing = sorted(set(required["tests"]) - runnable)
    if missing:
        raise Refusal(INVENTORY_MISMATCH, f"{target} omits required controls {missing}", report)
    report[target]["witnesses"] = {"runnable_modules": modules, "controls": sorted(required["tests"])}


def check_one_target(inventory, crates, listing, report):
    """Refuse a listing in which two of a crate's `unit_tests` targets list one test name. Those targets build the
    crate's unit tests from one module tree, each test in the one target that keeps it; a test that two of them list
    was compiled into both, as one whose attribute goes around the tree's `#[test]` is, and runs twice."""
    for crate in crates:
        seen = {}
        for target in inventory["ordinary"][crate].get("unit_tests", []):
            for name in listing.get(target, []):
                seen.setdefault(name, []).append(target)
        shared = {name: targets for name, targets in seen.items() if len(targets) > 1}
        if shared:
            name = min(shared)
            raise Refusal(INVENTORY_MISMATCH, f"{len(shared)} unit tests of {crate} are listed by more than one target, "
                                              f"{name} by {shared[name]}: a unit test builds in one target", report)


def built(target, names, required, ignored, arch, report):
    """What a build of `target` for `arch` compiles of its witnesses `required` and its declared ignores
    `ignored`: `required` without the modules at or below the modules it declares `unbuilt` for `arch` and
    without the controls under them, and `ignored` without the tests under them, after refusing a listing
    `names` that holds a test of those modules."""
    modules = unbuilt(required, arch)
    listed = sorted(name for name in names if name.startswith(modules))
    if listed:
        raise Refusal(INVENTORY_MISMATCH, f"{target} lists tests of modules unbuilt for {arch} {listed}", report)
    witnesses = dict(
        required,
        modules=[module for module in required["modules"] if not (module + "::").startswith(modules)],
        tests=[name for name in required["tests"] if not name.startswith(modules)],
    )
    return witnesses, [name for name in ignored if not name.startswith(modules)]


def judge_ordinary(inventory, crates, targets, listing, ignored, entry=None, arch=None):
    """Judge the listings of `crates`' targets, or of `targets` among them, against the crates' required
    witnesses and ignores, or against the `required` witnesses and `ignored` tests of `entry` when given."""
    declared_targets, declared_ignored, required = set(), {}, {}
    for crate in crates:
        if crate not in inventory["ordinary"]:
            raise Refusal(TOOL_FAILURE, f"crate {crate!r} is not in the inventory")
        declared_targets |= set(inventory["ordinary"][crate]["targets"])
        declared_ignored.update(inventory["ordinary"][crate]["ignored"])
        required.update(inventory["ordinary"][crate].get("required", {}))
    if entry is not None:
        declared_ignored.update(entry["ignored"])
        required = dict(entry["required"])
    if targets:
        unknown = sorted(set(targets) - declared_targets)
        if unknown:
            raise Refusal(TOOL_FAILURE, f"targets {unknown} are not declared for crates {crates}")
        declared_targets = set(targets)
    report, identities = {}, {}
    if sum(len(names) for names in listing.values()) == 0:
        raise Refusal(ZERO_SELECTION, "the --list listing holds no tests", report)
    missing = sorted(declared_targets - set(listing))
    if missing:
        raise Refusal(INVENTORY_MISMATCH, f"declared targets absent from the --list listing {missing}", report)
    extra = sorted(set(listing) - declared_targets)
    if extra:
        raise Refusal(INVENTORY_MISMATCH, f"the --list listing holds undeclared targets {extra}", report)
    stray = sorted(set(ignored) - set(listing))
    if stray:
        raise Refusal(INVENTORY_MISMATCH, f"the --ignored listing names targets absent from --list {stray}", report)
    check_ignored_capture(listing, ignored, report)
    check_one_target(inventory, crates, listing, report)
    witnesses = {}
    for target, names in listing.items():
        expected = declared_ignored.get(target, [])
        if target in required:
            witnesses[target], expected = built(target, names, required[target], expected, arch, report)
        report[target] = {"listed": len(names), "runnable": len(names) - len(expected), "declared_ignored": len(expected)}
        check_ignores(target, names, ignored[target], expected, report)
        identities[target] = (set(names) - set(expected), set(expected))
    if sum(counts["runnable"] for counts in report.values()) == 0:
        raise Refusal(ZERO_SELECTION, "the --list listing holds no runnable tests", report)
    for target in sorted(witnesses):
        check_witnesses(target, identities[target][0], witnesses[target], report)
    return report, identities


def judge_asan(inventory, listing, ignored):
    """Judge the sanitized lane's listings: the asan entry's targets with its own witnesses, ignoring what their
    ordinary and asan registry rows ignore."""
    asan = inventory[ASAN]
    crates = sorted(crate for crate, declared in inventory["ordinary"].items() if set(declared["targets"]) & set(asan["targets"]))
    return judge_ordinary(inventory, crates, asan["targets"], listing, ignored, entry=asan)


def judge_miri(inventory, listing, ignored, selection):
    declared = inventory["miri"]
    target = declared["target"]
    report = {target: {"listed": sum(len(names) for names in listing.values()), "selected": len(selection)}}
    if report[target]["listed"] == 0:
        raise Refusal(ZERO_SELECTION, "the --list listing holds no tests", report)
    if set(listing) != {target}:
        raise Refusal(INVENTORY_MISMATCH, f"the miri listing spans targets {sorted(listing)}, declared {target}", report)
    check_ignored_capture(listing, ignored, report)
    names, listed_ignored = listing[target], ignored[target]
    missing = sorted(set(selection) - set(names))
    if missing:
        raise Refusal(INVENTORY_MISMATCH, f"{target} omits selected tests {missing}", report)
    selected_ignored = sorted(set(selection) & set(listed_ignored))
    if selected_ignored:
        raise Refusal(INVENTORY_MISMATCH, f"{target} ignores selected tests {selected_ignored}", report)
    check_ignores(target, names, listed_ignored, declared["ignored"], report)
    report[target].update(runnable=len(selection), declared_ignored=0, interpreter_ignored=len(listed_ignored))
    return report, {target: (set(selection), set())}


def selection_of(declared):
    """The exact IDs a qualified test lane runs: every test of its rows."""
    return [test for row in declared["rows"] for test in row["tests"]]


def judge_scoped(inventory, cfg, listing, ignored):
    """Judge a scoped lane's listings: its entry's one target, whose declared ignores hold the IDs it selects."""
    declared = inventory[SCOPED[cfg]]
    return judge_selection(inventory, cfg, declared["crate"], declared["target"], declared["tests"], True, listing, ignored)


def judge_qualified(inventory, lane, listing, ignored):
    """Judge a qualified test lane's listings: its one target, with its selection on its declared side of the ignores."""
    declared = inventory["qualified"][lane]
    return judge_selection(inventory, lane, declared["crate"], declared["target"], selection_of(declared), declared["ignored"], listing, ignored)


def judge_selection(inventory, lane, crate, target, selection, among_ignored, listing, ignored):
    """Judge listings of one target for `lane`'s exact selection, which lies among the target's ignores when
    `among_ignored` and outside them otherwise."""
    report = {target: {"listed": sum(len(names) for names in listing.values()), "selected": len(selection)}}
    if report[target]["listed"] == 0:
        raise Refusal(ZERO_SELECTION, "the --list listing holds no tests", report)
    if set(listing) != {target}:
        raise Refusal(INVENTORY_MISMATCH, f"the {lane} listing spans targets {sorted(listing)}, declared {target}", report)
    check_ignored_capture(listing, ignored, report)
    expected = inventory["ordinary"][crate]["ignored"].get(target, [])
    check_ignores(target, listing[target], ignored[target], expected, report)
    side = set(ignored[target]) if among_ignored else set(listing[target]) - set(ignored[target])
    absent = sorted(set(selection) - side)
    if absent:
        raise Refusal(INVENTORY_MISMATCH, f"{target} lists no {'ignored' if among_ignored else 'runnable'} tests {absent}", report)
    report[target].update(runnable=len(selection), declared_ignored=0)
    return report, {target: (set(selection), set())}


# A count of the fleet rows' lines has at most nine digits, so each converts to an integer. A run line's credit holds no
# `;`, so its pattern meets one credit a line and reads the line in time linear in its length.
FLEET_SCENARIO_LINE = "fleet: scenario "
FLEET_SCENARIO = re.compile(r"^fleet: scenario ([a-z0-9-]+) root ([0-9]{1,9}) profile (\S+): (.*); credit ([^;]*); "
                            r"situations ([0-9]{1,9}) of ([0-9]{1,9}); identity [0-9a-f]{16}$")
# A verdict of a hostile run line: its name, then its word, a pass, an unrun with its reason or a failure with its rule
# and place.
FLEET_VERDICT = re.compile(r"([a-z ]+) (pass|unrun \[.*|FAIL \[.*)")
FLEET_SCENARIO_COUNT = "fleet: scenarios: "
FLEET_SCENARIO_TOTALS = re.compile(r"^fleet: scenarios: ([0-9]{1,9}) legal runs passed and ([0-9]{1,9}) hostile runs ended in their required "
                                   r"outcome on roots ([0-9]{1,9}) to ([0-9]{1,9}), ")
FLEET_SITUATIONS = "fleet: situations reached: "
FLEET_CYCLE_LINE = "fleet: cycles root "
FLEET_CYCLE = re.compile(r"^fleet: cycles root [0-9]+ profile legal: (.*); credit pass; situations [0-9]+ of [0-9]+; identity [0-9a-f]{16}$")
FLEET_CYCLE_CENSUS_LINE = "fleet: cycles census: "
FLEET_CYCLE_CENSUS = re.compile(r"^fleet: cycles census: covered ([0-9]{1,9}) gap ([0-9]{1,9}) undecided [0-9]+ not-required [0-9]+; "
                                r"gaps (\[.*\])$")
FLEET_CYCLE_COMPOSED = "fleet: cycles composed: "
FLEET_CYCLE_COUNT = "fleet: cycles: "
FLEET_CYCLE_TOTALS = re.compile(r"^fleet: cycles: ([0-9]{1,9}) runs of ([0-9]{1,9}) rounds passed and replayed; .*; "
                                r"untouched shards passed in ([0-9]{1,9}) runs; ")
# The zones of the drawn cycles' layout (`Config::large`); a test of the fleet module reads it here.
FLEET_CYCLE_ZONES = 2
# The reconcilers a zone of the drawn cycles on two reconcilers a zone (`cycles::reconciled_config`); the same test
# reads it here.
FLEET_CYCLE_RECONCILERS = 2
# The most rounds of a kind one run of the drawn cycles draws: one zone loss, one volume loss and one control-plane
# outage a zone.
FLEET_CYCLE_MOST = {"zone-loss": 1, "volume-loss-released": 1, "control-plane-outage": FLEET_CYCLE_ZONES}
# The crash-window census's required sites, as its gap list names them: the host-or-device class's persistence and
# response sites.
FLEET_CYCLE_SITES = ("HostOrDevice/qualified-persistence", "HostOrDevice/external-response-observation")


def closing_line(lines, start, reasons):
    """The one line that starts with `start`, or None; a second such line is a reason, so the line a judge reads is
    the line the row's witness matched."""
    found = [line for line in lines if line.startswith(start)]
    if len(found) > 1:
        reasons.append(f"{len(found)} lines start with {start!r}")
    return found[0] if len(found) == 1 else None


def counts_of(line, prefix):
    """The counts of a `prefix` line of `name N` items, or None when an item has no count."""
    items = line[len(prefix):].split(", ")
    found = [re.fullmatch(r"[a-z0-9-]+ ([0-9]{1,9})", item) for item in items]
    return [int(item.group(1)) for item in found if item] if all(found) else None


def count(value):
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


def verdict_names(value):
    """Whether `value` lists one verdict name or more, none twice, each as a run line prints it: lower-case words with
    one blank between them. A name of blanks, or one that ends in a blank, would bind a verdict no run judges."""
    return names_list(value) and bool(value) and all(re.fullmatch(r"[a-z]+(?: [a-z]+)*", name) for name in value)


def check_fleet_table(row):
    """Return why the fleet-scenarios row's tables of judged verdicts and hostile outcomes break their schema or name
    other scenarios than the row's members, or None."""
    groups, hostile = row.get("judged"), row.get("hostile")
    good = isinstance(groups, list) and groups and all(
        isinstance(group, dict) and verdict_names(group.get("verdicts")) and names_list(group.get("scenarios"))
        and count(group.get("situations")) for group in groups)
    names = [name for group in groups for name in group["scenarios"]] if good else []
    good = good and len(names) == len(set(names)) and isinstance(hostile, dict) and hostile and not set(hostile) & set(names)
    good = good and set(names) | set(hostile) == {member.rsplit(" root ", 1)[0] for member in row["members"]}
    good = good and all(isinstance(outcome, dict) and isinstance(outcome.get("profile"), str) and outcome["profile"] != "legal"
                        and isinstance(outcome.get("credit"), str) and outcome["credit"]
                        and verdict_names(outcome.get("verdicts")) and count(outcome.get("situations")) for outcome in hostile.values())
    return None if good else (f"row {row['id']} needs a judged table of unique scenarios and the hostile outcomes, verdicts and "
                              "situation counts of other scenarios, the two holding exactly the scenarios its members name")


def judge_fleet_scenarios(row, lines):
    """The reasons the fleet catalog's run lines disagree with the row's table or with their closing totals: each legal
    run names its scenario's verdicts, in their order, each with the word `pass`, and reaches every situation it
    requires; each hostile run of each listed scenario, once a root, ends under its profile in exactly its credit,
    reaches its count of situations and names its scenario's verdicts, in their order, each with its word, and the
    first verdict it fails reads its credit, which names a failure only where the line fails a verdict; every scenario
    line has the run line's form; the count line counts the legal and hostile lines, the situations line sums the
    situations the lines reached, and each of the two stands once."""
    judged = {name: (group["verdicts"], group["situations"]) for group in row["judged"] for name in group["scenarios"]}
    reasons, runs, hostile, reached = [], Counter(), Counter(), 0
    for found in filter(None, map(FLEET_SCENARIO.match, lines)):
        name, root, profile, verdicts, credit, hit, required = found.groups()
        run, hit, required = f"{name} root {root}", int(hit), int(required)
        reached += hit
        runs[profile == "legal"] += 1
        if profile == "legal":
            want = judged.get(name)
            names = [verdict.removesuffix(" pass") if verdict.endswith(" pass") else None for verdict in verdicts.split("; ")]
            if want is None:
                reasons.append(f"{run} is no legal scenario of the row")
            elif (names, required) != (want[0], want[1]):
                reasons.append(f"{run} judges {names} of {required} situations, the row {want[0]} of {want[1]}")
        else:
            hostile[(name, int(root))] += 1
            want = row["hostile"].get(name)
            if want is None or profile != want["profile"] or credit != want["credit"]:
                reasons.append(f"{run} ends in credit {credit} under {profile}, not its required outcome")
            elif required != want["situations"]:
                reasons.append(f"{run} requires {required} situations, the row {want['situations']}")
            else:
                found = [FLEET_VERDICT.fullmatch(verdict) for verdict in verdicts.split("; ")]
                names = [verdict and verdict.group(1) for verdict in found]
                words = [verdict.group(2) for verdict in found if verdict]
                # A hostile entry's credit is the first verdict its run fails or, with none failed, the hostile unrun:
                # the first failure a credited line names carries the credit's words, and a credit that names a
                # failure stands on a verdict the line fails.
                failed = next((word for word in words if word.startswith("FAIL ")), None)
                if names != want["verdicts"]:
                    reasons.append(f"{run} judges {names}, the row {want['verdicts']}")
                elif failed != (credit if credit.startswith("FAIL ") else None):
                    fails = f"a verdict by {failed}" if failed else "no verdict"
                    reasons.append(f"{run} fails {fails}, not by its credit {credit}")
        if hit != required:
            reasons.append(f"{run} reached {hit} of {required} situations")
    unread = sum(1 for line in lines if line.startswith(FLEET_SCENARIO_LINE) and not FLEET_SCENARIO.match(line))
    if unread:
        reasons.append(f"{unread} scenario lines are outside the run line's form")
    totals = FLEET_SCENARIO_TOTALS.match(closing_line(lines, FLEET_SCENARIO_COUNT, reasons) or "")
    if totals:
        legal, hostiles, first, last = map(int, totals.groups())
        if (legal, hostiles) != (runs[True], runs[False]):
            reasons.append(f"the count line names {legal} legal and {hostiles} hostile runs, the lines {runs[True]} and {runs[False]}")
        # Each hostile scenario stands once on each root of the range: every hostile line names a scenario of the table
        # and a root of the range once, and the lines number the scenarios times the roots.
        stray = sorted(run for run, count in hostile.items()
                       if count != 1 or run[0] not in row["hostile"] or not first <= run[1] <= last)
        wanted = len(row["hostile"]) * (last - first + 1)
        if stray or len(hostile) != wanted:
            reasons.append(f"{len(hostile)} hostile runs, {stray[:8]} among those repeated or outside roots {first} to {last}, "
                           f"where the row's hostile scenarios need {wanted}")
    situations = closing_line(lines, FLEET_SITUATIONS, reasons)
    counted = counts_of(situations, FLEET_SITUATIONS) if situations else None
    if situations and (counted is None or sum(counted) != reached):
        reasons.append(f"the situations line counts {counted and sum(counted)}, the lines reached {reached}")
    return reasons


def judge_fleet_cycles(row, lines):
    """The reasons the drawn cycles' lines disagree: every root line has the form of a passing legal run, the totals
    line counts the runs and the runs whose untouched-shards check passed, the composed kinds sum to one a round of
    every run and count no kind of `FLEET_CYCLE_MOST` more often than the runs draw it at most, the crash census places each required site as covered or gap and names each gap's site once, and each
    of the three closing lines stands once."""
    del row
    judged = [found.group(1) for found in map(FLEET_CYCLE.match, lines) if found]
    untouched = sum("untouched shards pass" in verdicts.split("; ") for verdicts in judged)
    reasons = []
    unread = sum(1 for line in lines if line.startswith(FLEET_CYCLE_LINE) and not FLEET_CYCLE.match(line))
    if unread:
        reasons.append(f"{unread} cycles lines are outside the form of a passing legal run")
    totals = FLEET_CYCLE_TOTALS.match(closing_line(lines, FLEET_CYCLE_COUNT, reasons) or "")
    composed = closing_line(lines, FLEET_CYCLE_COMPOSED, reasons)
    if totals:
        runs, rounds, passed = map(int, totals.groups())
        if (runs, passed) != (len(judged), untouched):
            reasons.append(f"the totals line names {runs} runs and {passed} untouched passes, the lines {len(judged)} and {untouched}")
        counted = counts_of(composed, FLEET_CYCLE_COMPOSED) if composed else None
        if composed and (counted is None or sum(counted) != runs * rounds):
            reasons.append(f"the composed kinds count {counted and sum(counted)} rounds, {runs} runs of {rounds} rounds")
        # A kind the line names in more than one item counts the rounds of all of them.
        named = Counter()
        for item in composed[len(FLEET_CYCLE_COMPOSED):].split(", ") if composed and counted else ():
            kind, drawn = item.rsplit(" ", 1)
            named[kind] += int(drawn)
        over = [kind for kind, most in FLEET_CYCLE_MOST.items() if named[kind] > most * runs]
        if over:
            reasons.append(f"the composed kinds {over} count more rounds than the {runs} runs draw at most")
    census = FLEET_CYCLE_CENSUS.match(closing_line(lines, FLEET_CYCLE_CENSUS_LINE, reasons) or "")
    if census:
        covered, gap = int(census.group(1)), int(census.group(2))
        # A list the decoder refuses, nested past its depth or holding a number past the integer limit included, names no gap.
        try:
            gaps = json.loads(census.group(3))
        except (ValueError, RecursionError):
            gaps = None
        # The gap list names `gap` of the required sites, each once.
        listed = isinstance(gaps, list) and len(gaps) == gap == sum(site in gaps for site in FLEET_CYCLE_SITES)
        if covered + gap != len(FLEET_CYCLE_SITES) or not listed:
            reasons.append(f"the census places {covered} covered and {gap} gap of {len(FLEET_CYCLE_SITES)} sites and lists gaps {gaps}")
    return reasons


# The drawn cycles' link delay holds a pair of hosts delayed for this many host rounds (`cycles::LINK_ROUNDS`), and a
# run of the drawn cycles draws this many rounds (`cycles::ROUNDS`); a test of the fleet module reads both here.
FLEET_LINK_ROUNDS = 40
FLEET_CYCLE_ROUNDS = 16
FLEET_COUNT = "([0-9]{1,9})"
FLEET_COUNTS = r"\[(?P<held>(?:[0-9]{1,9}(?:, [0-9]{1,9})*)?)\]"
# Each set of the drawn cycles with one change, by row id: the lines' prefix; the root line, whose first group is the
# root and whose later groups are counts, or a bracketed list of counts for the delay's rounds; the closing line,
# whose first group is the run count and whose later groups are totals; the rule each root's counts keep; the root
# count of the drawn faults, which a root's rounds bound; the root counts each closing total sums, in order; and the
# totals that must each reach 1.
FLEET_CYCLE_SETS = {
    "fleet-cycles-delay": {
        "prefix": "fleet: cycles-delay",
        "root": re.compile(rf"^fleet: cycles-delay root {FLEET_COUNT}: credit pass; link delays {FLEET_COUNT}; delayed rounds {FLEET_COUNT} messages {FLEET_COUNT}; rounds by delay {FLEET_COUNTS}; identity [0-9a-f]{{16}}$"),
        "closing": re.compile(rf"^fleet: cycles-delay: {FLEET_COUNT} runs of {FLEET_CYCLE_ROUNDS} rounds under link delays passed and replayed; link delays {FLEET_COUNT}; delayed rounds {FLEET_COUNT}; messages sent under a delay {FLEET_COUNT}$"),
        # Each drawn delay held its own window for its rounds, and the run sent a message under one; a run that drew
        # none delayed neither a round nor a message.
        "keeps": lambda drawn, rounds, messages, held: (rounds, messages, held) == (0, 0, ()) if drawn == 0
        else len(held) == drawn and min(held) >= FLEET_LINK_ROUNDS and sum(held) == rounds and messages > 0,
        "drawn": 0,
        "summed": (0, 1, 2),
        "nonzero": (0, 1, 2),
    },
    "fleet-cycles-errors": {
        "prefix": "fleet: cycles-errors",
        "root": re.compile(rf"^fleet: cycles-errors root {FLEET_COUNT}: credit pass; error windows {FLEET_COUNT}; failed commands {FLEET_COUNT}; identity [0-9a-f]{{16}}$"),
        "closing": re.compile(rf"^fleet: cycles-errors: {FLEET_COUNT} runs of {FLEET_CYCLE_ROUNDS} rounds under device-error windows passed and replayed; error windows {FLEET_COUNT}; failed commands {FLEET_COUNT}$"),
        "keeps": lambda windows, commands: commands == 0 if windows == 0 else commands >= 1,
        "drawn": 0,
        "summed": (0, 1),
        "nonzero": (0, 1),
    },
    "fleet-cycles-reconcilers": {
        "prefix": "fleet: cycles-reconcilers",
        "root": re.compile(rf"^fleet: cycles-reconcilers root {FLEET_COUNT}: credit pass; reconcilers ticked {FLEET_COUNT}; reconciler faults {FLEET_COUNT} reached {FLEET_COUNT}; identity [0-9a-f]{{16}}$"),
        "closing": re.compile(rf"^fleet: cycles-reconcilers: {FLEET_COUNT} runs of {FLEET_CYCLE_ROUNDS} rounds on two reconcilers a zone passed and replayed; reconciler faults {FLEET_COUNT}, each reaching its named reconciler$"),
        # Every reconciler of the layout ticked, and each drawn fault reached its named reconciler.
        "keeps": lambda ticked, faults, reached: ticked == FLEET_CYCLE_RECONCILERS * FLEET_CYCLE_ZONES and reached == faults,
        "drawn": 1,
        "summed": (1,),
        "nonzero": (0,),
    },
}


def cycle_counts(found):
    """The counts of a set's root line after its root: an integer for each count and a tuple for a named list."""
    lists = set(found.re.groupindex.values())
    return tuple(tuple(int(item) for item in group.split(", ") if item) if at in lists else int(group)
                 for at, group in enumerate(found.groups()[1:], start=2))


def judge_fleet_cycle_set(row, lines):
    """The reasons a set of the drawn cycles' lines disagree: every line that names the set's prefix, followed by a
    space, a colon or nothing, is a root line in the set's form or its one closing line in the form; each root's
    counts keep the set's rule and draw no more faults than a run has rounds; and the closing line counts the root
    lines and holds the sums of the root counts the set's table names, each total the table names at least 1."""
    form = FLEET_CYCLE_SETS[row["id"]]
    prefix = form["prefix"]
    reasons = []
    named = [line for line in lines if line.startswith(prefix) and line[len(prefix):len(prefix) + 1] in (" ", ":", "")]
    roots = [found for found in map(form["root"].match, named) if found]
    candidates = [line for line in named if line.startswith(prefix + ":")]
    unread = len(named) - len(roots) - len(candidates)
    if unread:
        reasons.append(f"{unread} {prefix} lines are neither root lines in the form nor its closing line")
    counts = [cycle_counts(found) for found in roots]
    kept = [roots[at].group(1) for at, of in enumerate(counts)
            if of[form["drawn"]] > FLEET_CYCLE_ROUNDS or not form["keeps"](*of)]
    if kept:
        reasons.append(f"roots {kept} do not hold their drawn faults")
    line = closing_line(candidates, prefix + ":", reasons)
    totals = form["closing"].match(line or "")
    if not candidates:
        reasons.append(f"no {prefix} closing line")
    if line is not None and not totals:
        reasons.append(f"the {prefix} closing line is outside the form")
    if totals:
        runs, *summed = map(int, totals.groups())
        expected = [sum(of[at] for of in counts) for at in form["summed"]]
        if runs != len(counts) or summed != expected:
            reasons.append(f"the closing line names {runs} runs and totals {summed}, the root lines {len(counts)} and {expected}")
        if any(summed[at] < 1 for at in form["nonzero"]):
            reasons.append(f"the closing line's totals {summed} hold no drawn fault")
    return reasons


FLEET_JUDGES = {"fleet-scenarios": judge_fleet_scenarios, "fleet-cycles": judge_fleet_cycles,
                **dict.fromkeys(FLEET_CYCLE_SETS, judge_fleet_cycle_set)}


def custom_harnesses(crate):
    """The `[[test]]` targets of `crate`'s committed manifest that declare `harness = false`: each runs the crate's
    own harness, which runs its cases one at a time and prints only each case's outcome line between its cases."""
    text = read(os.path.join(CRATES, crate, "Cargo.toml"))
    found = set()
    for block in re.split(r"^\[", text, flags=re.M):
        name = re.search(r'^name = "([^"]+)"$', block, re.M)
        if block.startswith("[test]]") and name and re.search(r"^harness = false$", block, re.M):
            found.add(name.group(1))
    return found


def libtest_lane(declared):
    """Whether a qualified lane's target runs libtest's harness, which prints `test NAME ... ` before a case under
    `--test-threads=1 --nocapture`: every target but the `custom_harnesses` of its crate's manifest."""
    return declared["target"] not in custom_harnesses(declared["crate"])


def test_outputs(text, preceding=True):
    """Each case's output lines in a run, keyed by case name, with the cases and outcomes `parse_summaries` counts: a
    started case's lines are its text after the start line and the lines up to its last outcome that arrives alone,
    published when `parse_summaries` commits the case, so a start with no outcome publishes nothing. An outcome on the
    start line takes, when `preceding`, the lines since the previous outcome, start, target header, `running` banner or
    summary, which a custom harness that runs one case at a time and prints its banner before the first case prints
    for that case; without `preceding` it takes none."""
    outputs, pending, body = {}, [], []
    started = kept = None

    def commit():
        nonlocal started, body, kept
        if started is not None and kept is not None:
            outputs.setdefault(started, []).extend(body[:kept])
        started, body, kept = None, [], None

    for line in text.splitlines():
        stripped = line.strip()
        if target_of(stripped) is not None or stripped.startswith("test result:") or BANNER.match(stripped):
            commit()
            pending = []
            continue
        outcome = OUTCOME.match(stripped)
        if outcome is not None:
            commit()
            outputs.setdefault(outcome.group(1), []).extend(pending if preceding else [])
            pending = []
            continue
        if started is not None and FINISHED.match(stripped):
            kept = len(body)
            continue
        begun = STARTED.match(stripped)
        if begun is not None:
            commit()
            pending, started, body = [], begun.group(1), [begun.group(3)] if begun.group(3) else []
            continue
        if started is not None:
            body.append(stripped)
        else:
            pending.append(stripped)
    commit()
    return outputs


def judge_rows(declared, text, summaries):
    """Judge every row of a qualified lane from its run output; return each row's verdict and blocked reasons. A row's
    bound, witness and member lines are matched among the output lines `test_outputs` gives the row's own tests; in a
    lane of its crate's library, which runs one case at a time, only the lines between a case's start line and its
    outcome are the case's, and in a lane of a custom harness the lines after its banner that precede an outcome."""
    outputs = test_outputs(text, preceding=not libtest_lane(declared))
    passed = Counter(name for summary in summaries.values() for name in summary["ok"])
    verdicts = []
    for row in declared["rows"]:
        lines = [line for test in row["tests"] for line in outputs.get(test, [])]
        unpassed = [test for test in row["tests"] if test not in passed]
        repeated = [test for test in row["tests"] if passed[test] > 1]
        reasons = [f"tests {unpassed} did not pass"] if unpassed else []
        reasons += [f"tests {repeated} ran more than once"] if repeated else []
        bound = [(row["bound"], "bound")] if "bound" in row else []
        for pattern, role in bound + [(witness, "witness") for witness in row.get("witnesses", [])]:
            found = sum(1 for line in lines if re.search(pattern, line))
            if found != 1:
                reasons.append(f"bound incomplete: {found} lines match {pattern!r}" if role == "bound"
                               else f"{'missing' if found == 0 else 'repeated'} witness {pattern!r}")
        if "members" in row:
            named = Counter(found.group(1) for found in (re.search(row["member"], line) for line in lines) if found)
            for verb, names in (("skipped", set(members_of(row)) - set(named)), ("unexpected", set(named) - set(members_of(row))),
                                ("repeated", {name for name, count in named.items() if count > 1})):
                if names:
                    reasons.append(f"{verb} members {sorted(names)}")
        if row["id"] in FLEET_JUDGES:
            reasons += FLEET_JUDGES[row["id"]](row, lines)
        verdicts.append({"id": row["id"], "kind": row["kind"], "credited": not reasons, "reasons": reasons})
    return verdicts


def check_scoped_filter(report):
    """Refuse a scoped run that filtered out other than every listed test outside the selection."""
    for target, counts in report.items():
        expected = counts["listed"] - counts["selected"]
        if counts["filtered"] != expected:
            raise Refusal(EXECUTION_MISMATCH, f"{target} filtered out {counts['filtered']} tests, expected {expected}", report)


MIRI_SELECTIONS = {"miri": "miri", "miri-sweep": "miri_sweep"}
TRYING_SEED = re.compile(r"^Trying seed: (\d+)$")
FAILING_SEED = re.compile(r"^FAILING SEED: (\d+)")
UNSUPPORTED = "unsupported operation"


def judge_sweep(text, seeds, report, identities, exit_code):
    """Judge a many-seeds run block by block; every seed's run is one ordinary miri run of the kernels."""
    target = next(iter(report))
    blocks, current = [], None
    for line in text.splitlines():
        stripped = line.strip()
        if UNSUPPORTED in stripped:
            raise Refusal(TOOL_FAILURE, f"the interpreter met an {stripped}", report)
        failing = FAILING_SEED.match(stripped)
        if failing:
            raise Refusal(EXECUTION_MISMATCH, f"seed {failing.group(1)} failed", report)
        trying = TRYING_SEED.match(stripped)
        if trying:
            current = [int(trying.group(1)), []]
            blocks.append(current)
        elif current is not None:
            current[1].append(line)
    found = [seed for seed, _ in blocks]
    if found != list(range(seeds)):
        raise Refusal(EXECUTION_MISMATCH, f"the run covered seeds {found[:3]}..{found[-3:]} ({len(found)}), declared 0..{seeds}", report)
    executions = 0
    for seed, lines in blocks:
        counts = dict(report[target])
        printed = "\n".join(lines)
        summaries = parse_summaries(printed)
        stray = sorted(set(summaries) - {DEFAULT_TARGET})
        if stray:
            raise Refusal(EXECUTION_MISMATCH, f"seed {seed} reports other targets {stray}", report)
        block = {target: summaries.get(DEFAULT_TARGET, new_summary())}
        read_mixed(printed, summaries, {DEFAULT_TARGET: identities[target]})
        try:
            judged = judge_run({target: counts}, identities, block, 0, unfiltered=False)
            check_scoped_filter(judged)
        except Refusal as refusal:
            raise Refusal(refusal.code, f"seed {seed}: {refusal}", report) from refusal
        executions += judged[target]["executed"]
    if exit_code != 0:
        raise Refusal(EXECUTION_MISMATCH, f"the run exited {exit_code}", report)
    report[target].update(executed=executions, seeds=seeds, failed=0, observed_ignored=0)
    return report


def record_witness_outcomes(witnesses, passed):
    """Record each required module's executed count for a run whose executed names equal the listing."""
    witnesses["executed_modules"] = module_counts(passed, witnesses["runnable_modules"])


def check_outcomes(target, counts, summary, expected, report):
    if summary["FAILED"]:
        raise Refusal(EXECUTION_MISMATCH, f"{target} reports failed outcomes {sorted(summary['FAILED'])}", report)
    executed = summary["ok"] + summary["FAILED"]
    partitions = (
        ("executed", executed, counts["executed"], expected[0]),
        ("ignored", summary["ignored_names"], counts["observed_ignored"], expected[1]),
    )
    for verb, names, count, _ in partitions:
        if len(names) != count:
            raise Refusal(EXECUTION_MISMATCH, f"{target} reports {len(names)} {verb} outcomes for a summary of {count}", report)
    for verb, names, _, expected_names in partitions:
        outside = sorted(set(names) - expected_names)
        if outside:
            raise Refusal(EXECUTION_MISMATCH, f"{target} {verb} tests outside the listing {outside}", report)
        missing = sorted(expected_names - set(names))
        if missing:
            raise Refusal(EXECUTION_MISMATCH, f"{target} omits listed {verb} tests {missing}", report)
    if "witnesses" in counts:
        record_witness_outcomes(counts["witnesses"], set(summary["ok"]))


def judge_run(report, identities, summaries, exit_code, unfiltered):
    for target, counts in report.items():
        summary = summaries.get(target)
        if summary is None:
            raise Refusal(EXECUTION_MISMATCH, f"{target} produced no summary", report)
        if summary["lines"] != 1 and not target.startswith(DOC_PREFIX):
            raise Refusal(EXECUTION_MISMATCH, f"{target} produced {summary['lines']} summaries", report)
        counts.update(
            executed=summary["passed"] + summary["failed"],
            failed=summary["failed"],
            observed_ignored=summary["ignored"],
            filtered=summary["filtered"],
        )
        if summary["mixed"]:
            counts["mixed"] = sorted(summary["mixed"])
    stray = sorted(set(summaries) - set(report))
    if stray:
        raise Refusal(EXECUTION_MISMATCH, f"summaries from unlisted targets {stray}", report)
    for target, counts in report.items():
        if counts["failed"]:
            raise Refusal(EXECUTION_MISMATCH, f"{target} failed {counts['failed']} tests", report)
        if counts["executed"] != counts["runnable"]:
            raise Refusal(
                EXECUTION_MISMATCH,
                f"{target} executed {counts['executed']} of {counts['runnable']} runnable tests",
                report,
            )
        if counts["observed_ignored"] != counts["declared_ignored"]:
            raise Refusal(
                EXECUTION_MISMATCH,
                f"{target} ignored {counts['observed_ignored']}, declared {counts['declared_ignored']}",
                report,
            )
        if unfiltered and counts["filtered"]:
            raise Refusal(EXECUTION_MISMATCH, f"{target} filtered out {counts['filtered']} tests", report)
        check_outcomes(target, counts, summaries[target], identities[target], report)
    if exit_code != 0:
        raise Refusal(EXECUTION_MISMATCH, f"the run exited {exit_code}", report)
    return report


def loom_summaries(summaries, module, report):
    target = report[module]["target"]
    summary = summaries.get(target)
    if len(summaries) != 1 or summary is None or summary["lines"] != 1:
        found = {name: counts["lines"] for name, counts in summaries.items()}
        raise Refusal(EXECUTION_MISMATCH, f"a loom run needs one summary from {target}, found {found}", report)
    return {module: summary}


def load_registry(path, baseline):
    """Return the rows keyed by (cfg, target, id); `baseline` is the inventory revision the rows must record."""
    try:
        document = json.loads(read(path))
        rows, recorded = document["rows"], document["baseline"]
    except (ValueError, KeyError, TypeError) as error:
        raise Refusal(TOOL_FAILURE, f"unreadable registry {path}: {error}") from error
    if not isinstance(recorded, str) or not REVISION.fullmatch(recorded):
        raise Refusal(TOOL_FAILURE, f"malformed registry {path}: the baseline must be a 40-digit lowercase hexadecimal revision")
    if recorded != baseline:
        raise Refusal(INVENTORY_MISMATCH, f"the registry records baseline {recorded}, the inventory {baseline}")
    registry = {}
    for row in rows:
        if not isinstance(row, dict) or not all(isinstance(row.get(k), str) for k in ("cfg", "target", "id")) or not row.get("cause"):
            raise Refusal(TOOL_FAILURE, f"registry row {row!r} needs cfg, target, id and cause text")
        if not isinstance(row.get("class"), str) or row["class"] not in CLASSES:
            raise Refusal(INVENTORY_MISMATCH, f"registry row {row['id']} has class {row.get('class')!r}, not one of {sorted(CLASSES)}")
        if row["class"] == "flaky-quarantine" and not str(row["cause"]).startswith("flaky"):
            raise Refusal(INVENTORY_MISMATCH, f"registry row {row['id']} is flaky-quarantine but its cause states no flakiness")
        key = (row["cfg"], row["target"], row["id"])
        if key in registry:
            raise Refusal(INVENTORY_MISMATCH, f"registry lists {row['id']} in {row['target']} twice")
        registry[key] = row
    return registry


def policy_gaps(rows, today):
    gaps = []
    for row in rows:
        if row["class"] != "flaky-quarantine":
            continue
        missing = [field for field in QUARANTINE_FIELDS if not isinstance(row.get(field), str) or not row[field]]
        if missing:
            gaps.append(f"{row['id']} lacks text for {', '.join(missing)}")
            continue
        try:
            dated, expiry = (date.fromisoformat(row[field]) for field in ("date", "expiry"))
        except ValueError:
            gaps.append(f"{row['id']} needs ISO date and expiry fields")
            continue
        if dated > today:
            gaps.append(f"{row['id']} is dated {dated}, after {today}")
        elif expiry < dated:
            gaps.append(f"{row['id']} expires on {expiry}, before its date {dated}")
        elif expiry < today:
            gaps.append(f"{row['id']} expired on {expiry}")
        elif expiry > dated + timedelta(days=MAX_QUARANTINE_DAYS):
            gaps.append(f"{row['id']} expires more than {MAX_QUARANTINE_DAYS} days after {dated}")
    return gaps


def judge_registry(registry, cfgs, module, ignored, today):
    """Return the policy gaps of the rows that declare `ignored`, each test's row being the first of the registry
    `cfgs` that names it; a test that no row of `cfgs` names is an inventory mismatch."""
    keys, missing = [], []
    for target, name in sorted((target, name) for target, names in ignored.items() for name in names):
        candidates = [(cfg, module if cfg == "loom" else target, name) for cfg in cfgs]
        key = next((key for key in candidates if key in registry), None)
        if key is None:
            missing.append(f"{candidates[0][1]}: {name}")
        else:
            keys.append(key)
    if missing:
        raise Refusal(INVENTORY_MISMATCH, f"ignored tests without a registry row {missing}")
    return policy_gaps([registry[key] for key in sorted(keys)], today)


def judge(args):
    inventory = load_inventory(INVENTORY)
    args.baseline = inventory["baseline"]
    registry = load_registry(REGISTRY, args.baseline)
    listing = parse_listing(read(args.list), "--list")
    ignored = parse_listing(read(args.ignored), "--ignored")
    if args.cfg == "loom" and args.module not in inventory["loom"]:
        raise Refusal(TOOL_FAILURE, f"the loom cfg needs --module; module {args.module!r} is not in the inventory")
    if args.cfg == "qualified" and "target" not in inventory["qualified"].get(args.module, {}):
        raise Refusal(TOOL_FAILURE, f"the qualified cfg needs --module naming a test lane; {args.module!r} is not one")
    selection = MIRI_SELECTIONS.get(args.cfg)
    rows = ("miri",) if selection else REGISTRY_ROWS.get(args.cfg, (args.cfg,))
    args.gaps = judge_registry(registry, rows, args.module, ignored, date.fromisoformat(args.today))
    if args.cfg == "loom":
        report, identities = judge_loom(inventory, args.module, listing, ignored)
    elif args.cfg in SCOPED:
        report, identities = judge_scoped(inventory, args.cfg, listing, ignored)
    elif args.cfg == "qualified":
        report, identities = judge_qualified(inventory, args.module, listing, ignored)
    elif args.cfg == ASAN:
        report, identities = judge_asan(inventory, listing, ignored)
    elif selection:
        report, identities = judge_miri(inventory, listing, ignored, inventory[selection]["tests"])
    else:
        crates = args.crate or sorted(inventory["ordinary"])
        report, identities = judge_ordinary(inventory, crates, args.target, listing, ignored, arch=args.arch)
    if args.command == "run" and args.cfg == "miri-sweep":
        return judge_sweep(read(args.output), inventory["miri_sweep"]["seeds"], report, identities, args.exit)
    if args.command == "run":
        text = read(args.output)
        try:
            summaries = args.summaries = parse_summaries(text)
        except Refusal as refusal:
            if args.cfg == "qualified":
                args.rows = [{"id": row["id"], "kind": row["kind"], "credited": False, "reasons": [str(refusal)]}
                             for row in inventory["qualified"][args.module]["rows"]]
            raise
        # A qualified lane's rows give a case the lines up to its outcome line, and a mixed line bounds no case.
        # A guest console holds the case's own lines and the kernel's between a name and its word and can lose
        # the word, so no letters there stand for it. A loom run's summary stands under its target until
        # `loom_summaries` keys it by module.
        if args.cfg == "loom":
            read_mixed(text, summaries, {report[args.module]["target"]: identities[args.module]})
            summaries = loom_summaries(summaries, args.module, report)
        elif args.cfg not in ("qualified", "qemu"):
            read_mixed(text, summaries, identities)
        if args.cfg == "qualified":
            args.rows = judge_rows(inventory["qualified"][args.module], text, summaries)
        report = judge_run(report, identities, summaries, args.exit, unfiltered=args.cfg in ("ordinary", ASAN))
        if args.cfg in ("miri", "qualified") or args.cfg in SCOPED:
            check_scoped_filter(report)
        blocked = [f"{row['id']}: {'; '.join(row['reasons'])}" for row in args.rows if not row["credited"]]
        if blocked:
            raise Refusal(EXECUTION_MISMATCH, f"blocked rows: {' | '.join(blocked)}", report)
    return report


def document(args, code, reason, report):
    """The JSON report of a judgment that ended with `code`."""
    return {
        "cfg": args.cfg, "baseline": args.baseline, "code": code, "verdict": VERDICTS[code],
        "credited": code == CREDITED, "reason": reason, "targets": report, "policy_gaps": list(args.gaps),
        "module": args.module, "rows": args.rows,
    }


def verdict(argv=None):
    """Judge the command line `argv` and return its JSON report and its parsed arguments. A run's arguments also
    carry `summaries`, the run's parsed summaries, once the run has been parsed; the miri-sweep cfg parses each
    seed's block apart and leaves them unset."""
    # argparse imports shutil at startup to measure the terminal unless the
    # formatter has a width. Width 78 is argparse's width off a terminal.
    parser = argparse.ArgumentParser(
        description="Credit a Rust test run only when it ran the declared inventory.",
        formatter_class=partial(argparse.HelpFormatter, width=78),
    )
    parser.add_argument("command", choices=["listing", "run"])
    parser.add_argument("--cfg", choices=["ordinary", "loom", "miri", "miri-sweep", "qualified", ASAN, "qemu"], required=True)
    parser.add_argument("--module")
    parser.add_argument("--crate", action="append")
    parser.add_argument("--target", action="append")
    parser.add_argument("--arch", choices=ISA_ARCHES)
    parser.add_argument("--list", required=True)
    parser.add_argument("--ignored", required=True)
    parser.add_argument("--output")
    parser.add_argument("--exit", type=int)
    parser.add_argument("--today", default=time.strftime("%Y-%m-%d"))
    args = parser.parse_args(argv)
    if args.command == "run" and (args.output is None or args.exit is None):
        parser.error("run needs --output and --exit")
    args.gaps, args.baseline, args.rows = [], None, []
    try:
        return document(args, CREDITED, None, judge(args)), args
    except Refusal as refusal:
        return document(args, refusal.code, str(refusal), refusal.report), args
    except Exception as error:
        return document(args, TOOL_FAILURE, f"unexpected {type(error).__name__}: {error}", {}), args


def main(argv=None):
    report, args = verdict(argv)
    print(json.dumps(report, sort_keys=True))
    if report["reason"]:
        print(f"select-tests: {report['reason']}", file=sys.stderr)
    for gap in args.gaps:
        print(f"select-tests: policy gap: {gap}", file=sys.stderr)
    return report["code"]


if __name__ == "__main__":
    sys.exit(main())
