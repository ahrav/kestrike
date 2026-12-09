#!/usr/bin/env python3
"""Admit verification obligation records and credit them from lane receipts.

Usage:
  verify-receipts.py admit [--base REF]
  verify-receipts.py gate --event EVENT [--action ACTION]
  verify-receipts.py aggregate --lanes DIR --event EVENT --revision SHA --run ID --run-attempt N
  verify-receipts.py receipt --job JOB [--module NAME] --evidence DIR [--revision SHA]
  verify-receipts.py credit --job JOB [--module NAME] --evidence DIR [--revision SHA]
      [--receipt FILE]

Quint's manifest maps blocked cases to external gates. Credit and aggregation
withhold records requiring those cases, and summaries name each gate. Every
blocked case still must reach its declared outcome.

The catalog is the committed `verification/obligations.json`: a `baseline`
revision and one record per obligation naming its `property`, `transition`,
`invariant`, the workflow `job` (and Loom `module`) that exercises it, the
positive `tests`, the distinguishing `controls` (each a test and the violation
text it asserts), and the independent `reference` the expected result comes
from. `admit` refuses a catalog whose baseline differs from the inventory's, a
record missing a field, a repeated id, a test absent from the inventory (an
ordinary test must be a required witness of its crate, and one its catalog
target derives from the catalog must also be a `#[test]` fn under its module
path in the crate sources, read as written: the workspace lane's listing
judges which of those fns its target and `cfg` predicates build; a Loom test
must be declared for its module; a Miri or sweep test must be one of its
scoped selection's IDs; a qualified lane's test must be one of its rows'
tests in the inventory's `qualified` map), a required test the inventory or
registry ignores, a
job the workflow lacks or the `rust-gate` job does not need, a control without
violation text or whose text is absent from the control's own attributes and
body, a missing reference, and a required job that lacks `timeout-minutes` at
least ten minutes over its step budgets, an evidence upload with `if:
always()` and `if-no-files-found: error`, or a credit step running this script
under `if: always()`. A job the workflow lacks, or `rust-gate` itself, is
`missing-job`; a job outside `rust-gate`'s needs or with a weaker structure is
`gate-structure`; a job with a credit step, or a Loom module in the inventory,
that no record names is `uncovered-lane`. The `admit` command also checks the
atomic-site census against the catalog and inventory through the tool
`bash scripts/tool.sh classify-atomics check`, refuses each census refusal as `census` and
reports the census's needs-kernel obligations, which admission credits as nothing, under
`census_needs_kernel`; the top-level `credited` speaks for catalog admission.
The `admit` command also judges the intake register `verification/intake/`,
one JSON object a file whose `id` is its file name and whose `kind` is
`escape`, `incident`, `contract-change` or `disagreement`, with exclusion
files under `exclusions/`, and refuses under the code `intake`: a register
directory that is a link, missing or cannot be listed, an `exclusions/`
directory that is a link or cannot be listed, an entry whose type cannot be
read, a link, a special file or any other entry in the register, each judged
on the descriptor it is read from, a file of more than `REGISTER_BYTES` bytes,
that is no object, repeats a member name or holds `NaN` or an infinity,
another id or kind; an escape without `class` (a safety or correctness bug),
`property` (its text, a pointer and one of the six places of
docs/agents/simulation.md, "An agreed property"; an obligation pointer names a
shape-valid catalog record, a rule property's text is a rule text: a string
literal, in code, of an array of the narrator's `rules.rs` that its `scoped`
catalog names; a model property's pointer is a property the model's runner
checks for its `model`), `site` (a path relative to the checkout and a
function; while the fix is not delivered the path names a file) or `fix`
(`merged` with its pull request number, or `not-delivered`; a named
regression's path is a Rust file under the `src/` or `tests/` of a crate, a
directory of `crates/` that holds its `Cargo.toml`, its tests a list without
repeats, each a test ID whose modules the declarations of the file's target
lead from its root to that file, with a `#[test]` fn in code under that
module path), a `cause` outside `CAUSE_EVIDENCE` or without
its evidence keys, an evidence `sweep` that names no archive digest of 64
hexadecimal characters, a row without a cause that holds `evidence`, a
`catch` or an `exclusion`, a `catch` without `history`, `rule` and a nonempty
object `tally`, whose tally lacks that digest under `build`, a `missed` or a
`runs`, or holds a `missed` other than 0 or a `runs` that records no run, or
whose history or `control` is no quoted history name (the first literal of a
constructor call in a history array that `every` or `scenarios` chains), whose
`control` repeats its history or stands beside a tally that lacks the counted
entry named for the history under `history` or for the control in `controls`,
or whose rule is no rule text, or whose `site` is blank, or absent beside
`also`, or whose `also` is no nonempty list of further histories, each an
object with a quoted history name that the catch holds once, a nonblank `site`
and a tally under the same rules, an `exclusion` that names no exclusion file
covering the row; an
incident or contract change whose `property_action` is neither `none` with a
reason nor `added` with a reference present in its place (a catalog record
id, a rule text, or a property of its `model`, a `.tla` file of `tla/` or a
`.qnt` file of `quint/`, that a case passing on the committed text checks:
for TLC, an invariant or property of a completing case whose target or root
module is the file, which its configuration does not rebind, with the
conjuncts of the file's `Safety`; for Quint, a case of the family the file
names, or a `join` case of its projection's module of `joins.qnt`, with the
bare-name conjuncts the property reaches through the case's added definitions
and the model's, comments removed); a disagreement without two distinct
`sources`, or whose `holds` states no answer or has no `corrected` pull
request number; an exclusion file without its id, a `reason`, or `covers`
naming each escape row that names it once, or with an empty `approval`. Open
rows pass and are listed under `open_escapes`, `open_disagreements` and
`open_exclusions`. Each indexed source (the narrator's rules, the history
sources, a crate file on a module path, a model and its TLC configuration)
is read once as a regular UTF-8 file under its directory of at most
`SOURCE_BYTES` bytes, a Rust file with no block comment left open; a model
or a file on a regression's module path that is not is a refusal of its row,
and any other source that is not, and a model runner that cannot list its
cases, are crashes.
The `admit` command also holds the control ratchet, refused under the code
`control-ratchet`: a record whose `controls` list is empty carries a
`no_control` member, the text of the reason it has no control, or stands on
the committed list `verification/control-less.json`, the sorted ids of the
records that had neither when the ratchet began. `admit` refuses a record
with neither, a `no_control` member that a record with a control carries or
that is blank or no text, a list that is no sorted list of distinct ids, and a list
entry whose record is absent, has a control or carries a reason; an entry
whose record is malformed carries the record's `malformed-record` refusal.
`admit` compares no base list: that a removed entry stays removed and that
no pull request adds an entry, the rule of docs/agents/ci.md, are held in
review. It prints the list's length under `control_less`.
With `--base REF`, the `admit` command also compares each record's `invariant`
with the same record's at the merge base of REF and `HEAD`, read from this
checkout's own repository whatever `GIT_PLACES` variable the caller exports
and from the root of that commit's tree whatever work tree the caller's
`GIT_WORK_TREE` or the repository's `core.worktree` names,
and refuses under the code `contract-change` a record whose `invariant`
differs there unless a `contract-change` row of the register that the merge
base lacks names the record: the row's `property_action` holds the record's
id as its `reference`, or the row's `changed` text holds the id with no
letter, digit or `-` beside it. A record the merge base lacks is new and is
not compared, a record the tree lacks is not judged, and a change made only
on the side of REF is none of the tree's. The report holds the merge base
under `contract_base` and, under `contract_changes`, each changed record with
the rows that name it. A REF that names no commit or shares no history with
`HEAD`, and a tree or a catalog at the merge base that cannot be read or
decoded, are crashes. Without `--base` the command compares no earlier text:
it says so on standard error, reports both members as null and admits a
changed `invariant` without its row. `--base` with another command is an
argument error.

Each refusal carries a code from REFUSALS.

`receipt` writes `receipt.json` into the lane's evidence directory: the
checked-out revision, the sha256 of every evidence file and committed input
the judgment reads, the tool and its provenance from the lane's pins, the
assumptions and bounds the lane states, the completion category, the judged
execution count, the names executed `ok`, the per-target counts, the replay
command and the CI run. A miri receipt also carries `controls`, the lane's
`controls.txt`: one line per inventory control run with its exit and whether
its diagnostic appeared, beside the diagnostic and the failed run read from
that control's own log, `control-N.txt` of its line N. The inventory's miri
controls credit a record only from a line whose exit is failing and outside
the interrupted codes, whose log holds the inventory's diagnostic and cargo's
line for a failed test executable, and whose own flag records the diagnostic
found; any other line, or none, is `missing-result`, and a completed receipt
without `controls.txt` or a control's log is also `unbound-input`. The workspace
lane writes `unheld.txt`, the output of its run, outside the hold, of the one
case that mounts, `MOUNT_CASE` in `scripts/rust-lane.sh`, whether its suite ran
held or not. A completed workspace receipt binds that file as an input, and
credit reads it again, from the bytes whose digest the receipt names: the one
line they hold of a case, with a mode behind its name or without, with an
outcome or without, must be that case's name with `ok`, or the lane is
`missing-result`, as it is beside a file of another digest; a completed receipt
without the file is also `unbound-input`, so no evidence credits by lacking it.
The cargo lanes
complete as `completed`, `timeout`
(exit 124, 130 or 143, or a cancel marker), `skipped` (no evidence) or `tool
failure` (a `failure.txt` beside a credited report or no report, an unjudged
run or a crashed selector; a refused selection keeps `completed` and refuses
as `selection-refused`); the fuzz lanes add `violation` for a crash input.
`exhausted`, `unsupported` and a `violation` with named text arrive from
checker lanes through `--receipt`, and the GenMC judge's `correspondence
drift`, a kernel that no longer transcribes production, refuses credit as
`correspondence-drift`. The RC11, GenMC, Verus, Kani, TLC and Quint
lanes are checker lanes: `scripts/judge-rc11.py`, the tool `judge-genmc`,
`scripts/judge-verus.py`, the tool `judge-kani`, the tool `judge-tlc` and
`scripts/judge-quint.py` write their receipts, and their tests are the litmus
names, case names, verified items or harness names each declaration lists. A GenMC, Kani or TLC
record and receipt name a profile as their module, as a Loom one names its module, and a record cites only its
profile's tests. `credit` writes that receipt, or reads
`--receipt` (an imported receipt must equal the one derived from its
evidence, `ci` aside, or it is `unbound-input`; a cargo lane's is derived
here and a checker lane's by its judge, which re-judges the recorded
checker output, a profiled one under the credited profile, so a PR receipt
never credits the scheduled domain), admits the catalog, then
judges every record of the job and module (a `scheduled` GenMC, Kani or TLC
receipt also judges the `pr` records, whose cases its run judges) and writes
`credit.json` beside the
receipt: credit needs a catalog that `admit`'s record checks and the census
admit (the intake register and the control ratchet are judged by the `admit`
command alone), a receipt bound to the expected
revision, to the requested job (and Loom module), and to unchanged inputs,
tool provenance equal to the lane's pins, completion `completed` (a cargo lane
also needs a credited selection report), a nonzero execution count, no raw
`FAILED` outcome, and every positive test and control executed `ok`. A
completed workspace receipt also needs the passing line of the lane's
protocol contract case, `test CONTRACT_CASE ... ok`, whole on a line of the
`contract.txt` it binds, read again here as the lane's guard reads it and
from the bytes whose digest the receipt names: a run whose filter selects no
case exits 0 and prints no such line, and a file without the line, a file
of another digest or no file is `missing-result`. It needs as well the
library's test process within the lane's bound, `LIBRARY_PEAK_MIB`, in the
`peak-rss.txt` it binds, and `net_unit`'s and `failover_unit`'s, which run
the library's unit tests of `net` and of `failover`, each by a row of its
own: the bytes whose digest the
receipt names go, once for each process of the lane's `UNIT_TEST_PROCESSES`,
to `verdict` of this file, which holds the rules of `peak-rss check`,
the check the lane's `peak_bound` runs. A
record that check fails for one of the processes is `missing-result` under the check's line, and a
file of another digest or no file is `missing-result` as well. An
admission refusal refuses credit under its own code before the receipt is
judged, and a receipt whose provenance is empty or differs from `pins.txt` is
`missing-provenance`. Under Actions, `credit` appends its verdict to
`GITHUB_STEP_SUMMARY`. `credit --receipt R --read-only` judges the same way and
prints the same report, but leaves the evidence directory and the step summary
as they were: it creates no directory there and writes neither `credit.json` nor a
summary line; a start of `judge-genmc` builds under `target/tools` where that build is stale. A bound receipt names a digest for the inventory, the
registry and the catalog, a checker lane's receipt also names one for its
declaration and every input the declaration binds (each litmus test the RC11
declaration lists; the recipe, patches and kernel package the GenMC
declaration builds), and a `completed`
lane receipt also names one for the evidence its counts come from (`run.txt`,
`report.json` and `pins.txt` for a cargo lane, `unheld.txt` as well for the workspace lane,
and `controls.txt` and each control's `control-N.txt` as well
for the Miri lane, `kani-run.json` and each declared batch's command, output and exit code for a Kani
profile, as the tool `judge-kani` names them, `fuzz.json`, `pins.txt`, `exit.txt`, each target's log and
`campaign-control.txt` for the fuzz lanes, a qualified test lane a cargo
lane judged under the `qualified` cfg for its own lane, and `list.txt`, `ignored.txt` and `exit.txt` as well for every
lane whose report `select-tests.py` writes, and `contract.txt`, the output of its protocol contract step, and
`peak-rss.txt`, the peak runner's record of its suite's test processes, as well
for the workspace lane); a missing digest is
`unbound-input`, and a receipt from another job or module is `unbound-lane`.
A completed lane whose `report.json` `select-tests.py run` writes (the
workspace, Loom, Miri, sweep, ASan and QEMU lanes and the qualified test
lanes) has a receipt that takes its selection verdict, its
per-target counts and its execution count from `select-tests.py run`'s
judgment, run in this process under the lane's cfg arguments
(`selection_args`) on the lane's `list.txt`, `ignored.txt`, `run.txt` and
`exit.txt` against the committed inventory, registry and catalog; no test
runs again. The receipt also records the saved `report.json`'s verdict and the
fields of `VERDICT_FIELDS` (`code`, `credited`, `cfg`, `module`, `rows`,
`targets`) in which it differs from that judgment. Credit refuses a missing raw
file or an exit code that is no integer as `unbound-input`, a saved report
that refused as `selection-refused` whatever the judgment, and a saved
positive report that differs as `raw-selection-mismatch`, a report judged
under another cfg or lane included.
A `violation` receipt credits a record with controls and no positive test only
when its text equals each control's. A fuzz lane completes only when each of
its `qualified` rows ran at least its `executions` inputs past its seeds and
libFuzzer's empty input, and each worker target met its checkpoint: its
record holds a positive `nonseed_pass`, the count of generated inputs the
oracle judged a pass. A shortfall is a tool failure naming each blocked row
or unmet checkpoint. Its counted quantity is the frame run's execution count.
A completion other than `completed` refuses under its own hyphenated code.

The ASan and QEMU lanes are enveloped domains (`ENVELOPED`), each credited
from its own receipt: admission checks the job's workflow structure
directly (an enveloped domain without a workflow job is `missing-job`), a
catalog record that names it is judged as any other, and its credit needs
every control the domain requires executed `ok` (the asan entry's required
tests, or the qemu entry's exact IDs; a control without an `ok` outcome is
`missing-result`). The receipt also carries the `qualified` envelope the
lane writes to `qualified.json` (bound by digest), whose shared core names
the domain, the run and its attempt, the target, the rustc flags, the
install record with its header digest, the generated output directory with
its generator digest and toolchain, the native archives' compilers,
configure and archive digests, and the deadlines with the measurement they
derive from. The asan envelope
adds the sanitizer and the Rust sanitizer runtime archive with its digest,
compiler and LLVM version. The qemu envelope adds the portable artifact
reference, the host and the guest inputs file, executable and initrd with
their digests, and the receipt adds the harness's `guest.json` record.
Credit needs a readable envelope whose domain is the job, whose run and
attempt are present and equal the receipt's when the receipt names them,
whose fields are filled with each admissible value and record subfield,
whose measurement and deadlines pass the rules of the `qualified-envelope`
tool (a record of the job's domain with every figure a
positive number below `FIGURE_BOUND` and the peak within its
memory, and each deadline a positive whole number of minutes at least the
lane's factor times the measured seconds plus, for the qemu run alone, each namespace member's deadline and drain), and, for asan, whose
selection report attributes at least one executed test to each module the
inventory's `asan` entry requires. A qemu
receipt further needs a measurement taken on the envelope's host machine that
names its runner among the measured registrations, and a guest record of a
qualified pass at the receipt's CI run and attempt whose initrd digest
equals the envelope's and whose reports hold every report of
`GUEST_REPORTS` in order (the default refusal, the substituted-node and
holder refusals, the namespace's claim, bind and release) with the
controller's IOMMU group, whose `reports_overflow` is `false`, whose
`console_truncated` is unset, and whose console log is shorter than the
harness's `CONSOLE_BYTES` and holds the record's reports, in order and at
most `REPORT_BOUND` of them, one `exit 0` report equal to the record's
`guest_exit` and one passing test summary, with
the identity, digested inputs, ready facts naming the guest kernel, modules
and IOMMU, QEMU version, IOMMU settings, bounds and removed backing
recorded. A receipt short of any of these is `unqualified`.

`gate` judges the Rust gate's `needs` results, read as JSON from the
`RESULTS` environment variable: on `pull_request` (opened, synchronize or
reopened) and `push` every fast job must succeed and every heavy job must be
skipped, and on `schedule` and `workflow_dispatch` every job must succeed,
except that an advisory job (`ADVISORY_JOBS`, the ASan lane) may also end in
failure or cancellation; a pending job (`PENDING_JOBS`, whose workflow `if:`
disables it) must be skipped on every event. `FAST_JOBS`, `HEAVY_JOBS`,
`ADVISORY_JOBS`, `PENDING_JOBS` and `EVENT_HEAVY` declare that policy once; a
missing, extra or mismatched result is `lane-result` and another event or
pull request action is `unsupported-event`.

`aggregate` reads every lane's evidence under `--lanes` (one directory per
downloaded artifact) and credits the Rust gate only when each lane the
event selects credited its exact declared domain: the workspace, RC11,
campaigns, search and fuzz-smoke lanes on every event, each
qualified test lane executing its rows' tests once each, and on `schedule`
or `workflow_dispatch` also the long-run, search-nightly and enabled
architecture qualification lanes, the
ten Miri IDs, every sweep seed of every sweep kernel, each Loom module's
tests, the Verus, GenMC, Kani, TLC and fuzz lanes, and the guest lane's one
ID once `qemu` is in `HEAVY_JOBS`. A `schedule` run needs a GenMC
`scheduled` receipt, crediting the
`pr` cases and the scheduled two-reader cases, and a `workflow_dispatch`
run a `pr` receipt, crediting only the `pr` cases, so a `pr` receipt never
credits the two-reader domain. The advisory ASan lane is judged the same
way on those events, and the summary reports its reason, but an
incomplete ASan lane leaves the gate credited.
A lane is incomplete without its receipt (an unavailable runner, a skipped
prerequisite or a missing artifact), with a refused credit, a completion
other than `completed`, zero executions, executed names other than its
domain (a count-matched wrong domain included) or a repeated receipt. The
expected identity is the `--revision`, `--run` and `--run-attempt` the
workflow passes from its own context, all three required; each lane's
receipt, the barrier report included, must record a nonempty revision, run
and attempt equal to them, or the lane is incomplete with a reason naming
the component, an advisory lane's gap staying advisory. The barrier report's
embedded build identity must also equal the lane's `identity.json`.
The credit of a lane whose `report.json` `select-tests.py run` writes is judged again in this process from its
evidence, with no catalog admission: the receipt derived from the evidence, under the run identity the saved receipt
records, must equal the saved one, or it is `unbound-input`; evidence that cannot be read or judged is that lane's
`unbound-input`, and its saved `credit.json` is left unread. The barrier lane's credited flag and site verdicts come
from the tool `scan-barriers`' `judge` on its `extents.json` and the committed declaration, and the
gaps of its declared callers' run from the tool scan-tag-compare's `callers-gaps`: a saved report that refused stays
refused, a saved positive report that differs from the judgment is `raw-scan-mismatch`, a missing or malformed
`extents.json` is `unbound-input`, and so is a `receipt.json` other than the receipt derived from the evidence.
`credit --job barriers` writes and judges that receipt the same way, and `credit --job barriers --receipt R` judges
an imported one. A checker lane's credit is judged again by its judge with host false, in this process or, for GenMC, by
the started `judge-genmc derive` from the shared binary under `target/tools`, or by the tool `judge-tlc`'s `derive` for
TLC, as an imported checker receipt's is: the
RC11, GenMC, Kani and TLC judges then check the toolchain identity from the
record alone and take the lane's recorded command paths by their names. A tag comparison lane's judge is the tool
scan-tag-compare, whose `derive` prints the report and receipt the evidence supports. The lane's `report.json` must
be the report that judgment produces and its receipt the derived one, or it is `unbound-input`, and the credit is
`credit`'s over the derived receipt. A fuzz lane's receipt and credit are derived again from its `fuzz.json` and raw
logs as a selection lane's are. Neither reads its saved `credit.json`. A quint lane is judged from the join's shard
runs under `shards/` in its artifact; an artifact without them holds only the join's saved report and manifest and
is `saved-join-only`. While the committed workflow's `evidence-quint` upload leaves out `shards/`, `admit` reports,
under `saved-join-only`, the quint records whose lane aggregation therefore refuses. A lane of a job no judge here
derives is `unbound-lane`. A saved receipt, report or scan field is the derived one only as `same_json` compares
them: equal and of one type at every level, so `false` for a derived `0`, `1` for `true` or `1.0` for `1` differs,
on import and at aggregation alike.
Aggregation reads and judges each lane in a child process bounded
by `REJUDGE_SECONDS` and `REJUDGE_BYTES`, and reads a lane's artifact only
under the guard `scripts/acceptance.py` and credit read lane evidence under,
`scripts/hit-gate.py`'s `plain_tree`: an artifact that is a symbolic link
or holds one, a special file, a file over `READ_LIMIT` bytes, more than
`TREE_ENTRIES` entries or a directory deeper than `TREE_DEPTH` is left
unread, and its lane is incomplete with the reason. The artifact's name, which the workflow sets
from its run and attempt, binds the run identity a recomputed credit
trusts: a receipt whose `ci` run and attempt differ from its artifact's
name is refused as `identity`. A saved receipt that is no JSON object,
whose `RECEIPT_SHAPES` field has another type, or that names no job, is the
incomplete entry of its artifact's lane, and the other lanes are judged; an
imported receipt of that shape is `unbound-input`.
A join of a host run's Quint shards writes a receipt that names the run under
`host`, beside a `ci` of nulls. A receipt names one kind of run: a `host`
member that is no mapping of strings, and one beside a `ci` member that holds
a value, have no receipt's shape, since an import compares every member of a
receipt but `ci` with the derived one. `credit --job quint --receipt` credits
a host join as it credits a GitHub join, judged again from both shard
directories under the run the environment names. The aggregate credits a
lane from a receipt of the workflow's run alone: a host receipt leaves its
lane incomplete with a reason that names the host run.
Evidence from another run attempt is reported and left unread, so a rerun
never replaces an earlier attempt's first failure; a rerun of only the
failed jobs therefore leaves the gate incomplete, and a full rerun credits
it. The summary names each
lane's executed domain and every incomplete lane's reason. Pending lanes
are listed separately with their missing prerequisite and no coverage credit;
a receipt from a pending lane refuses aggregation as an unselected lane.

Each command prints one JSON report. Exit 0 admits or credits, 1 refuses with
named codes, 2 is a crash or an unreadable input; an argument error exits 2
without a report.
"""

import argparse
import atexit
import collections
import contextlib
import hashlib
import importlib.util
import io
import itertools
import json
import math
import os
import re
import resource
import selectors
import shutil
import signal
import stat
import subprocess
import sys
import tempfile
import threading
import time
import unicodedata
from functools import cache, partial
from pathlib import Path
from types import MappingProxyType
from typing import Optional

ROOT = Path(__file__).resolve().parents[1]
CATALOG = ROOT / "verification/obligations.json"
WORKFLOW = ROOT / ".github/workflows/agent-checks.yml"
GATE = "rust-gate"
MARGIN_MINUTES = 10
FIELDS = ("id", "property", "transition", "invariant", "job", "tests", "controls", "reference")
COMPLETED, VIOLATION, TIMEOUT, EXHAUSTED, UNSUPPORTED, SKIPPED, TOOL_FAILURE, DRIFT = (
    "completed", "violation", "timeout", "exhausted", "unsupported", "skipped", "tool failure", "correspondence drift",
)
REFUSALS = {
    "baseline-mismatch", "malformed-record", "duplicate-record", "nonexistent-test", "ignored-required-test",
    "missing-job", "missing-violation", "missing-reference", "gate-structure",
    "unbound-revision", "unbound-input", "unbound-lane", "selection-refused", "raw-selection-mismatch", "raw-scan-mismatch", "saved-join-only", "zero-executions", "raw-failed", "identity",
    "missing-result", "wrong-violation", "missing-provenance", "uncovered-lane", "incomplete", "unsupported-event", "lane-result", "unqualified", TIMEOUT, EXHAUSTED, UNSUPPORTED, SKIPPED, "tool-failure", "correspondence-drift", "census", "intake", "control-ratchet", "contract-change",
}
ADMITTED, REFUSED, CRASHED = 0, 1, 2
GUEST_RECORD = "guest.json"
# The output of the workspace lane's run, outside the hold, of the one case that mounts, as rust-lane.sh's
# `unheld_case` writes it in every run of the lane.
UNHELD = "unheld.txt"
INPUTS = ("list.txt", "ignored.txt", "run.txt", "report.json", "selection.json", "exit.txt", "fuzz.json", "pins.txt", "failure.txt", "replay.txt", "qualified.json", "controls.txt", GUEST_RECORD, UNHELD, "contract.txt", "peak-rss.txt")
COMMITTED = (ROOT / "scripts/test-inventory.json", ROOT / "scripts/test-registry.json", CATALOG)
# The inventory's qualified test lanes name a target; its fuzz lanes do not.
LANES = json.loads(COMMITTED[0].read_text())["qualified"]
QUALIFIED = tuple(lane for lane, declared in LANES.items() if "target" in declared)
FUZZ = tuple(lane for lane, declared in LANES.items() if "target" not in declared)
# The tag comparison inspection lanes, one per architecture, share one declaration, and the tool scan-tag-compare judges them.
TAG_COMPARE = ("tag-compare-x86-64", "tag-compare-aarch64")
# The raw files a selection judge reads: the two listings, the run and its exit code.
SELECTED = ("list.txt", "ignored.txt", "run.txt", "exit.txt")
# The raw log of each fuzz target's timed run, as rust-lane.sh's `fuzz` and `target_run` write them.
FUZZ_LOGS = {"frame": "run.txt", "campaign": "campaign.txt", "record": "record.txt", "wire": "wire.txt"}
# The raw log of each worker target's seed pass, as rust-lane.sh's `target_seeds` writes it.
FUZZ_SEEDED = {target: f"{target}-seeded.txt" for target in ("campaign", "record", "wire")}
FUZZ_LOG_BYTES = 256 << 20
# The workspace lane's protocol contract case, its bound in MiB on the peak resident memory of the processes that run
# the library's unit tests and the pattern of those processes' file names, each read where scripts/rust-lane.sh declares it, as
# `unheld_gap` reads `MOUNT_CASE` there, so the lane and credit judge by one value. The lane's contract step writes
# the case's run to contract.txt, and its peak runner each test process's peak to peak-rss.txt.
LANE_SCRIPT = (ROOT / "scripts/rust-lane.sh").read_text(encoding="utf-8")
CONTRACT_CASE = re.search(r"^CONTRACT_CASE=(\S+)$", LANE_SCRIPT, re.M).group(1)
LIBRARY_PEAK_MIB = int(re.search(r"^LIBRARY_PEAK_MIB=(\d+)$", LANE_SCRIPT, re.M).group(1))
LIBRARY_PROCESSES = tuple(re.findall(r"'([^']+)'", re.search(r"^UNIT_TEST_PROCESSES=\(([^()]+)\)$", LANE_SCRIPT, re.M).group(1)))
LANE_EVIDENCE = {
    "workspace": ("report.json", "pins.txt", UNHELD, "contract.txt", "peak-rss.txt", *SELECTED), "loom": ("report.json", "pins.txt", *SELECTED),
    **{lane: ("report.json", "pins.txt", *SELECTED) for lane in QUALIFIED},
    **{lane: ("fuzz.json", "pins.txt", "exit.txt", *FUZZ_LOGS.values(), *FUZZ_SEEDED.values(), "campaign-control.txt") for lane in FUZZ},
    "asan": ("report.json", "pins.txt", "qualified.json", *SELECTED),
    "qemu": ("report.json", "pins.txt", "qualified.json", "guest.json", *SELECTED),
    "miri": ("report.json", "pins.txt", "controls.txt", *SELECTED), "sweep": ("report.json", "pins.txt", *SELECTED),
    "rc11": ("report.json", "identity.json", "pins.txt"),
    "verus": ("report.json", "identity.json", "pins.txt", "verus.txt", "verus.d", "cargo.d", "tree.txt"),
    "genmc": ("report.json", "identity.json", "pins.txt"), "kani": ("report.json", "identity.json", "pins.txt", "kani-list.json", "Cargo.lock"),
    "tlc": ("report.json", "identity.json", "pins.txt", "tlc.txt", "results.json"),
    "quint": ("report.json", "identity.json", "pins.txt", "quint.txt", "results.json"),
    **{job: ("report.json", "identity.json", "pins.txt", "extents.json", "callers.txt", "exit.txt") for job in TAG_COMPARE},
}
CHECKER_JOBS = {
    "rc11": ROOT / "verification/rc11/expected.json", "genmc": ROOT / "verification/genmc/expected.json",
    "verus": ROOT / "verification/verus/expected.json", "kani": ROOT / "verification/kani/expected.json",
    "tlc": ROOT / "verification/tlc/expected.json", "quint": ROOT / "verification/quint/expected.json",
}
CHECKER_JOBS.update({job: ROOT / "verification/tag-compare/expected.json" for job in TAG_COMPARE})
CHECKER_JUDGES = {name: ROOT / f"scripts/judge-{name}.py" for name in CHECKER_JOBS if name not in TAG_COMPARE and name not in ("genmc", "kani", "tlc")}
TLC_RUNNER = ROOT / "tla/check.py"
PROFILED = ("genmc", "kani", "tlc")
# The checker judges whose judgment also reads the lane host's toolchain files or resolves the lane's own paths; each
# takes `host` false to judge the evidence elsewhere.
HOSTED = ("rc11",)


def lane_evidence(job, module):
    """Return the evidence files a completed receipt of `job` and `module` binds: the lane's fixed files, for a Kani
    profile also the run record and every batch's command, output and exit code, as its judge declares them, and for
    the Miri lane each inventory control's log `control-N.txt`."""
    if job == "kani" and module in checker_declaration("kani")["profiles"]:
        return (*LANE_EVIDENCE[job], *kani_tool("evidence-files", "--profile", module).splitlines())
    if job == "miri":
        controls = read_json(COMMITTED[0])["miri"]["controls"]
        return (*LANE_EVIDENCE[job], *(control_log(index) for index in range(1, len(controls) + 1)))
    return LANE_EVIDENCE.get(job, ())


def modules_of(job, inventory):
    """Return the modules a job's records and receipts name: Loom modules, GenMC, Kani or TLC profiles, or none."""
    if job == "loom":
        return sorted(inventory["loom"])
    if job in PROFILED:
        return sorted(checker_declaration(job)["profiles"])
    return [None]
MIRI_SELECTIONS = {"miri": "miri", "sweep": "miri_sweep"}
LANE_CFG = {"workspace": "ordinary", "loom": "loom", "miri": "miri", "sweep": "miri-sweep", "asan": "asan", "qemu": "qemu",
            **{lane: "qualified" for lane in QUALIFIED}}
# `ENVELOPE` holds every enveloped domain's envelope fields and `ENVELOPED` each domain's additions. `None`
# needs the field filled, a string names its one admissible value, and a tuple names the subfields its
# record must fill.
ENVELOPED = {
    "asan": {"sanitizer": "address", "runtime": ("archive", "sha256", "rustc", "llvm")},
    "qemu": {
        "artifact": ("target", "rustflags", "generated", "header_digest", "generator_digest", "archives", "install", "source"),
        "host": ("kernel", "machine", "runner", "accel"), "inputs": ("path", "sha256"),
        "executable": ("path", "sha256"), "initrd": ("path", "sha256"),
    },
}
ENVELOPE = {
    "target": None, "rustflags": None, "install": None, "generated": None, "header_digest": None, "generator_digest": None,
    "generator": None, "native": ("compilers", "configure", "archives", "lineage"), "deadlines": None, "measured": None,
}
# The run records a domain's receipt carries beside its envelope: the receipt field and the evidence file.
DOMAIN_RECORDS = {"qemu": ("guest", GUEST_RECORD)}
# The reports a guest run's qualified pass holds in order, and the harness's name for that outcome, as
# `guest-binder` writes them.
GUEST_REPORTS = ("default refused", "substituted file refused", "other block node refused", "holder refused", "claimed", "bound", "released")
GUEST_PASS = "qualified pass"
ASSUMPTIONS = {
    "loom": ["covers the shimmed model only", "release profile: debug assertions disabled"],
    "fuzz": ["claims robustness only: parse never panics and accepted frames re-encode"],
    "fuzz-smoke": ["claims robustness only over the smoke budgets: parse never panics and accepted frames re-encode"],
    "long-run": [
        "one fixed manifest, crates/kestrike/src/sim/long_run.manifest, pins the churn seed, its key collision and the mixed root; other seeds and roots are outside its evidence",
        "fixed scaled and suffix manifests: seeds 0 to 11 at 409,600 actions on three geometries; trees to depth 4 by 3 and 7 by 2",
        "workspace dev profile: opt-level 1, debug assertions and overflow checks on",
    ],
    "campaigns": ["the worker's cases on one thread under the workspace dev profile"],
    "search": ["the pull-request bound: depth 5, one fault and one advance over the fixed two-peer core"],
    "search-nightly": [
        "the nightly bound: depth 6, two faults and four advances over the fixed two-peer core",
        "the seeded bounds: depth 5, two faults and four advances from the pre-final-ACK and completed-held roots, each reached by a fixed prefix from the fresh core",
        "the reply-pressure bound: depth 7 at a batch of two with no fault and no advance from the fresh core; its staging lookahead polls six times, the other peer queuing every refusal it can draw before each poll",
    ],
    "asan": [
        "address sanitizer over the Rust and native code of the spdk-sys and kestrike library tests; leak detection is off and earns no credit",
        "the sanitized install's compilers and the Rust sanitizer runtime are recorded, and their compatibility is evidenced by the shim overflow control alone",
        "the unfiltered run attributes the bind, native and index modules; the three stay attributable beside it through the selection report",
    ],
    "qemu": [
        "one disposable QEMU guest over an emulated NVMe controller behind the guest IOMMU; physical DMA and containment stay with the hardware lanes",
        "the guest's test executable and kernel are runner inputs recorded by digest; the host listing at the same revision binds the guest's census",
        "the portable artifact reference is checked against the committed bindings, and the lane requires its install to select them and to hold the archives it names",
    ],
    "miri": [
        "interpreted heap and simulated-device paths only; the SPDK and DPDK pins are build-time inputs",
        "default Stacked Borrows and detectors, seed 0, one test thread",
        "one sampled schedule; weak-memory emulation is bounded and incomplete",
        "integer-to-pointer casts accepted without warning; strict provenance unestablished",
    ],
    "sweep": [
        "seeds are samples of the interpreter's schedules and weak-memory outcomes",
        "SC-fence weakening evidence belongs to the RC11 lanes",
        "removing the sequence bracket's Release fence went undetected over all 64 seeds",
        "the publication bracket's physical clock sample lies outside the kernels",
    ],
}
CANCELLED = "cancel or timeout marker"
INTERRUPTED = (124, 130, 143)
BUDGET = re.compile(r"timeout --kill-after=\d+s (\d+)m")


class Crash(Exception):
    pass


def load_script(name, path):
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise Crash(f"{path.relative_to(ROOT)} cannot be loaded")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@cache
def scan_tool_binary():
    """Build the tools binary once, into a fresh directory of this process's own under the checkout's `target/` that
    `atexit` removes, and return its path, or the `Crash` of a failed setup or build, with the last line of the
    launcher's last 64 KiB of output for a build. The launcher runs in a session of its own, whose group this process
    kills past 900 seconds and at a SIGTERM or SIGINT, which stay blocked, in this process alone, from ahead of the
    start until the handlers that kill the group stand. In a fork of `contained` the call returns the parent's cached
    result, a failure included, and a `Crash` where the parent built none."""
    if getattr(contained, "forked", False): return Crash("the tools binary is built by the aggregate's parent, which built none")
    mask = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM, signal.SIGINT})
    try:
        built = Path(tempfile.mkdtemp(prefix="verify-receipts-tools-", dir=(ROOT / "target").mkdir(exist_ok=True) or ROOT / "target"))
        atexit.register(lambda maker=os.getpid(): os.getpid() == maker and shutil.rmtree(built, ignore_errors=True))
        with tempfile.TemporaryFile() as log, subprocess.Popen(["bash", str(ROOT / "scripts/tool.sh"), "--fresh-build", str(built), "scan-tag-compare",
                                                                "limits"], stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True, preexec_fn=lambda: signal.pthread_sigmask(signal.SIG_SETMASK, mask)) as done:
            group, maker = done.pid, os.getpid()

            def stop():
                if os.getpid() == maker and done.poll() is None:
                    os.killpg(group, signal.SIGKILL)
                    with contextlib.suppress(subprocess.TimeoutExpired):
                        done.wait(timeout=10)

            def ended(number, frame):
                stop()
                signal.signal(number, held[number])
                os.kill(os.getpid(), number)

            atexit.register(stop)
            held = {number: signal.signal(number, ended) or signal.SIG_DFL for number in (signal.SIGTERM, signal.SIGINT) if signal.getsignal(number) is not signal.SIG_IGN}
            signal.pthread_sigmask(signal.SIG_SETMASK, mask)
            try:
                done.wait(timeout=getattr(scan_tool_binary, "seconds", 900))
            except subprocess.TimeoutExpired:
                os.killpg(group, signal.SIGKILL)
                done.wait()
            finally:
                for number, prior in held.items(): signal.signal(number, prior)
            log.seek(max(0, os.fstat(log.fileno()).st_size - (1 << 16)))
            tail = log.read()
        binary = next(built.glob("*/debug/kestrike-tools"), None)
    except OSError as error:
        return Crash(f"the tools binary is not built: {error}")
    finally:
        signal.pthread_sigmask(signal.SIG_SETMASK, mask)
    if done.returncode or binary is None:
        return Crash(f"the tools binary is not built: {(tail.decode('utf-8', 'replace').strip().splitlines() or [''])[-1]}")
    return binary


# The bounds of one start, far above a judgment's measured cost: under a second and about 10 KB of output.
SCAN_TOOL_LIMITS = ("--seconds", "60", "--bytes", str(64 << 20))


def scan_tool_document(tool, words, accepted=(0,), decode=None):
    """Return the exit and the one JSON document of TOOL WORDS, run by `bounded-start` under `SCAN_TOOL_LIMITS` from this
    process's own build with standard input a pipe this process holds until the start ends; anything else is `Crash`.
    Both output pipes are read together for at most twice the start's seconds; past that the pipe is closed, which
    ends the start, and the start is killed where it runs 10 seconds more. `decode` reads the document, `strict_json`
    where the caller names none."""
    done, last, binary = None, "", scan_tool_binary()
    if isinstance(binary, Crash): raise binary
    try:
        with subprocess.Popen([str(binary), str(ROOT), "bounded-start", *SCAN_TOOL_LIMITS, "--", tool, *words],
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as done:
            held, done.stdin = done.stdin, None
            try:
                out, err = done.communicate(timeout=2 * int(SCAN_TOOL_LIMITS[1]))
            except subprocess.TimeoutExpired as error:
                held.close()
                try:
                    done.communicate(timeout=10)
                except subprocess.TimeoutExpired:
                    done.kill()
                raise Crash(f"{tool} ran past {error.timeout} s") from error
            finally:
                held.close()
        last = (err.decode("utf-8", "replace").strip().splitlines() or [""])[-1]
        if done.returncode in accepted and not err:
            return done.returncode, (decode or strict_json)(out.decode("utf-8"))
    except (OSError, ValueError, RecursionError) as error:
        raise Crash(f"{tool} gave no JSON document: {error}; {last}") from error
    raise Crash(f"{tool} exited {done.returncode}: {last}")


def load_tlc_runner(fault=Crash):
    """Return `TLC_RUNNER` executed as the module `tlc_check`, which `sys.modules` holds ahead of the execution: the
    runner's dataclasses resolve their postponed annotations through that entry. A `.py` path always has a loader, so
    an absent file raises `FileNotFoundError` as it executes; an `Exception` there raises `fault` with its repr."""
    spec = importlib.util.spec_from_file_location("tlc_check", TLC_RUNNER)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    try:
        spec.loader.exec_module(module)
    except Exception as error:
        raise fault(f"{TLC_RUNNER} fails to load: {error!r}") from error
    return module


def judge_call(job, call):
    """Return `call(judge)` for the loaded judge of checker lane `job`; a judge's `Refusal`, caught against the class of the same load that raised it, is raised as `Crash`, which `main` reports as a JSON crash report."""
    judge = load_script(f"judge_{job}", CHECKER_JUDGES[job])
    try:
        return call(judge)
    except judge.Refusal as error:
        raise Crash(str(error)) from error


def kani_prepare(seconds):
    """Build the tools crate once into a new private directory ahead of the first contained judgment of a Kani lane,
    so every start of `judge-kani` in a contained child execs that binary and no child builds; a caller that has set
    `KANI_BUILD` starts no build. The build runs in a process group of its own, which receives SIGKILL once `seconds`
    pass; a build that fails leaves `KANI_BUILD` empty and its reason in `KANI_UNBUILT`."""
    if KANI_BUILD:
        return
    directory = Path(tempfile.mkdtemp(prefix="verify-receipts-tools-"))
    atexit.register(shutil.rmtree, directory, True)
    try:
        built = subprocess.Popen(["bash", str(ROOT / "scripts/tool.sh"), "--fresh-build", str(directory), "judge-kani", "-h"],
                                 stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    except OSError as error:
        KANI_UNBUILT[:] = [f"the private build of judge-kani cannot start: {error}"]
        return
    try:
        err = built.communicate(timeout=max(seconds, 0))[1]
    except subprocess.TimeoutExpired:
        os.killpg(built.pid, signal.SIGKILL)
        built.communicate()
        KANI_UNBUILT[:] = [f"the private build of judge-kani ran past the aggregate's {int(seconds)} s left"]
        return
    binaries = sorted(directory.glob("*/debug/kestrike-tools"))
    if built.returncode or len(binaries) != 1:
        KANI_UNBUILT[:] = [f"the private build of judge-kani ended with exit {built.returncode}: {err.decode('utf-8', 'replace')[-2000:]}"]
        return
    KANI_BUILD[:] = [str(binaries[0]), str(ROOT)]


def kani_run(*words):
    """Return the standard output of `judge-kani WORDS`, started through `bounded-start` under `RESULT_BYTES` and
    `REJUDGE_SECONDS`, or in a contained child under its deadline's seconds less `KANI_MARGIN`, at its clean end:
    exit 0 with standard error empty. Every other end is a `Crash`, and a contained child with no private build or
    under a second left starts nothing. `bounded-start` ends its tool once its standard input closes, so this
    process holds that pipe's write end until `communicate` has read both streams to their end."""
    seconds = REJUDGE_SECONDS if CHILD_DEADLINE is None else int(CHILD_DEADLINE - time.monotonic()) - KANI_MARGIN
    if CHILD_DEADLINE is not None and (not KANI_BUILD or seconds < 1):
        raise Crash(f"judge-kani {' '.join(words)} has {seconds} s and {len(KANI_BUILD) and 'a' or 'no'} private build in a contained child"
                    + "".join(f": {reason}" for reason in KANI_UNBUILT))
    command = [*(KANI_BUILD or ["bash", str(ROOT / "scripts/tool.sh")]), "bounded-start", "--seconds", str(seconds),
               "--bytes", str(RESULT_BYTES), "--", "judge-kani", *words]
    read, write = os.pipe()
    try:
        child = subprocess.Popen(command, stdin=read, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        out, err = child.communicate()
    except OSError as error:
        raise Crash(f"{' '.join(command)} cannot start: {error}") from error
    finally:
        os.close(read)
        os.close(write)
    if child.returncode or err:
        raise Crash(f"{' '.join(command)} ended with exit {child.returncode} and standard error {err.decode('utf-8', 'replace')[-2000:]!r}")
    try:
        return out.decode("utf-8")
    except UnicodeDecodeError as error:
        raise Crash(f"{' '.join(command)} printed no UTF-8: {error}") from error
kani_tool = cache(kani_run)


# The words ahead of `bounded-start` in each start of the tool `judge-genmc`.
GENMC = ["bash", str(ROOT / "scripts/tool.sh")]


def genmc_tool(*words):
    """Return the standard output of `judge-genmc <words>`, started through `bounded-start` under `REJUDGE_SECONDS`
    and `RESULT_BYTES`, at its clean end: exit 0 with standard error empty. Every other end is a `Crash` that names
    the command, its exit and its standard error. `bounded-start` ends its tool once its standard input closes, so
    this process holds that pipe's write end until `communicate` has read both streams to their end."""
    command = [*GENMC, "bounded-start", "--seconds", str(REJUDGE_SECONDS), "--bytes", str(RESULT_BYTES), "--",
               "judge-genmc", *words]
    read, write = os.pipe()
    try:
        child = subprocess.Popen(command, stdin=read, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        out, err = child.communicate()
    except OSError as error:
        raise Crash(f"{' '.join(command)} cannot start: {error}") from error
    finally:
        os.close(read)
        os.close(write)
    if child.returncode or err:
        raise Crash(f"{' '.join(command)} ended with exit {child.returncode} and standard error {err.decode('utf-8', 'replace')!r}")
    try:
        return out.decode("utf-8")
    except UnicodeDecodeError as error:
        raise Crash(f"{' '.join(command)} printed no UTF-8: {error}") from error


def genmc_json(*words):
    """Return the one JSON value `judge-genmc <words>` prints, decoded by `strict_json`; any other output is a crash."""
    try:
        return strict_json(genmc_tool(*words))
    except (ValueError, RecursionError) as error:
        raise Crash(f"judge-genmc {' '.join(words)} printed no JSON value: {error}") from error


def genmc_cases(profile, declared):
    """Return the cases `judge-genmc cases` prints for `profile`: lines that each end in a line feed, each a case of
    `declared`, the GenMC declaration its caller read before the start, none twice."""
    out = genmc_tool("cases", f"--profile={profile}")
    cases = out[:-1].split("\n") if out[:-1] else []
    if not out.endswith("\n") or len(set(cases)) != len(cases) or not set(cases) <= set(declared["cases"]):
        raise Crash(f"judge-genmc cases --profile {profile} printed {out!r}, which is no list of declared cases")
    return cases


def judge_tlc(*words):
    """Return the JSON document the tool `judge-tlc` prints for `words`, started by `scan_tool_document`."""
    return scan_tool_document("judge-tlc", [str(word) for word in words])[1]


def judge_tlc_names(*words):
    """Return the strings of the JSON array `judge_tlc(*words)` prints; any other document is a `Crash`."""
    names = judge_tlc(*words)
    if not isinstance(names, list) or not all(isinstance(name, str) for name in names):
        raise Crash(f"judge-tlc {words[0]} printed no array of strings")
    return names


def load_select_tests():
    return load_script("select_tests", ROOT / "scripts/select-tests.py")


def checker_declaration(job):
    """Return a checker lane's declaration; for Kani, the profiles the tool `judge-kani` expands from it."""
    if job == "kani":
        return {"profiles": json.loads(kani_tool("profiles"))}
    return read_json(CHECKER_JOBS[job])


def derive_checker_receipt(job, module, evidence, revision, ci=None):
    """Return the receipt the checker lane's judge derives from the evidence directory, and whether the lane's
    `report.json` is the report that judgment produces; the tool scan-tag-compare derives a tag comparison lane's.

    A profiled (GenMC, Kani or TLC) judgment is derived under `module`, the credited profile. The judgment runs away from the
    lane's host on import and at aggregation alike: GenMC's is the started `judge-genmc derive`, and a `HOSTED` judge and
    the tool `judge-kani`'s `derive` run no tool and read no file that the evidence's identity names (Kani's judgment runs
    the judging checkout's Git to list its tracked sources), and take the lane's recorded paths by their names under its
    checkout and evidence directory. The toolchain files are checked by the lane's own judge step, on the host that ran
    them. The quint join judges the shard runs of `ci`, the run and attempt the caller expects, and with no `ci` those of
    the run the environment names, a GitHub run and attempt or a host run.
    """
    if job == "kani":
        derived = json.loads(kani_run("derive", f"--evidence={evidence}", *(["--revision", revision] if revision else []), "--profile", module))
        return derived["receipt"], same_json(derived["report"], read_json(Path(evidence) / "report.json"))
    if job in TAG_COMPARE:
        return (document := scan_tool_document("scan-tag-compare", ["derive", f"--evidence={evidence}", *([f"--revision={revision}"] if revision is not None else [])])[1])["receipt"], \
            same_json(document["report"], read_json(Path(evidence) / "report.json"))
    if job == "genmc":
        pair = genmc_json("derive", f"--profile={module}", f"--evidence={evidence}", f"--revision={revision or ''}")
        if not isinstance(pair, dict) or pair.keys() != {"receipt", "report"}:
            raise Crash(f"judge-genmc derive printed {pair!r}, which is no report and receipt")
        return pair["receipt"], same_json(pair["report"], read_json(Path(evidence) / "report.json"))
    if job == "tlc":
        pair = judge_tlc("derive", "--profile", module, f"--evidence={evidence}", f"--revision={revision}")
        report, derived = pair["report"], pair["receipt"]
    else:
        judge = load_script(f"judge_{job}", CHECKER_JUDGES[job])
        report, derived = judge.derive(Path(evidence), revision, *([module] if job in PROFILED else []),
                                       **({"host": False} if job in HOSTED else {"run": ci} if job == "quint" else {}))
    return derived, same_json(report, read_json(Path(evidence) / "report.json"))


def credited_modules(job, module):
    """Return the modules whose records a receipt for `module` credits.

    A GenMC, Kani or TLC run judges every test of `profile_cases(module)`, so its receipt also credits each profile
    whose declared tests that run judges: a `scheduled` receipt credits the `pr` records, and a `pr` receipt
    never credits the scheduled domain. A TLC profile that the runner defines and the declaration omits credits the
    declared tiers whose cases that run judges. Every other lane credits its own module.
    """
    if job not in PROFILED:
        return {module}
    expected = checker_declaration(job)
    if module not in expected["profiles"] and not (
            job == "tlc" and module in load_tlc_runner().PROFILES):
        return {module}
    judged = (set(judge_tlc_names("profile-cases", "--profile", module)) if job == "tlc" else
              set(kani_tool("cases", "--profile", module).splitlines() if job == "kani" else genmc_cases(module, expected) if job == "genmc"
                  else judge_call(job, lambda judge: judge.profile_cases(expected, module))))
    return {name for name, tests in expected["profiles"].items() if set(tests) <= judged}


def read_json(path):
    try:
        return json.loads(Path(path).read_text(encoding="utf-8"))
    except (OSError, ValueError, RecursionError) as error:
        raise Crash(f"unreadable {path}: {error}") from error


def same_json(left, right):
    """Whether `left` and `right` are one JSON value: equal, and of one type at every level. `==` holds `false`
    equal to `0`, `true` to `1` and `1.0` to `1`, so a saved value compared with it can differ from the derived one
    in its type alone; a saved receipt or report is the derived one only under this comparison."""
    if isinstance(left, dict) and isinstance(right, dict):
        return left.keys() == right.keys() and all(same_json(value, right[key]) for key, value in left.items())
    if isinstance(left, list) and isinstance(right, list):
        return len(left) == len(right) and all(map(same_json, left, right))
    return type(left) is type(right) and left == right


def read_catalog():
    """Return the obligation catalog, decoded by `strict_json`; a catalog that cannot be read or decoded is a crash."""
    try:
        return strict_json(CATALOG.read_text(encoding="utf-8"))
    except (OSError, ValueError, RecursionError) as error:
        raise Crash(f"unreadable {CATALOG}: {error}") from error


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def committed_inputs():
    """Return the digest of each committed file the judgment reads, keyed by its repository path."""
    return {str(path.relative_to(ROOT)): sha256(path) for path in COMMITTED}


def checker_inputs(job):
    """Return the repository paths of a checker lane's declaration and every input it binds.

    An RC11 declaration lists litmus tests beside it. A GenMC declaration's cases name RC11 litmus tests, so its inputs
    include `verification/rc11/expected.json`, and it names the kernel package it builds under the recipe and patches beside
    it; the sources are the ones `judge-genmc declared-sources` prints: the package's, the production sources its `#[path]` attributes
    include, and the production sources the declaration lists as transcribed. A Verus lane's judge names its inputs: the
    declaration, the trust inventory, the package sources and the production sources the declaration lists. A Kani lane
    binds the tool's committed list: the declarations, the manifests, the tracked files of the compiled packages and the
    judge's own hashed sources. A TLC lane binds its declaration and every model,
    configuration and the runner under `tla/`, and a Quint lane its declaration, the model and the runner under `quint/`,
    the manifests and tracked package files the Kani judge lists, which its replay cases compile, and the build inputs
    of the binder replay's writer. A tag comparison lane binds its declaration and `scripts/scan-barriers.py`."""
    if job in ("verus", "kani"):
        return [ROOT / path for path in json.loads(kani_tool("committed"))] if job == "kani" else judge_call(job, lambda judge: judge.committed())
    if job in ("tlc", "quint"):
        return [CHECKER_JOBS[job], *(map(ROOT.joinpath, judge_tlc_names("model-files")) if job == "tlc" else
                                     judge_call(job, lambda judge: judge.model_files()))]
    if job in TAG_COMPARE:
        return [CHECKER_JOBS[job]]
    declaration = CHECKER_JOBS[job]
    if job == "rc11":
        return [declaration, *(declaration.parent / "litmus" / f"{name}.litmus" for name in sorted(read_json(declaration)["tests"]))]
    sources = genmc_json("declared-sources")
    if not isinstance(sources, list) or not all(isinstance(source, str) for source in sources):
        raise Crash(f"judge-genmc declared-sources printed {sources!r}, which is no list of paths")
    return [
        declaration, ROOT / "verification/rc11/expected.json", declaration.parent / "provision.sh",
        *sorted((declaration.parent / "patches").glob("*.patch")), *map(Path, sources),
    ]


def workflow_jobs(text):
    """Return each job's needs, timeout, step budgets and whether an upload step is unconditional and strict."""
    jobs, job, step = {}, None, None
    lines = text.splitlines()
    start = lines.index("jobs:") + 1
    for line in lines[start:]:
        if re.match(r"^  [\w-]+:$", line):
            job = jobs.setdefault(line.strip()[:-1], {"needs": [], "timeout": None, "budget": 0, "upload": False, "steps": []})
            step = None
            continue
        if job is None or not line.strip():
            continue
        if line.startswith("      - "):
            step = {"always": False, "upload": False, "strict": False, "credit": False}
            job["steps"].append(step)
        if step is not None:
            step["always"] |= "if: always()" in line
            step["upload"] |= "uses: actions/upload-artifact" in line
            step["strict"] |= "if-no-files-found: error" in line
            step["credit"] |= "verify-receipts.py credit" in line
        needs = re.match(r"^    needs: \[?([^\]]+)\]?$", line)
        if needs:
            job["needs"] = [name.strip() for name in needs.group(1).split(",")]
        timeout = re.match(r"^    timeout-minutes: (\d+)$", line)
        if timeout:
            job["timeout"] = int(timeout.group(1))
        job["budget"] += sum(int(minutes) for minutes in BUDGET.findall(line))
    for job in jobs.values():
        job["upload"] = any(s["upload"] and s["always"] and s["strict"] for s in job["steps"])
        job["credit"] = any(s["credit"] and s["always"] for s in job["steps"])
    return jobs


def check_shape(record):
    if not isinstance(record, dict) or set(FIELDS) - set(record):
        return f"needs the fields {list(FIELDS)}"
    if not all(isinstance(record[key], str) and record[key] for key in ("id", "property", "transition", "invariant", "job")):
        return "id, property, transition, invariant and job need text"
    if not isinstance(record["tests"], list) or not all(isinstance(t, str) for t in record["tests"]):
        return "tests must be a list of names"
    if not isinstance(record["controls"], list) or not all(
        isinstance(c, dict) and isinstance(c.get("test"), str) and "violation" in c for c in record["controls"]
    ):
        return "controls must be a list of {test, violation}"
    if "module" in record and not isinstance(record["module"], str):
        return "module must be a name"
    if not record["tests"] and not record["controls"] and record["job"] not in FUZZ:
        return "needs a test or a control"
    return None


def known_tests(inventory, record):
    """Return (declared, ignored) names the record's job and module may cite."""
    if record["job"] == "loom":
        module = inventory["loom"].get(record.get("module"))
        if module is None:
            return set(), set()
        return set(module["tests"]), set(module["ignored"])
    if record["job"] in PROFILED:
        return set(checker_declaration(record["job"])["profiles"].get(record.get("module"), [])), set()
    if record["job"] in CHECKER_JOBS:
        return set(read_json(CHECKER_JOBS[record["job"]])["tests"]), set()
    if record["job"] in MIRI_SELECTIONS:
        return set(inventory[MIRI_SELECTIONS[record["job"]]]["tests"]), set(inventory["miri"]["ignored"])
    if record["job"] in QUALIFIED:
        return set(load_select_tests().selection_of(inventory["qualified"][record["job"]])), set()
    if record["job"] == "qemu":
        return set(inventory["qemu"]["tests"]), set()
    if record["job"] == "asan":
        asan = inventory["asan"]
        return (
            {name for witnesses in asan["required"].values() for name in witnesses["tests"]},
            {name for names in asan["ignored"].values() for name in names},
        )
    declared = {
        name for crate in inventory["ordinary"].values()
        for witnesses in crate.get("required", {}).values() for name in witnesses["tests"]
    }
    ignored = {name for crate in inventory["ordinary"].values() for names in crate["ignored"].values() for name in names}
    return declared, ignored


@cache
def module_scopes(test, crate="*"):
    """Return the text of every module scope under `crate` (any crate by default) that the test's module path
    resolves to in full from one of the crate's roots, one direct declaration at a time, each beside the crate
    directory it came from. A path that resolves in no crate returns none."""
    parents = tuple(test.split("::")[:-1])
    scopes = []
    for source in sorted(ROOT.glob(f"crates/{crate}/src")):
        for root, directory in crate_roots(source):
            scopes += [(text, source) for text, left in module_texts(root, directory, parents) if not left]
    return tuple(scopes)


def module_file(test, crate="*"):
    """Return the text of the first module scope that the test's module path resolves to, with no names left, or
    an empty text beside the unresolved names."""
    scopes = module_scopes(test, crate)
    return (scopes[0][0], ()) if scopes else ("", tuple(test.split("::")[:-1]))


def crate_roots(source):
    """Return each crate root of the package whose sources are `source`, `lib.rs` then `main.rs`: the root file's
    text with each `include!` of a sibling file in its code replaced by that file's text, beside the directory its
    modules resolve under. An `include!` line inside a comment or a literal stays as written, and so does the line
    of a file that cannot be read: rustc refuses a build that compiles such a call, so a tree that builds holds it
    behind a condition. The file is read by `crate_source`, the reader of the shared walk, which passes over the
    same call, so what cannot be read is one thing in both: a file that is absent, no regular file of the crate,
    no UTF-8, over the byte bound or cut inside a block comment, which would take each item behind the call
    with it. A package with a library and a binary has both roots, and a directory with neither has none."""
    def spliced(found, code):
        if code[found.end() - 1] != ";":
            return found[0]
        try:
            return crate_source(source / found[1], source.parent)[1]
        except Unreadable:
            return found[0]

    roots = []
    for name in ("lib.rs", "main.rs"):
        path = source / name
        if path.is_file():
            text = path.read_text(encoding="utf-8")
            code = masked(text)
            include = r'^[ \t]*(?:::)?(?:core::|std::)?include!\("([^"/]+)"\);'
            text = re.sub(include, lambda found, code=code: spliced(found, code), text, flags=re.M)
            roots.append((text, source))
    return roots


# The attributes before a `mod` declaration in masked code, each of which may wrap across lines and nest brackets
# one level deep.
ATTRIBUTES = r"(?:#\[(?:[^\[\]]|\[[^\[\]]*\])*\]\s*)*"
PATH_ATTRIBUTE = r'#\[\s*path\s*=\s*(?:r#*)?"([^"]+)"#*\s*\]'
# `#[cfg(any())]` holds for no build, so rustc compiles nothing under a declaration that carries it.
NEVER_COMPILED = r"#\[\s*cfg\s*\(\s*any\s*\(\s*\)\s*\)\s*\]"


def module_texts(text, directory, names, file_dir=None, inline=False):
    """Return `(scope, names left)` for each module scope that the module `names` lead to from the scope `text`,
    whose child modules resolve under `directory`.

    Each name resolves through every declaration of it made directly in the current scope, outside any inline `mod`
    block, comment or literal: an inline `mod name {` block becomes the scope, its children resolving under
    `directory/name` or under its `#[path]` directory; a `#[path = "file"] mod name;` declaration moves the scope
    into that file, relative to the declaring file's directory, or to the children's directory inside an inline
    block, and its children resolve beside it; and a plain `mod name;` moves it into `directory/name.rs` or
    `directory/name/mod.rs`, whose children resolve under `directory/name`. A declaration's attributes are read
    from its code, each across the lines it wraps over, so an attribute inside a comment is none. A declaration
    whose path override this reader cannot parse, as under `cfg_attr`, leads to a scope it cannot read, returned as
    an empty text with no names left. A declaration whose file is missing, whose block has no closing brace, or
    which carries `#[cfg(any())]` leads nowhere; a name with no declaration that leads somewhere ends the walk with
    the names left."""
    file_dir = directory if file_dir is None else file_dir
    if not names:
        return [(text, ())]
    found = []
    for kind, path in module_declarations(text, names[0]):
        if kind == "unreadable":
            found.append(("", ()))
            continue
        base = directory if inline else file_dir
        if isinstance(kind, tuple):
            opened, closed = kind
            child = base / path if path else directory / names[0]
            found += module_texts(text[opened + 1:closed - 1], child, names[1:], file_dir, True)
        elif path:
            target = base / path
            if target.is_file():
                found += module_texts(target.read_text(encoding="utf-8"), target.parent, names[1:], target.parent)
        else:
            files = [file for file in (directory / f"{names[0]}.rs", directory / names[0] / "mod.rs") if file.is_file()]
            if files:
                found += module_texts(files[0].read_text(encoding="utf-8"), directory / names[0], names[1:], files[0].parent)
    return found or [(text, names)]


@cache
def module_declarations(text, name):
    """Return each declaration of the module `name` made directly in the scope `text`, in source order, as
    `(kind, path)`, for `module_texts` to follow: kind `"unreadable"` for a path override this reader cannot parse,
    the `(opened, closed)` brace span of an inline block, or `"file"` for a declaration ending in `;`, beside the
    `#[path]` value it carries or None. A declaration inside a comment, a literal or an inline `mod` block with a
    matched closing brace is left out, and so is one under `#[cfg(any())]`. The unreadable-override check comes
    before the closing-brace check, so an unreadable override is listed even on a block with no closing brace,
    and a readable block with no closing brace is left out. The answer depends on the text alone."""
    code = masked(text)
    header = pattern(r"^[ \t]*(" + ATTRIBUTES + r")(?:pub(?:\([^)]*\))?\s+)?mod\s+" + re.escape(name) + r"\s*(;|\{)",
                     re.MULTILINE)
    modules = module_spans(text)
    found = []
    for declared in header.finditer(code):
        if any(opened < declared.start() < closed for opened, closed in modules):
            continue
        if re.search(NEVER_COMPILED, declared.group(1)):
            continue
        attributes = text[declared.start(1):declared.end(1)]
        path = next((found for found in re.finditer(PATH_ATTRIBUTE, attributes)
                     if code[declared.start(1) + found.start()] == "#"), None)
        if path is None and re.search(r"\bpath\b", code[declared.start(1):declared.end(1)]):
            found.append(("unreadable", None))
            continue
        if declared.group(2) == "{":
            opened = declared.end() - 1
            closed = next((end for start, end in modules if start <= opened < end), None)
            if closed is None:
                continue
            found.append(((opened, closed), path.group(1) if path else None))
        else:
            found.append(("file", path.group(1) if path else None))
    return tuple(found)


@cache
def pattern(source, flags=0):
    """Return `source` compiled with `flags`, once per process for each pattern text."""
    return re.compile(source, flags)


@cache
def rust_lexer():
    """Return the Rust comment and literal lexer of scripts/judge-rc11.py."""
    return load_script("judge_rc11", Path(__file__).resolve().parent / "judge-rc11.py").rust_lexemes


@cache
def masked(text):
    """Return `text` with every comment and the contents of every string and char literal replaced by spaces, line
    breaks kept, so offsets into it are offsets into `text` and only code matches a pattern."""
    out = list(text)
    lexemes = rust_lexer()
    for _, start, end in lexemes(text):
        for index in range(start, end):
            if out[index] != "\n":
                out[index] = " "
    return "".join(out)


def source_of(test, crate="*"):
    """Return the text of the innermost module scope, a module file or the body of an inline `mod` block, that the
    test's module path resolves to from a crate root, or an empty text for a path that resolves nowhere."""
    return module_file(test, crate)[0]


def spans(source, header):
    """Yield the (start, end) span of each item whose header `header` matches in the code of `source`, from its
    attributes through its closing brace, counting braces outside comments and literals."""
    code = masked(source)
    yield from closed_items(code, (found.span() for found in pattern(header, re.M).finditer(code)))


def fn_spans(source, name):
    """Yield the span `spans(source, fn_header(name))` yields for each fn `name` of `source`, its header found
    by `fn_matches`."""
    code = masked(source)
    yield from closed_items(code, fn_matches(name, code))


def closed_items(code, headers):
    """Yield (start, end) for each header `(start, end)` of `headers` whose first `{` at or after the header's end
    has a closing brace in `code`: the header's start through that brace."""
    closes = brace_closes(code)
    for opened, ended in headers:
        start = code.find("{", ended)
        if start in closes:
            yield opened, closes[start] + 1


@cache
def brace_closes(code):
    """Return the offset of the brace that closes each opening brace of `code` that one closes, keyed by the
    opening brace's offset: the first `}` after it at which the braces between them balance. The map is read-only,
    so every caller reads the one cached for the text."""
    closes, opened = {}, []
    for brace in re.finditer(r"[{}]", code):
        if brace.group() == "{":
            opened.append(brace.start())
        elif opened:
            closes[opened.pop()] = brace.start()
    return MappingProxyType(closes)


# The header of a fn up to its name: its attribute lines, captured as group 1, then its signature.
FN_PREFIX = r"^((?:[ \t]*#\[[^\n]*\]\n)*)[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+"
# `FN_PREFIX` followed by the fn's name, captured as group 2.
FN_WORD = FN_PREFIX + r"(\w+)"


def fn_header(name):
    """Return the header pattern of the fn `name`: its attribute lines, captured as group 1, then its signature."""
    return FN_PREFIX + re.escape(name) + r"\b"


@cache
def fn_headers(code):
    """Return, for each name, the (start, end) of every line start in `code` where `FN_PREFIX` matches and the
    word after it is that name, in offset order. The prefix reads each attribute line, the whitespace, `pub`,
    `async` and `fn` in one way only, so at each line start it ends at one offset, and `fn_header(name)` matches
    there exactly when the word at that offset is `name`. The map and its sequences are read-only."""
    headers = {}
    for found in pattern(r"^(?=" + FN_WORD[1:] + r")", re.M).finditer(code):
        headers.setdefault(found.group(2), []).append((found.start(), found.end(2)))
    return MappingProxyType({name: tuple(offsets) for name, offsets in headers.items()})


def fn_matches(name, code):
    """Yield the (start, end) of each match `re.finditer(fn_header(name), code, re.M)` yields. For a name of word
    characters they come from `fn_headers`, taking each match that starts at or after the end of the one before."""
    if not re.fullmatch(r"\w+", name):
        yield from (found.span() for found in pattern(fn_header(name), re.M).finditer(code))
        return
    ended = 0
    for start, end in fn_headers(code).get(name, ()):
        if start >= ended:
            yield start, end
            ended = end


MODULE_HEADER = r"^[ \t]*(?:#\[[^\n]*?\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*(?=\{)"


@cache
def module_spans(scope):
    """Return inline module spans shared by tests in the same immutable source text."""
    return tuple(spans(scope, MODULE_HEADER))


@cache
def direct_items(scope, name):
    """Return the text of each fn `name` that `scope` declares directly, outside any inline `mod` block it holds;
    the answer depends on the two texts alone."""
    modules = module_spans(scope)
    return tuple(scope[start:end] for start, end in fn_spans(scope, name)
                 if not any(opened < start < closed for opened, closed in modules))


def direct_tests(scope, name):
    """Yield the text of each `#[test]` fn `name` that `scope` declares directly. For a name of word characters
    one shared pattern reads each item's header, and the word it captures must be the name, which is where
    `fn_header(name)` matches."""
    word = re.fullmatch(r"\w+", name) is not None
    header = pattern(FN_WORD, re.M) if word else pattern(fn_header(name), re.M)
    for item in direct_items(scope, name):
        match = header.match(item)
        if match is not None and (not word or match.group(2) == name) \
                and re.search(r"^[ \t]*#\[test\]$", match.group(1), re.M):
            yield item


@cache
def declares_test(test, crate):
    """Return whether `crate`'s sources hold the test as a `#[test]` fn under its module path.

    `module_scopes` resolves the module path from the crate root, and the
    fn with `#[test]` among its attributes is a direct item of a resolved
    scope. A path that leaves names unresolved, a production fn or method
    of the same name, a test under another module or a test of another
    crate is no witness.
    """
    name = test.rsplit("::", 1)[-1]
    return any(next(direct_tests(scope, name), None) is not None for scope, _ in module_scopes(test, crate))


@cache
def control_text(test, job=None, crate="*"):
    """Return the named test fn's item text: its attributes, signature and body.

    A control's violation text is bound to the control itself, so a
    `should_panic(expected = ...)` attribute or an assertion in the body
    satisfies admission and text asserted elsewhere in the module does not.
    The fn is a direct item of the scope its module path resolves to in
    `crate`; with no crate named, the path must resolve to a fn in one
    crate only, and a path that leaves names unresolved, or a nested fn of
    the same name, supplies no text. Every scope the path reaches in that
    crate must define the fn as a direct item, and every definition must
    be the same text: one file that two declarations reach supplies its
    fn, while definitions that differ, as under exclusive `cfg`
    predicates, a reached scope with no direct fn of that name, and a
    declaration whose path override the reader cannot parse supply no
    text. The reader evaluates no `cfg` predicate and expands no macro
    and, outside a crate root, no `include!`. A fn that one of those
    supplies in the same scope as a visible fn of the name is not seen,
    and the visible fn supplies the text; review of the committed
    sources covers that layout, and the lane's receipt records only that
    a fn of the name ran and passed. The fn's own attributes are read
    one per line.
    A TLC control is a runner case, and its text is the outcome the case
    declares; a Quint control's is its declared outcome and the property
    it checks, which the control's violation text must equal. A TLC runner whose load raises an `Exception`, or a
    Quint runner its judge refuses, is a crash. The text comes from committed sources, so one process reads
    each control once however many records cite it.
    """
    if job in ("tlc", "quint"):
        cases = runner_cases(job)
        if test not in cases:
            return ""
        case = cases[test]
        return case.expected if job == "tlc" else f"{case.expected} {case.invariant or case.temporal}"
    if job in TAG_COMPARE:
        return next((site.get("flags", "") for site in read_json(CHECKER_JOBS[job])["sites"] if site["site"] == test), "")
    name = test.rsplit("::", 1)[-1]
    held = [(direct_items(scope, name), source) for scope, source in module_scopes(test, crate)]
    crates = {source for items, source in held if items}
    texts = {item for items, _ in held for item in items}
    if len(crates) != 1 or len(texts) != 1 or any(not items for items, source in held if source in crates):
        return ""
    return texts.pop()


# The cases of each checker runner that the running `admit` pass has read, keyed by job, or None outside a pass.
# The sources stay unchanged for the length of a pass, so a pass loads each runner at most once. A later pass loads
# a runner only for a control that the process-wide `control_text` cache has yet to answer.
PASS_CASES = None


def runner_cases(job):
    """Return the cases of checker lane `job`'s runner keyed by name, read at most once per `admit` pass and on
    every call outside one. Callers read the map and its cases. A runner load that raises an `Exception` is a `Crash`."""
    if PASS_CASES is not None and job in PASS_CASES:
        return PASS_CASES[job]
    cases = ({case.name: case for case in load_tlc_runner().cases()} if job == "tlc" else
             judge_call(job, lambda judge: {case.name: case for case in judge.runner().cases()}))
    if PASS_CASES is not None:
        PASS_CASES[job] = cases
    return cases


def admit(catalog, inventory, jobs):
    """Return the catalog's refusals against the inventory and the workflow jobs. For the length of this call,
    `PASS_CASES` holds each checker runner's cases once loaded; it is None again when the call returns or raises."""
    global PASS_CASES
    PASS_CASES = {}
    try:
        return catalog_refusals(catalog, inventory, jobs)
    finally:
        PASS_CASES = None


def catalog_refusals(catalog, inventory, jobs):
    """Return the refusals `admit` reports, census refusals excluded."""
    refusals, seen, covered = [], set(), set()

    def refuse(code, record, reason):
        refusals.append({"code": code, "record": record, "reason": reason})

    if catalog.get("baseline") != inventory["baseline"]:
        refuse("baseline-mismatch", None, f"catalog baseline {catalog.get('baseline')!r}, inventory {inventory['baseline']}")
    gate = jobs.get(GATE, {"needs": []})
    derived = {
        name: crate for crate, declaration in inventory["ordinary"].items()
        for witnesses in declaration.get("required", {}).values() if "catalog" in witnesses for name in witnesses["tests"]
    }
    for index, record in enumerate(catalog.get("records", [])):
        problem = check_shape(record)
        if problem:
            refuse("malformed-record", record.get("id") if isinstance(record, dict) else index, problem)
            continue
        covered.add((record["job"], record.get("module")))
        name = record["id"]
        if name in seen:
            refuse("duplicate-record", name, "id repeats an earlier record")
        seen.add(name)
        if record["job"] not in jobs or record["job"] == GATE:
            refuse("missing-job", name, f"job {record['job']!r} is not a workflow job")
        else:
            for reason in structure_gaps(record["job"], jobs[record["job"]], gate):
                refuse("gate-structure", name, reason)
        if record["job"] in ("loom", *PROFILED) and record.get("module") not in modules_of(record["job"], inventory):
            refuse("nonexistent-test", name, f"module {record.get('module')!r} is not among the {record['job']} modules {modules_of(record['job'], inventory)}")
        declared, ignored = known_tests(inventory, record)
        for test in [*record["tests"], *(c["test"] for c in record["controls"])]:
            if test in ignored:
                refuse("ignored-required-test", name, f"{test} is a declared ignore")
            elif test not in declared:
                refuse("nonexistent-test", name, f"{test} is not in the inventory for job {record['job']}")
            elif test in derived and not declares_test(test, derived[test]):
                refuse("nonexistent-test", name, f"{test} is no #[test] fn under its module path in the {derived[test]} sources")
        for control in record["controls"]:
            if not isinstance(control["violation"], str) or not control["violation"].strip():
                refuse("missing-violation", name, f"control {control['test']} names no violation text")
            elif control["test"] in declared and (control["violation"] != control_text(control["test"], record["job"])
                                                  if record["job"] == "quint"
                                                  else control["violation"] not in control_text(
                                                      control["test"], record["job"], derived.get(control["test"], "*"))):
                refuse("missing-violation", name, f"{control['violation']!r} differs from the outcome of {control['test']}"
                       if record["job"] == "quint" else
                       f"{control['violation']!r} is absent from the attributes and body of {control['test']}")
        if not isinstance(record["reference"], str) or not record["reference"].strip():
            refuse("missing-reference", name, "the record names no independent reference")
    lanes = [(job, module) for job in jobs if jobs[job]["credit"] and job not in ENVELOPED for module in modules_of(job, inventory)]
    for job, module in lanes:
        if (job, module) not in covered:
            lane = f"{job} {module}" if module else job
            refuse("uncovered-lane", lane, f"no record names the credited lane {lane}; its credit step would credit nothing")
    # An enveloped domain credits itself, so its job's structure is checked here rather than through a record.
    for name in ENVELOPED:
        if name not in jobs:
            refuse("missing-job", name, f"the enveloped domain {name} has no workflow job")
            continue
        for reason in structure_gaps(name, jobs[name], gate):
            refuse("gate-structure", name, reason)
    return refusals


def census_judgment(catalog, inventory):
    """Return the atomic-site census's refusals against this catalog's shape-valid records and the inventory, each
    under the code `census`, and the needs-kernel obligations it reports, as the tool `classify-atomics` judges them.
    `admit` reports the malformed records."""
    admitted = {"records": [{"id": r["id"], "job": r["job"], "tests": r["tests"], "controls": [{"test": c["test"]} for c in r["controls"]]}
                            for r in catalog.get("records", []) if check_shape(r) is None]}
    document = tool_document("classify-atomics", ["check"], {"catalog": admitted, "inventory": inventory})
    refusals = [{"code": "census", "record": r["surface"], "reason": f"{r['code']}: {r['reason']}"} for r in document["refusals"]]
    return refusals, document["reported"]


TOOL_SECONDS = 60
TOOL_BYTES = 1 << 20


def tool_document(tool, words, inputs):
    """Return the JSON object that `bash scripts/tool.sh <tool> <words>` of this checkout writes on standard output,
    with `--<name> FILE` for each member of `inputs`, FILE a new file of a new private directory that holds the
    member's value as JSON. The object holds the lists `refusals` and `reported`, and the tool exits 1 exactly where
    `refusals` holds an entry. Any other end raises `Crash` with the command and the tool's error: the error text of
    the document an exit 2 writes, else the last line of standard error. The directory and its files are removed
    on every return and every raise; a SIGTERM or SIGHUP that reaches the main thread while the call runs stops
    and reaps the child, removes the directory and then ends the process by that signal."""
    shown = " ".join(["bash scripts/tool.sh", tool, *words])
    with terminations_raised():
        directory = None
        mask = signal.pthread_sigmask(signal.SIG_BLOCK, {signal.SIGTERM, signal.SIGHUP})
        try:
            try:
                directory = tempfile.mkdtemp(prefix=f"{tool}-")
            finally:
                signal.pthread_sigmask(signal.SIG_SETMASK, mask)
            arguments = []
            for name, value in inputs.items():
                path = os.path.join(directory, f"{name}.json")
                with open(path, "x", encoding="utf-8") as file:
                    file.write(json.dumps(value))
                arguments += [f"--{name}", path]
            command = ["bash", str(ROOT / "scripts/tool.sh"), "bounded-start", "--seconds", str(TOOL_SECONDS),
                       "--bytes", str(TOOL_BYTES), "--", tool, *words, *arguments]
            requester, held = os.pipe()
            try:
                run = subprocess.run(command, stdin=requester, capture_output=True, check=False)
            except OSError as error:
                raise Crash(f"{shown} cannot start: {error}") from error
            finally:
                os.close(requester)
                os.close(held)
        finally:
            if directory is not None:
                shutil.rmtree(directory, ignore_errors=True)
    try:
        document = json.loads(run.stdout.decode("utf-8"))
    except ValueError:
        document = None
    lines = run.stderr.decode("utf-8", "replace").splitlines()
    last = lines[-1] if lines else ""
    if run.returncode in (0, 1) and isinstance(document, dict) and all(
            isinstance(document.get(key), list) for key in ("refusals", "reported")) \
            and (run.returncode == 1) == bool(document["refusals"]):
        return document
    if run.returncode == 2 and isinstance(document, dict) and isinstance(document.get("error"), str):
        raise Crash(f"{shown} exited 2: {document['error']}")
    raise Crash(f"{shown} exited {run.returncode}: {last}")


class Terminated(BaseException):
    """A termination signal raised in the main thread; no handler of `LANE_FAULTS` catches it."""


@contextlib.contextmanager
def terminations_raised():
    """Raise `Terminated` for a SIGTERM or SIGHUP inside the block, and behind the block's cleanup restore the
    previous handlers and send the signal again, so the process ends with the status the signal gives. Off the main
    thread, where no handler can be installed, the block runs under the dispositions it has."""
    if threading.current_thread() is not threading.main_thread():
        yield
        return

    def terminated(number, _frame):
        raise Terminated(number)
    previous = {number: signal.getsignal(number) for number in (signal.SIGTERM, signal.SIGHUP)}
    caught = [number for number, handler in previous.items() if handler not in (signal.SIG_IGN, None)]
    for number in caught:
        signal.signal(number, terminated)
    try:
        yield
    except Terminated as ending:
        for number in caught:
            signal.signal(number, previous[number])
        signal.raise_signal(ending.args[0])
        raise
    finally:
        for number in caught:
            signal.signal(number, previous[number])


SOURCE_BYTES = 8 << 20
REGISTER_BYTES = 1 << 20


class Unreadable(Crash):
    """A source a judgment reads that is no regular UTF-8 file of at most its byte bound under its directory."""


def bounded_read(descriptor, limit):
    """Return the bytes of the open file `descriptor`, which it closes; ValueError when the descriptor names no
    regular file or the file holds more than `limit` bytes."""
    with os.fdopen(descriptor, "rb") as handle:
        if not stat.S_ISREG(os.fstat(handle.fileno()).st_mode):
            raise ValueError("it is no regular file")
        data = handle.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"it holds more than {limit} bytes")
    return data


@cache
def bounded_text(path, under, limit=SOURCE_BYTES):
    """Return the UTF-8 text of the file `path` names and its resolved path. The path resolves, through any link, to
    a file under the directory `under`, which is a regular file of at most `limit` bytes on the descriptor the text
    is read from; any other path raises Unreadable. One process reads each path once."""
    try:
        file = Path(path).resolve(strict=True)
        if not file.is_relative_to(Path(under).resolve(strict=True)):
            raise ValueError(f"it resolves outside {under}")
        data = bounded_read(os.open(file, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), limit)
        return data.decode("utf-8"), file
    except (OSError, ValueError, RuntimeError) as error:
        raise Unreadable(f"{path} cannot be read: {error}") from error


def rust_views(source, path, cut=False):
    """Return the code of the Rust `source`, with each comment blanked to spaces, its masked code, with each string
    and char literal also blanked after its first character, and the value of each string literal by its offset:
    the text between its quotes, escapes as written. Newlines stay, so offsets and lines index `source`. Comments
    nest as rustc nests them; a block comment that never closes raises Unreadable for `path`, or with `cut` is a
    comment to the end of `source`."""
    code, masked, strings, start = [], [], {}, 0
    for kind, begin, end in rust_lexer()(source):
        if kind == "unclosed" and cut:
            kind = "comment"
        if kind == "unclosed":
            raise Unreadable(f"{path}:{source.count(chr(10), 0, begin) + 1} opens a block comment that never closes")
        blank = re.sub(r"[^\n]", " ", source[begin:end]) if "\n" in source[begin:end] else " " * (end - begin)
        if kind == "comment":
            code += [source[start:begin], blank]
            masked += [source[start:begin], blank]
        else:
            code.append(source[start:end])
            masked += [source[start:begin + 1], blank[1:]]
            if kind == "string":
                raw = source[begin] == "r" and re.fullmatch(r'r(#*)"(.*)"\1', source[begin:end], re.S)
                strings[begin] = raw[2] if raw else source[begin + 1:end - 1]
        start = end
    return "".join([*code, source[start:]]), "".join([*masked, source[start:]]), strings


@cache
def crate_source(path, under):
    """Return the resolved path, text, code, masked code and string values of the Rust file `path` under the
    directory `under`, read once by `bounded_text`. The text is the file's as rustc gives it to its lexer:
    without a byte-order mark at its first character, and with a line feed for each carriage return that a line
    feed follows. So an attribute behind the mark is the file's first, a line that ends with the pair is a
    line, and a string written across such a line's end holds a line feed. Offsets and lines index that text."""
    text, file = bounded_text(path, under)
    text = text.removeprefix("\ufeff").replace("\r\n", "\n")
    return (file, text, *rust_views(text, file))


ATTRIBUTE = r"#\[(?:[^\[\]]|\[(?:[^\[\]]|\[[^\[\]]*\])*\])*\]"
VISIBILITY = r"(?:pub(?:\([^)]*\))?\s+)?"


BRACE = re.compile(r"[{}]")
PARENTHESIS = re.compile(r"[()]")


def closing(masked, opened, pair=BRACE):
    """Return the offset past the brace that closes the one at `opened` in masked code, or None; with `pair` as
    `PARENTHESIS`, past the parenthesis that closes the one at `opened`."""
    depth = 0
    for brace in pair.finditer(masked, opened):
        depth += 1 if brace[0] in "{(" else -1
        if depth == 0:
            return brace.end()
    return None


# A character of a name in masked code, as rustc reads an identifier: a letter, a digit, `_`, and each character
# outside ASCII that is no blank, so a combining mark ends no name. Masked code holds no comment and no literal
# content, and rustc accepts a character outside ASCII in code only in a name or as a blank.
NAME_CHARACTER = r"[^\x00-\x2f\x3a-\x40\x5b-\x5e\x60\x7b-\x7f\s\u200e\u200f]"
ITEM = re.compile(rf"^((?:[ \t]*(?:{ATTRIBUTE}[ \t]*)*\n)*)[ \t]*{VISIBILITY}(?:(?:async\s+)?(fn)|(mod))\s+"
                  rf"((?:r#)?{NAME_CHARACTER}+)\s*([;{{]?)", re.M)


def name_of(written):
    """Return the name that rustc gives an identifier written `written`: its NFC form, in which rustc compares
    two names. A raw identifier keeps its `r#`, as cargo prints it in a test ID."""
    return unicodedata.normalize("NFC", written)


def word_of(name):
    """Return the word of a name, which is the stem of its module's file: a raw identifier without its `r#`."""
    return name[2:] if name.startswith("r#") else name


@cache
def item_index(masked):
    """Return the fn and `mod` items of masked code by kind and name, the name as `name_of` gives it, each the
    match of its header: its attribute lines, captured as group 1, among which blank lines may stand, then its
    signature, and for a `mod` the `;` or `{` that ends its header as group 5."""
    index = {}
    for match in item_matches(masked):
        index.setdefault((match[2] or match[3], name_of(match[4])), []).append(match)
    return index


BLANK_LINES = re.compile(r"(?:[ \t]*\n)+")
# The end of a line ahead of one at which `ITEM` can match: a blank line or one that opens with an attribute,
# which its attribute lines take, or one that opens with the first word of a signature.
ITEM_LINE = re.compile(r"\n(?=[ \t]*(?:#|pub\b|async\b|fn\b|mod\b|\n))")


def item_matches(masked):
    """Yield each match that `ITEM.finditer(masked)` yields, in its order. `ITEM` matches at a line's start, and
    only at a line that `ITEM_LINE` leads to, so those lines are tried in turn. Where it fails at a blank line it
    fails at each line of the run of blank lines there and at the line behind the run: read from the blank line,
    `ITEM` passes the run as attribute lines and then tries what it tries from each of those lines. Those starts
    are passed over, which keeps the scan linear over the blank lines that masked comments leave."""
    at = 0
    while at < len(masked):
        found = ITEM.match(masked, at)
        if found:
            yield found
            at = found.end()
            if masked[at - 1] == "\n":
                continue
        elif blank := BLANK_LINES.match(masked, at):
            at = blank.end()
        line = ITEM_LINE.search(masked, at)
        if not line:
            return
        at = line.end()


@cache
def inline_modules(masked):
    """Return the span of each inline `mod` block of masked code, from its header match through its closing brace.
    Masked code holds no comment and no literal content, so every brace counted is code."""
    return tuple((match.start(), closing(masked, match.end(5) - 1) or len(masked))
                 for (kind, _), matches in item_index(masked).items() if kind == "mod"
                 for match in matches if match[5] == "{")


@cache
def brace_blocks(masked):
    """Return the span of each brace block of masked code, from its opening brace through the brace that closes
    it, or through the code's end where none does."""
    blocks, opened = [], []
    for brace in BRACE.finditer(masked):
        if brace[0] == "{":
            opened.append(brace.start())
        elif opened:
            blocks.append((opened.pop(), brace.end()))
    return tuple(sorted(blocks + [(start, len(masked)) for start in opened]))


UNBUILT = re.compile(r"#\[\s*cfg\s*\(\s*(?:any\s*\(\s*\)|false)\s*\)\s*\]")
# Over masked code: one inner attribute and the blank ahead of it, its bracket captured, and the bracket of a
# condition that no build meets.
INNER_ATTRIBUTE = re.compile(r"\s*#\s*!\s*(" + ATTRIBUTE[1:] + ")")
UNBUILT_INNER = re.compile(r"\[\s*cfg\s*\(\s*(?:any\s*\(\s*\)|false)\s*\)\s*\]")
# Over masked code: a file's first line where it is a shebang, `#!` with no `[` behind it, next to it or
# behind blank and comments, where the `[` makes the line an inner attribute.
SHEBANG = re.compile(r"#!(?!\s*\[)[^\n]*")


def unbuilt_scope(masked, scope):
    """Whether the scope `(start, end)` of masked code, a file's whole code or an inline `mod` block from its
    opening brace, opens with an inner attribute `#![cfg(any())]` or `#![cfg(false)]`, alone or among its other
    inner attributes: no build compiles such a module, so it declares nothing. The words of such a condition
    inside a `cfg_attr` are an attribute only where its condition holds, which is not weighed. A shebang at a
    file's first byte is passed over, as rustc passes it over, and the file's inner attributes open behind its
    line."""
    return any(UNBUILT_INNER.fullmatch(found[1]) for found in scope_opening(masked, scope))


def scope_opening(masked, scope):
    """Yield the match of each inner attribute that opens the scope `(start, end)` of masked code, in order."""
    at = scope[0] + masked.startswith("{", scope[0])
    if not at and (shebang := SHEBANG.match(masked)):
        at = shebang.end()
    while found := INNER_ATTRIBUTE.match(masked, at, scope[1]):
        yield found
        at = found.end()


# Over masked code, from the bracket of an attribute: the name `cfg`, and the whole of a `cfg` attribute with
# the span of its predicate. Masked code holds no content of a literal, so the last parenthesis of the bracket
# closes the predicate.
CFG_NAMED = re.compile(r"\[\s*cfg\b")
CFG_WHOLE = re.compile(r"\[\s*cfg\s*\((.*)\)\s*\]", re.S)
# One token of a predicate: a string, a raw string, a name, which may be a raw identifier, or a mark. And one
# escape of a string as rustc reads it: a character by its letter, by two hexadecimal digits below 0x80 or by its
# code point, and a line's end with the ASCII blank behind it, which stands for nothing. Its last group is a
# carriage return outside an escape, which rustc refuses in a string: the reader has made a line feed of each
# that a line feed follows.
CFG_TOKEN = re.compile(rf'"(?:[^"\\]|\\.)*"|r(#*)".*?"\1|(?:r#)?{NAME_CHARACTER}+|\S', re.S)
CFG_ESCAPE = re.compile(r"""\\(?:([nrt0\\'"])|x([0-7][0-9A-Fa-f])|u\{([0-9A-Fa-f][0-9A-Fa-f_]*)\}|\n[ \t\r\n]*|(.))|(\r)""",
                        re.S)
# The words that rustc 1.99.0 refuses as the name of an option in edition 2024, the workspace's: its keywords and
# reserved words, without `true` and `false`, which are constants. And the words that no raw identifier names.
CFG_KEYWORDS = frozenset(
    "Self abstract as async await become box break const continue crate do dyn else enum extern final fn for gen if "
    "impl in let loop macro match mod move mut override priv pub ref return self static struct super trait try type "
    "typeof unsafe unsized use virtual where while yield _".split())
NEVER_RAW = frozenset(("Self", "crate", "self", "super", "_"))
# The key-value options of which a build holds one value, so that two values of one hold in no build: a target
# gives one of each but `panic`, and a build one panic strategy.
SINGLE_VALUED = ("panic", "target_abi", "target_arch", "target_endian", "target_env", "target_os",
                 "target_pointer_width", "target_vendor")
# The most options and key-value pairs that `cfg_met` weighs together.
CFG_ATOMS = 16
# The deepest nesting of parentheses that `cfg_formula` reads in a predicate. rustc reads thousands, and the
# recursion of this reader ends the program near a thousand, so a deeper predicate is refused by its text.
CFG_DEPTH = 64


class Unparsed(ValueError):
    """A cfg predicate that rustc refuses, so that no build compiles the file that holds it."""


def cfg_predicates(code, masked, brackets):
    """Return the predicate of each `cfg` attribute among the attributes whose brackets span `brackets`, offsets
    of `code` and of its masked code: the code between the parentheses of the attribute, as written. The
    attribute is found in masked code, so the words of a `cfg` in a string of another attribute are none, and a
    parenthesis in a value ends no predicate. A `cfg` that holds no predicate between parentheses gives the
    empty text, which no parser reads. The words of a `cfg` inside a `cfg_attr` are an attribute only where its
    condition holds, which is not weighed, so they give none."""
    predicates = []
    for start, end in brackets:
        if CFG_NAMED.match(masked, start, end):
            whole = CFG_WHOLE.fullmatch(masked, start, end)
            predicates.append(code[whole.start(1):whole.end(1)] if whole else "")
    return predicates


def item_conditions(code, masked, match):
    """Return the predicate of each `cfg` attribute on the attribute lines of the item `match` of masked code."""
    lines = match.start(1)
    return cfg_predicates(code, masked, [(lines + found.start() + 1, lines + found.end())
                                         for found in re.finditer(ATTRIBUTE, masked[lines:match.end(1)])])


def cfg_value(token):
    """Return the value of the string token `token` of a predicate, as rustc reads it: the text of a raw string,
    and of a string its text with each escape taken for the character it names, so two spellings of one value
    are one. ValueError for a token that is no string, for an escape that rustc refuses, and for a carriage
    return that stands alone in the token, outside the blank behind a backslash at a line's end. A carriage
    return that a line feed follows is that line feed, as in the text `crate_source` gives."""
    token = token.replace("\r\n", "\n")
    if raw := re.fullmatch(r'r(#*)"(.*)"\1', token, re.S):
        if "\r" in raw[2]:
            raise ValueError
        return raw[2]
    if len(token) < 2 or token[0] != '"':
        raise ValueError

    def character(escape):
        letter, pair, point, other, bare = escape.groups()
        if other or bare or point and (len(digits := point.replace("_", "")) > 6 or 0xd7ff < int(digits, 16) < 0xe000):
            raise ValueError
        if letter:
            return {"n": "\n", "r": "\r", "t": "\t", "0": "\0"}.get(letter, letter)
        return chr(int(pair or digits, 16)) if pair or point else ""

    return CFG_ESCAPE.sub(character, token[1:-1])


def cfg_formula(predicate):
    """Return the cfg predicate `predicate` as a formula: `("all", formulas)`, `("any", formulas)`,
    `("not", formula)`, or `("is", name, value)` for an option, whose value is None, and for a key-value pair,
    whose value is as `cfg_value` gives it. `true` is the `all` of no formula and `false` the `any` of none. A
    name is an identifier as `name_of` and `word_of` give it, so a raw identifier names the option of its word,
    and `r#true` an option and no constant. A word of `CFG_KEYWORDS` names none, and neither does the raw
    identifier of a word of `NEVER_RAW`. A comma may end the list of an `all`, an `any` and a `not` and the
    predicate itself, as rustc reads them. Unparsed for a predicate that does not parse, which rustc refuses,
    and ValueError for one that nests its parentheses deeper than `CFG_DEPTH`, which this reader does not
    follow."""
    tokens = [found[0] for found in CFG_TOKEN.finditer(predicate)]
    if max(itertools.accumulate((token == "(") - (token == ")") for token in tokens), default=0) > CFG_DEPTH:
        raise ValueError(f"cfg({' '.join(predicate.split())}) nests deeper than {CFG_DEPTH} parentheses")

    def parse(at):
        name = tokens[at]
        if name in ("all", "any", "not") and tokens[at + 1:at + 2] == ["("]:
            parts, at = [], at + 2
            while tokens[at] != ")":
                part, at = parse(at)
                parts.append(part)
                if tokens[at] not in (",", ")"):
                    raise ValueError
                at += tokens[at] == ","
            if name == "not" and len(parts) != 1:
                raise ValueError
            return ((name, parts[0]) if name == "not" else (name, tuple(parts))), at + 1
        if name in ("true", "false"):
            return ("all" if name == "true" else "any", ()), at + 1
        word = word_of(name_of(name))
        if not word.isidentifier() or word in (NEVER_RAW if name.startswith("r#") else CFG_KEYWORDS):
            raise ValueError
        if tokens[at + 1:at + 2] == ["="]:
            return ("is", word, cfg_value(tokens[at + 2])), at + 3
        return ("is", word, None), at + 1

    try:
        formula, at = parse(0)
        if tokens[at:] not in ([], [","]):
            raise ValueError
    except (IndexError, ValueError):
        raise Unparsed(f"cfg({' '.join(predicate.split())}) does not parse") from None
    return formula


def cfg_truth(formula, held):
    """Whether the formula of `cfg_formula` holds in a build in which `held` says whether each option and each
    key-value pair, given as `(name, value)`, holds. Each part of an `all` and of an `any` is asked for, so a
    `held` that refuses a name refuses it wherever it stands."""
    if formula[0] == "is":
        return held(formula[1:])
    if formula[0] == "not":
        return not cfg_truth(formula[1], held)
    return (all if formula[0] == "all" else any)([cfg_truth(part, held) for part in formula[1]])


def cfg_met(predicates, given=()):
    """Whether some build that holds each option and key-value pair of `given`, as `(name, value)`, meets every
    cfg predicate of `predicates` together: some choice of the other options and pairs they name makes each
    hold, with one value at most of a key of `SINGLE_VALUED`. The choice is free otherwise: a feature that no
    manifest declares, or a pair that no target holds, counts as one a build may set. ValueError for a predicate
    that does not parse and for more than `CFG_ATOMS` names to choose."""
    formulas = [cfg_formula(predicate) for predicate in predicates]

    def names(formula):
        if formula[0] == "is":
            yield formula[1:]
        else:
            for part in ((formula[1],) if formula[0] == "not" else formula[1]):
                yield from names(part)

    named = dict.fromkeys(atom for formula in formulas for atom in names(formula))
    atoms = [atom for atom in named if atom not in given]
    if len(atoms) > CFG_ATOMS:
        raise ValueError(f"{len(atoms)} options and key-value pairs stand in the conditions, more than {CFG_ATOMS}")
    for choice in itertools.product((False, True), repeat=len(atoms)):
        held = {**dict.fromkeys(given, True), **dict(zip(atoms, choice))}
        if all(sum(held[atom] for atom in held if atom[0] == key and atom[1] is not None) <= 1
               for key in SINGLE_VALUED) and all(cfg_truth(formula, held.__getitem__) for formula in formulas):
            return True
    return False


def direct_matches(masked, scope, kind, name, unbuilt=False):
    """Yield the header match of each `kind` item `name`, `fn` or `mod`, that the scope `(start, end)` of masked
    code declares directly: inside the scope and outside every inline `mod` block nested in it. A `mod` item is
    direct only outside every brace block nested in the scope: a module that a fn body, a `macro_rules!` arm or
    any other block holds is one that no path from the crate's root names, and so is a `mod` item that a macro
    call passes through, which this reader does not expand. A fn inside a block that is no module stays direct,
    since a macro call that wraps a test, as `proptest!` does, gives cargo a test of that name. An item under
    `#[cfg(any())]` or `#[cfg(false)]` is compiled by no build, so cargo lists no test under it and it is skipped,
    and so is every item of a scope that `unbuilt_scope` holds. With `unbuilt`, the items under such an
    attribute are yielded in place of the others, for a reader of their other attributes."""
    start, end = scope
    if unbuilt_scope(masked, scope):
        return
    blocks = inline_modules(masked) if kind == "fn" else brace_blocks(masked)
    for match in item_index(masked).get((kind, name_of(name)), ()):
        at = match.start()
        if start <= at < end and bool(UNBUILT.search(match[1])) == unbuilt \
                and not any(start <= opened < at < closed and (opened, closed) != scope for opened, closed in blocks):
            yield match


INCLUDE = r'^[ \t]*(?:(?:::)?(?:core|std)::)?include!\(\s*(?=")'
# Over masked code: what stands between an attribute and the call it is an attribute of, blank and the call's
# other attributes.
ATTRIBUTES_BELOW = re.compile(rf"\s*(?:{ATTRIBUTE}\s*)*")
# Over masked code, the word `path` and its `=` ahead of a string: a string's first character, its quote or the `r`
# of a raw string, stays in masked code.
PATH_VALUE = re.compile(r'\bpath\s*=\s*(?=r|")')
PLAIN_VALUE = re.compile(r"#\[\s*path\s*=\s*")


@cache
def include_sites(masked):
    """Return the span of each `include!(` of masked code that stands at a line's start, up to the quote of its
    file's name."""
    return tuple(found.span() for found in re.compile(INCLUDE, re.M).finditer(masked)) if "include!" in masked else ()


def file_scope(path, under, owner):
    """Return the state of the walk at the top of the file `path`, read under `under`: the file, its code, its
    masked code, the scope `(start, end)` of the walk in it, the directory in which a `mod` item without a `path`
    value has its file, the directory that a `path` value is relative to, and the file's string values by offset.
    An `owner`, a crate root, a `mod.rs` or a file that a `path` value names, has its modules' files beside it;
    any other file has them in the directory of its stem."""
    file, _, code, masked, strings = crate_source(path, under)
    return file, code, masked, (0, len(masked)), file.parent if owner else file.parent / file.stem, file.parent, strings


def included(state, under, depth=0):
    """Yield the state of the walk in each file that the scope of `state` includes textually with `include!`,
    outside every inline `mod` block nested in the scope, and in each file such a file includes in turn, four
    deep at most. An included file's items are items of the scope that includes it, and the file owns its
    directory, as rustc reads it: an item without a `path` value has its file there, a block its directory
    there, and a `path` value is relative to it, whatever the directory of the scope that includes. A scope
    that `unbuilt_scope` holds includes nothing, and neither does a call with `#[cfg(any())]` or
    `#[cfg(false)]` among the attributes above it, which rustc takes out of every build as it takes an item. A
    file that cannot be read adds nothing, and the items beside the call stay those of their scope: rustc
    refuses a build that compiles an `include!` of a file that is absent, no UTF-8 or cut inside a block
    comment, so a tree that builds holds such a call behind a condition. A file over the byte bound or outside
    `under` is passed over the same way, and a name that only it declares is then the name of no module."""
    file, code, masked, scope = state[:4]
    if unbuilt_scope(masked, scope):
        return
    modules = inline_modules(masked)
    for start, end in include_sites(masked):
        if not scope[0] <= start < scope[1] or any(scope[0] <= opened < start < closed for opened, closed in modules):
            continue
        if any(ATTRIBUTES_BELOW.fullmatch(masked, gate.end(), start) for gate in UNBUILT.finditer(masked, 0, start)):
            continue
        named = re.compile(r'"([^"]+)"\s*\)\s*;').match(code, end)
        if named and depth < 4:
            try:
                other, _, other_code, other_masked, strings = crate_source(file.parent / named[1], under)
            except Unreadable:
                continue
            inner = (other, other_code, other_masked, (0, len(other_masked)), other.parent, other.parent, strings)
            yield inner
            yield from included(inner, under, depth + 1)


def declarations(state, name, under, unbuilt=False):
    """Yield the state of the walk at each `mod` item `name` that the scope of `state` declares directly, and then
    at each that a file it textually includes with `include!` declares, beside that item's match. With
    `unbuilt`, the items under `#[cfg(any())]` or `#[cfg(false)]` in place of the others."""
    for held in (state, *included(state, under)):
        for match in direct_matches(held[2], held[3], "mod", name, unbuilt):
            if match[5]:
                yield held, match


def unparsed_conditions(state, name, under):
    """Return each predicate that `cfg_formula` does not parse among the `cfg` attributes of the `mod` items
    `name` that the scope of `state` declares under `#[cfg(any())]` or `#[cfg(false)]`. The walk refuses an ID
    where a predicate on its way fails its own reader, wherever the attribute stands, so each way through the
    scope takes such a predicate as a condition. rustc refuses the file for a fault of its lexer anywhere, as a
    delimiter that does not match, and for a malformed predicate that it evaluates. It evaluates an item's `cfg`
    attributes in source order and reads none behind the first that is false, so behind such an attribute the
    refusal of a predicate with matched delimiters, as `not(a, b)`, is the walk's own rule, stricter than the
    compiler."""
    torn = []
    for held, match in declarations(state, name, under, True):
        for predicate in item_conditions(held[1], held[2], match):
            try:
                cfg_formula(predicate)
            except Unparsed:
                torn.append(predicate)
            except ValueError:
                pass
    return torn


def module_names(state, under):
    """Return the name of each `mod` item that the scope of `state` declares directly, itself or through a file it
    includes with `include!`, in the order of their first items."""
    names = {}
    for held in (state, *included(state, under)):
        for (kind, name), matches in item_index(held[2]).items():
            if kind == "mod" and any(match[5] for match in direct_matches(held[2], held[3], "mod", name)):
                names.setdefault(name)
    return list(names)


def path_values(state, match):
    """Return the values of the `path` attributes above the `mod` item `match` of the walk's `state`, and whether
    one of them is plain: `#[path = "file"]` itself, where a value inside `cfg_attr` holds only in the builds that
    meet its condition. A value is the text between the quotes of a string or a raw string, escapes as written;
    one that a macro builds is not read."""
    masked, strings = state[2], state[6]
    values, plain = [], False
    for attribute in re.finditer(ATTRIBUTE, masked[match.start(1):match.end(1)]):
        start, end = match.start(1) + attribute.start(), match.start(1) + attribute.end()
        for found in PATH_VALUE.finditer(masked, start, end):
            if found.end() in strings:
                values.append(strings[found.end()])
                opened = PLAIN_VALUE.match(masked, start)
                plain = plain or bool(opened and opened.end() == found.end())
    return values, plain


def module_steps(state, name, under):
    """Yield one step for each `mod` item `name` that the scope of `state` declares directly, itself or through a
    file it includes with `include!`, in source order: where the item leads in each build that compiles it.

    An inline block gives `("block", places, conditions)`, each place the state of the walk in the block beside
    whether a `path` value of the block names its directory. An item that ends in `;` gives
    `("file", places, conditions)`, each place a path at which rustc looks for the module's file, whether that
    file owns its directory, and whether a `path` value of the item names it. The conditions are the predicate
    of each `cfg` attribute on the item's attribute lines, as `cfg_predicates` gives them. A `path` value on an
    item outside every inline block is relative to its
    file's directory, and inside one to the directory that the blocks name; a value on a block names the
    directory of the block's items. The default place of an item is `<name>.rs` or `<name>/mod.rs` in the
    scope's directory, and of a block the directory of its name there, the name as `word_of` gives it, so a raw
    identifier's file has the stem of its word. An item or a block has its default place
    where it has no `path` value and where each of its values stands inside a `cfg_attr`, beside the places of
    those values, since a build that meets no condition takes it."""
    word = word_of(name_of(name))
    for held, match in declarations(state, name, under):
        file, code, masked, _, directory, base, strings = held
        values, plain = path_values(held, match)
        if match[5] == "{":
            scope = (match.end(5) - 1, closing(masked, match.end(5) - 1) or len(masked))
            places = [(base / value, True) for value in values] + ([] if plain else [(directory / word, False)])
            yield "block", [((file, code, masked, scope, place, place, strings), named)
                            for place, named in places], item_conditions(code, masked, match)
        else:
            places = [(base / value, True, True) for value in values]
            if not plain:
                places += [(directory / f"{word}.rs", False, False), (directory / word / "mod.rs", True, False)]
            yield "file", places, item_conditions(code, masked, match)


def module_walks(root, names, under, owner=True):
    """Yield the file and the scope `(start, end)` of its masked code that the module path `names` names from the
    file `root`, with the inline modules the walk entered in that file and the conditions on the way, once for
    each way that the `mod` items on the path lead there, the items in source order. The conditions are the
    predicates of the `cfg` attributes, as `cfg_predicates` gives them, among the inner attributes that open each
    scope from the root's on and on the attribute lines of each item passed, and each predicate that
    `unparsed_conditions` gives for a name on the way, which no build meets.

    Each name is a `mod` item the scope before declares directly, itself or through a file it includes with
    `include!`: an inline block, or a file at a place that `module_steps` gives, looked up as rustc looks it up.
    The file of a plain `path` value is read whether or not it exists. The file of a value inside `cfg_attr` is
    read where it exists, and the default place where one of its two files exists and not the other. Each place
    is walked under its own ownership: a file that a value inside `cfg_attr` names and that is the item's
    default place as well is walked once as an owner of its directory and once as none. Every file read lies
    under `under`."""
    def walk(state, names, inline, way):
        opening = [found.span(1) for found in scope_opening(state[2], state[3])]
        way = [*way, *cfg_predicates(state[1], state[2], opening)]
        if not names:
            yield state[0], state[3], tuple(inline), tuple(way)
            return
        way = [*way, *unparsed_conditions(state, names[0], under)]
        for kind, places, conditions in module_steps(state, names[0], under):
            if kind == "block":
                for inner, _ in places:
                    yield from walk(inner, names[1:], [*inline, names[0]], [*way, *conditions])
                continue
            values = [(path, owns) for path, owns, named in places if named]
            default = [(path, owns) for path, owns, named in places if not named]
            if default:
                values = [place for place in values if os.path.lexists(place[0])]
                default = [place for place in default if os.path.lexists(place[0])]
            for path, owns in (*values, *(default if len(default) == 1 else ())):
                yield from walk(file_scope(path, under, owns), names[1:], [], [*way, *conditions])

    yield from walk(file_scope(root, under, owner), list(names), [], [])


def module_walk(root, names, under, owner=True):
    """Return the first result of `module_walks` for the module path `names` from the file `root`; None when a
    module on the path is undeclared or no item's file exists."""
    return next(module_walks(root, names, under, owner), None)


def target_roots(crate_dir):
    """Return the library and binary roots of the crate directory `crate_dir` that exist, in that order."""
    return [path for path in (crate_dir / "src/lib.rs", crate_dir / "src/main.rs") if path.is_file()]


def scope_tests(found, leaf, under, unbuilt=False):
    """Return the conditions of each `#[test]` fn `leaf` that the scope `found` of `module_walks` declares
    directly, read in its masked code: the predicate of each `cfg` attribute on its attribute lines. With
    `unbuilt`, those of each such fn under `#[cfg(any())]` or `#[cfg(false)]`, which no build compiles."""
    _, _, code, masked, _ = crate_source(found[0], under)
    return [item_conditions(code, masked, match) for match in direct_matches(masked, found[1], "fn", leaf, unbuilt)
            if re.search(r"^[ \t]*#\[test\][ \t]*$", match[1], re.M)]


INTAKE = ROOT / "verification/intake"
INTAKE_KINDS = ("escape", "incident", "contract-change", "disagreement")
ESCAPE_CLASSES = ("safety bug", "correctness bug")
AGREED_PLACES = ("obligation", "rule", "spec", "documentation", "model", "pull-request")
CAUSE_EVIDENCE = {
    "workload": ("steps", "sweep"), "environment": ("gap", "standing_check"),
    "ordering": ("constraint", "sweep"), "property": ("unjudged", "sweep"),
}
CATCH_FIELDS = ("history", "rule", "tally")
FIX_STATES = ("merged", "not-delivered")
ACTION_PLACES = ("obligation", "rule", "model")
MODEL_SUFFIXES = {"tla": ".tla", "quint": ".qnt"}
MODEL_JOBS = {"tla": "tlc", "quint": "quint"}
WORLD_TESTS = ROOT / "crates/kestrike/src/net/world_tests"
TEST_ID = re.compile(r"[A-Za-z_]\w{0,199}(?:::[A-Za-z_]\w{0,199})*")
DIGEST = re.compile(r"(?<![0-9A-Za-z])[0-9a-f]{64}(?![0-9A-Za-z])")
RUN_RANGE = re.compile(r"([0-9]{1,18})\.\.([0-9]{1,18})")
NAME = re.compile(r"[A-Za-z_]\w*")


def nonblank(value):
    return isinstance(value, str) and value.strip() != ""


def repo_relative(path):
    """Whether `path` is a nonblank path relative to the checkout without a `..` step."""
    return nonblank(path) and not Path(path).is_absolute() and ".." not in Path(path).parts


def repo_file(path, roots=None):
    """Return the regular file that the relative path `path` names in the checkout, under one of `roots` when
    given, resolved through any link; None for a path `repo_relative` refuses, a path whose resolved file lies
    outside the checkout or that root, or a path that names no regular file."""
    parts = Path(path).parts if repo_relative(path) else ()
    if not parts or (roots and parts[0] not in roots):
        return None
    try:
        base = ROOT.resolve(strict=True)
        file = (ROOT / path).resolve(strict=True)
        inside = file.is_relative_to(base / parts[0] if roots else base)
        return file if inside and file.is_file() else None
    except (OSError, ValueError, RuntimeError):
        return None


def array_bodies(masked, pattern):
    """Return the `(start, end)` span of the bracketed body of each array whose declaration `pattern` matches in
    masked code, by the name its group 1 captures."""
    bodies = {}
    for match in re.finditer(pattern, masked):
        depth = 0
        for index in range(match.end() - 1, len(masked)):
            depth += {"[": 1, "]": -1}.get(masked[index], 0)
            if depth == 0:
                bodies[match[1]] = (match.end(), index)
                break
    return bodies


def fn_body(masked, name):
    """Return the masked text of the body of the fn `name`, or the empty string when the code defines none."""
    header = re.search(rf"^[ \t]*{VISIBILITY}fn {re.escape(name)}\b[^{{;]*\{{", masked, re.M)
    end = closing(masked, header.end() - 1) if header else None
    return masked[header.end():end] if header and end else ""


@cache
def rule_texts():
    """Return the rule texts: the string literals of each `&[&str]` array of the narrator's `rules.rs` that its
    `scoped` catalog names, outside comments."""
    _, _, _, masked, strings = crate_source(WORLD_TESTS / "narrate/rules.rs", WORLD_TESTS)
    arrays = array_bodies(masked, r"\bconst (\w+): &\[&str\] = &\[")
    listed = set(re.findall(r"\b[A-Z][A-Z0-9_]*\b", fn_body(masked, "scoped"))) & set(arrays)
    return frozenset(value for at, value in strings.items()
                     if any(arrays[name][0] <= at < arrays[name][1] for name in listed))


# Over masked code, which holds no word of a comment or a literal: the header of a fn whose first parameter is a
# history's name, with the fn's name as group 1 and the parenthesis that opens its parameter list behind that
# name, and the return type of a constructor behind the parenthesis that closes the list.
CONSTRUCTOR = re.compile(r"\bfn ((?:r#)?\w+)\(\s*name: &'static str")
RETURNS_HISTORY = re.compile(r"\s*->\s*History\b")


@cache
def history_names():
    """Return the quoted history names, so a history resolves by its name without a build: the string literal each
    constructor call passes first inside a `[History; N]` array that `every` or `scenarios` of `histories.rs`
    chains, read from the file its module path declares. A constructor is a fn of `histories.rs` or of a chained
    file whose first parameter is `name: &'static str` and that returns a `History`. Its parameter list runs to
    the parenthesis that closes it, so the parentheses of a tuple parameter or of a fn pointer's type stand
    inside it, and `History` is what follows that parenthesis and the arrow. Text inside comments and literals
    is skipped, so the words of a header in a string are none, and a chained source that cannot be read is a
    crash. A name is read with its `r#` where it is a raw identifier, in the header and in a call, and a name
    with and without it is one name, as rustc takes it."""
    root = WORLD_TESTS / "histories.rs"
    masked = crate_source(root, WORLD_TESTS)[3]
    chained = {}
    for path, name in re.findall(r"\b((?:\w+::)*)([A-Z][A-Z0-9_]*)\s*\.iter\(\)",
                                 fn_body(masked, "every") + fn_body(masked, "scenarios")):
        found = module_walk(root, [part for part in path.split("::") if part], WORLD_TESTS, owner=False)
        if found is None:
            raise Crash(f"histories.rs chains {path}{name}, whose module it does not declare")
        chained.setdefault(found[0], set()).add(name)
    sources = {file: crate_source(file, WORLD_TESTS) for file in [root.resolve(), *chained]}
    constructors = set()
    for _, _, _, masked, _ in sources.values():
        for header in CONSTRUCTOR.finditer(masked):
            closed = closing(masked, header.end(1), PARENTHESIS)
            if closed and RETURNS_HISTORY.match(masked, closed):
                constructors.add(word_of(header[1]))
    if not constructors:
        return frozenset()
    call = re.compile(rf"\b(?:r#)?(?:{'|'.join(sorted(constructors))})\(\s*(?=\")")
    names = set()
    for file, arrays in chained.items():
        _, _, _, masked, strings = sources[file]
        bodies = array_bodies(masked, r"\bconst (\w+): \[History; \d+\] = \[")
        for name in arrays:
            if name not in bodies:
                raise Crash(f"histories.rs chains {name}, which {file.name} declares as no [History; N] array")
            start, end = bodies[name]
            names.update(strings[match.end()] for match in call.finditer(masked, start, end))
    return frozenset(names)


@cache
def model_runner(root):
    """Return the runner `root/check.py` of the models under `root`, `tla` or `quint`, as the judge of its lane loads
    it, once; a runner that cannot load is a crash."""
    job = MODEL_JOBS[root]
    try:
        return load_tlc_runner(RuntimeError) if job == "tlc" else load_script(f"judge_{job}", CHECKER_JUDGES[job]).runner()
    except Crash:
        raise
    except (Exception, SystemExit) as error:
        raise Crash(f"{root}/check.py cannot be loaded: {error}") from error


QUINT_LEXEME = re.compile(r'"(?:\\.|[^"\\])*"|//[^\n]*|/\*.*?(?:\*/|\Z)', re.S)
QUINT_DEFINITION = r"^ {2}(?:pure )?(?:val|temporal) (\w+)\b"
# A definition's body runs to the next line that opens at an indent of two spaces or less with a character other
# than a closing brace, or to a closing brace at column 0, which ends the module.
QUINT_BODY = re.compile(r"^ {2}(?:pure )?(?:val|temporal) (\w+)(?:\s*:[^=\n]*)? = (.*?)(?=^(?:\}| ?[^\s}]| {2}[^\s}])|\Z)",
                        re.M | re.S)


def quint_code(source):
    """Return Quint `source` with each `//` and `/* */` comment blanked to spaces, newlines kept; a comment marker
    inside a string literal stays."""
    return QUINT_LEXEME.sub(lambda token: token[0] if token[0][0] == '"' else re.sub(r"[^\n]", " ", token[0]), source)


def top_level(text, separator):
    """Return the pieces of `text` between each `separator` outside parentheses, brackets and braces, stripped."""
    pieces, depth, start, at = [], 0, 0, 0
    while at < len(text):
        depth += {"(": 1, "[": 1, "{": 1, ")": -1, "]": -1, "}": -1}.get(text[at], 0)
        if depth == 0 and text.startswith(separator, at):
            pieces.append(text[start:at].strip())
            start = at = at + len(separator)
            continue
        at += 1
    return [*pieces, text[start:].strip()]


def outside(text):
    """Return `text` without what its parentheses, brackets and braces enclose."""
    kept, depth = [], 0
    for char in text:
        depth += {"(": 1, "[": 1, "{": 1}.get(char, 0)
        if depth == 0:
            kept.append(char)
        depth -= {")": 1, "]": 1, "}": 1}.get(char, 0)
    return "".join(kept)


def quint_conjuncts(body):
    """Return the bare-name operands of a definition body that is a conjunction: a chain `a and b and ...`, whose
    top level holds no other connective, conditional or binding, or a block `and { a, b, ... }`. Qualified,
    parenthesized and other operands are skipped."""
    block = re.fullmatch(r"and \{(.*)\}", body)
    if block:
        pieces = top_level(block[1], ",")
    else:
        pieces = top_level(body, " and ")
        if any(re.search(r"\b(?:or|implies|iff|xor|if|else|match|val|def|nondet|pure|all|any)\b", outside(piece))
               for piece in pieces):
            return []
    return [piece for piece in pieces if NAME.fullmatch(piece)]


def quint_reached(scope, extra, name):
    """Return the names `name` reaches through the conjunctions of the definitions of `extra`, a case's added
    definitions, and `scope`, the model text the case checks, each comment-blanked."""
    bodies = {}
    for text in (scope, extra):
        bodies.update((match[1], " ".join(match[2].split())) for match in QUINT_BODY.finditer(text))
    found, pending = set(), [name]
    while pending:
        name = pending.pop()
        if name not in found:
            found.add(name)
            pending += quint_conjuncts(bodies.get(name, ""))
    return found


def unmutated(runner, case, source):
    """Whether the Quint case runs on committed text: it applies no mutation, and every model copy its inputs hold
    equals the committed file of that name."""
    if case.mutations:
        return False
    copies = runner.inputs(case, source)
    return all(text == bounded_text(source / name, source)[0] for name, text in copies.items() if (source / name).is_file())


def quint_properties(file, text):
    """Return the properties the Quint runner checks in a passing `tlc` or `simulate` case on committed text, each a
    definition of the model `file`: the case's invariant or temporal property and the conjuncts it reaches. A case of
    family F checks `F.qnt`, and a `join` case its projection's module of `joins.qnt`."""
    runner, source, code = model_runner("quint"), file.parent, quint_code(text)
    found = set()
    for case in runner.cases():
        if case.command not in ("tlc", "simulate") or case.expected != "ok" or not (
                case.family == file.stem or (case.family == "join" and file.name == "joins.qnt")):
            continue
        if not unmutated(runner, case, source):
            continue
        scope = runner.join_checks.module_text(code, runner.join_checks.projection(case)[1]["module"]) \
            if case.family == "join" else code
        defined = set(re.findall(QUINT_DEFINITION, scope, re.M))
        found |= quint_reached(scope, quint_code(case.extra), case.invariant or case.temporal) & defined
    return found


def tla_properties(file, text):
    """Return the properties the TLC runner checks in a completing case on committed text whose target or root
    module is the model `file`, each a definition of `file` as the runner reads them: the invariants and
    properties of the case's configuration, with the conjuncts of the file's `Safety` when the case checks it, less
    every name a `<-` of that configuration rebinds."""
    runner, source = model_runner("tla"), file.parent
    defined = runner.definitions(text)
    found, conjuncts = set(), None
    for case in runner.cases():
        if case.mutation or not runner.completes(case) or file.name not in (case.target, f"{case.module}.tla"):
            continue
        bounded_text(source / case.base, source)
        config = runner.configuration(case, source)
        checked = runner.checked(config)
        rebound = {operands[at - 1] for keyword, operands in runner.statements(config)
                   if keyword in ("CONSTANT", "CONSTANTS") for at, word in enumerate(operands) if word == "<-" and at}
        names = {*checked["invariants"], *checked["properties"]} - rebound
        if "Safety" in names and "Safety" in defined:
            if conjuncts is None:
                conjuncts = set(runner.safety(text) or ())
            names |= conjuncts - rebound
        found |= names
    return {name for name in found if name in defined}


@cache
def model_properties(model):
    """Return the properties the runner checks for the model file `model`, a path `<root>/<file>` of a `.tla` file
    of `tla/` or a `.qnt` file of `quint/`, in a case that passes on the committed text; None when `model` names no
    such file. A definition a case adds, a reachability witness a case expects to be violated, a property only a
    mutated or reduced copy is checked against, and a definition no passing case checks are no properties. A cited
    file that cannot be read as UTF-8 text raises Unreadable; a runner that cannot list its cases is a crash."""
    parts = Path(model).parts if repo_relative(model) else ()
    if len(parts) != 2 or parts[0] not in MODEL_SUFFIXES or Path(parts[1]).suffix != MODEL_SUFFIXES[parts[0]]:
        return None
    root = ROOT / parts[0]
    if repo_file(model, (parts[0],)) is None:
        return None
    text, file = bounded_text(root / parts[1], root)
    if file.parent != root.resolve():
        return None
    try:
        return frozenset((tla_properties if parts[0] == "tla" else quint_properties)(file, text))
    except Crash:
        raise
    except (Exception, SystemExit) as error:
        raise Crash(f"{parts[0]}/check.py cannot list the properties of {file.name}: {error}") from error


def model_gap(model, name):
    """Return why `name` is no property the runner checks for the model file `model`, or None when it is one."""
    if not isinstance(model, str):
        return f"model {model!r} is no file under tla/ or quint/ that its runner reads: a .tla file of tla/ or a .qnt file of quint/"
    try:
        properties = model_properties(model)
    except Unreadable as error:
        return f"model {model!r} cannot be read: {error}"
    if properties is None:
        return f"model {model!r} is no file under tla/ or quint/ that its runner reads: a .tla file of tla/ or a .qnt file of quint/"
    return None if name in properties else f"{name!r} is no invariant of the model {model!r}"


def regression_target(path):
    """Return the file, crate directory and target roots of the regression file `path`, a Rust file of a workspace
    package: a directory `crates/<crate>` that holds its `Cargo.toml`, which the root manifest's `crates/*` member
    glob makes a package. A `crates/<crate>/src` file's roots are the crate's library and binary roots, and a
    `crates/<crate>/tests` file's is the root of its integration test: the file itself directly under `tests/`, and
    for a file under `tests/<name>/` the root `tests/<name>/main.rs` or `tests/<name>.rs`, whichever exists; None
    for any other path."""
    file = repo_file(path)
    parts = Path(path).parts if file else ()
    if file is None or len(parts) < 4 or parts[0] != "crates" or parts[2] not in ("src", "tests") or file.suffix != ".rs" \
            or repo_file(f"crates/{parts[1]}/Cargo.toml") is None:
        return None
    crate_dir = ROOT / "crates" / parts[1]
    if parts[2] == "src":
        return file, crate_dir, target_roots(crate_dir)
    tests = crate_dir / "tests"
    roots = [tests / parts[3]] if len(parts) == 4 else [tests / parts[3] / "main.rs", tests / f"{parts[3]}.rs"]
    roots = [root for root in roots if root.is_file()]
    return (file, crate_dir, roots) if roots else None


def regression_gap(target, test):
    """Return why the test ID `test` names no `#[test]` fn of the regression file of `target`, a value of
    `regression_target`: an ID that is no path of names, a module path that no root of the target declares or none
    of whose declarations leads to the file, no `#[test]` fn under that module path, a test that stands under
    conditions no build meets together, or a source on the way that cannot be read; None when it names one. The
    conditions of a test are the `cfg` attributes on one way to it: those that open each scope from the root's
    on, those of each `mod` item passed and its own, as `cfg_met` weighs them beside the option `test`, which
    every build that compiles a `#[test]` fn holds. The ways are those of each root of the target, since cargo
    builds each with its harness and prints the ID for the root that leads to the test. A predicate that does
    not parse on a way to a declaration of the test refuses the ID beside a declaration that a build meets,
    also where it stands on a declaration under `#[cfg(any())]` or `#[cfg(false)]`, which gives no way to the
    test: the walk refuses an ID where a predicate on its way fails its own reader, wherever the attribute
    stands. rustc refuses the file for a fault of its lexer anywhere and for a malformed predicate that it
    evaluates; behind a `cfg` that is false it reads no predicate, so there the refusal is the walk's own rule,
    as `unparsed_conditions` states it. A way that `cfg_met` cannot weigh for its bound refuses the ID only
    where no build meets another."""
    if not (isinstance(test, str) and TEST_ID.fullmatch(test)):
        return f"fix.regression test {test!r} is no test ID"
    file, crate_dir, roots = target
    names, leaf = test.split("::")[:-1], test.rsplit("::", 1)[-1]
    try:
        met, unmet, torn = False, None, None
        for walked in (walked for root in roots for walked in module_walks(root, names, crate_dir)):
            for predicate in (predicate for own in scope_tests(walked, leaf, crate_dir, True) for predicate in own) \
                    if walked[0] == file else ():
                try:
                    cfg_formula(predicate)
                except Unparsed as error:
                    torn = torn or f"stands under conditions that cannot be weighed: {error}"
                except ValueError:
                    pass
            for own in scope_tests(walked, leaf, crate_dir) if walked[0] == file else ():
                conditions = [*walked[3], *own]
                try:
                    if cfg_met(conditions, (("test", None),)):
                        met = True
                    else:
                        unmet = unmet or "stands under conditions that no build meets together: " \
                            + ", ".join(f"cfg({' '.join(predicate.split())})" for predicate in conditions)
                except Unparsed as error:
                    torn = torn or f"stands under conditions that cannot be weighed: {error}"
                except ValueError as error:
                    unmet = unmet or f"stands under conditions that cannot be weighed: {error}"
        if torn or unmet and not met:
            return f"fix.regression test {test!r} {torn or unmet}"
        if met:
            return None
        return f"fix.regression {str(file.relative_to(ROOT.resolve()))!r} declares no #[test] fn {test!r}"
    except Unreadable as error:
        return f"fix.regression test {test!r} cannot be resolved: {error}"


def place_gap(place, reference, records, model=None):
    """Return why `reference`, a string, is absent from `place`: a record id of the catalog for `obligation`, a
    rule text for `rule`, or a property the runner checks for the model file `model` for `model`; None when it is
    present or the place keeps no index."""
    if place == "obligation" and reference not in records:
        return f"{reference!r} is no record id of verification/obligations.json"
    if place == "rule" and reference not in rule_texts():
        return f"{reference!r} is no rule text of narrate/rules.rs"
    if place == "model":
        return model_gap(model, reference)
    return None


def covered_ids(exclusion):
    """Return the `covers` list of an exclusion file, or an empty list when it holds none."""
    covers = exclusion.get("covers")
    return covers if isinstance(covers, list) else []


def repeats(values):
    """Return the string values that occur more than once in `values`, sorted."""
    counted = collections.Counter(value for value in values if isinstance(value, str))
    return sorted(value for value, count in counted.items() if count > 1)


def fix_gaps(fix):
    """Return why an escape's `fix` is refused: no object or a state outside `FIX_STATES`, a merged fix with no pull
    request number, or a `regression` that is no object, whose path `regression_target` refuses, whose `tests` is
    no nonempty list or repeats an ID, or with a test ID `regression_gap` refuses."""
    if not isinstance(fix, dict) or fix.get("state") not in FIX_STATES:
        return [f"fix needs a state among {', '.join(FIX_STATES)}"]
    gaps = []
    if fix["state"] == "merged" and not positive(fix.get("pull_request")):
        gaps.append("a merged fix names its pull request by number")
    if "regression" not in fix:
        return gaps
    regression = fix["regression"] if isinstance(fix["regression"], dict) else {}
    tests = regression.get("tests")
    if not isinstance(tests, list) or not tests:
        return [*gaps, "fix.regression needs a path and its tests"]
    target = regression_target(regression.get("path"))
    if target is None:
        return [*gaps, f"fix.regression {regression.get('path')!r} is no Rust source of a crate's src or tests"]
    gaps += [f"fix.regression lists the test {test!r} more than once" for test in repeats(tests)]
    return gaps + list(dict.fromkeys(gap for test in tests if (gap := regression_gap(target, test))))


def property_gaps(agreed, records):
    """Return why an escape's `property` is refused: no object with nonblank `text` and `pointer`, a place outside
    `AGREED_PLACES`, or a reference `place_gap` finds absent from its place: the pointer for `obligation` and
    `model` (with the property's `model` file), the text for `rule`."""
    if not isinstance(agreed, dict) or agreed.get("place") not in AGREED_PLACES or not (
            nonblank(agreed.get("text")) and nonblank(agreed.get("pointer"))):
        return [f"property needs its text, a pointer and a place among {', '.join(AGREED_PLACES)}"]
    if agreed["place"] == "rule":
        gap = place_gap("rule", agreed["text"], records)
    else:
        gap = place_gap(agreed["place"], agreed["pointer"], records, agreed.get("model"))
    return [f"property {gap}"] if gap else []


def cause_gaps(row):
    """Return why an escape's `cause` is refused: a word outside `CAUSE_EVIDENCE`, an evidence key of its cause
    that `evidence` lacks or holds blank, `evidence` that is no object lacking them all, or a `sweep` that names
    no archive digest: a run of 64 lowercase hexadecimal characters."""
    cause = row["cause"]
    if not isinstance(cause, str) or cause not in CAUSE_EVIDENCE:
        return [f"cause {cause!r} is none of {', '.join(CAUSE_EVIDENCE)}"]
    evidence = row.get("evidence") if isinstance(row.get("evidence"), dict) else {}
    gaps = [f"cause {cause} lacks evidence key {key}" for key in CAUSE_EVIDENCE[cause] if not nonblank(evidence.get(key))]
    if "sweep" in CAUSE_EVIDENCE[cause] and nonblank(evidence.get("sweep")) and not DIGEST.search(evidence["sweep"]):
        gaps.append("evidence.sweep names no archive digest of 64 hexadecimal characters")
    return gaps


def members(value, name):
    """Yield the value of each member `name` at any depth of the JSON value `value`."""
    pending = [value]
    while pending:
        item = pending.pop()
        if isinstance(item, dict):
            if name in item:
                yield item[name]
            pending.extend(item.values())
        elif isinstance(item, list):
            pending.extend(item)


def tally_gaps(holder, label):
    """Return why the `tally` of `holder`, a catch or one of its further histories named `label`, is refused: no
    object or an empty one, a `build` that is no digest of 64 lowercase hexadecimal characters, or, at any depth,
    no `missed` or one other than the integer 0, or no `runs` or one that records no run: the run a catch cites ran
    and missed no violation. A `runs` records a run as a positive integer or as the text `first..last` of two
    decimal numbers, the last no smaller. A holder without a tally has no gap here."""
    if "tally" not in holder:
        return []
    tally = holder["tally"]
    if not isinstance(tally, dict):
        return [f"{label}.tally is no object"]
    if not tally:
        return [f"{label}.tally is empty"]
    gaps = []
    build = tally.get("build")
    if not (isinstance(build, str) and DIGEST.fullmatch(build)):
        gaps.append(f"{label}.tally lacks its build digest: build holds 64 hexadecimal characters")
    missed, runs = list(members(tally, "missed")), list(members(tally, "runs"))
    gaps += [f"{label}.tally holds missed {count!r}: each missed count of a catch is 0"
             for count in missed if type(count) is not int or count != 0]
    gaps += [] if missed else [f"{label}.tally holds no missed count"]
    if not runs or not all((type(count) is int and count > 0) or (
            isinstance(count, str) and (span := RUN_RANGE.fullmatch(count)) and int(span[1]) <= int(span[2])) for count in runs):
        gaps.append(f"{label}.tally records no run: each runs is a positive integer or first..last")
    return gaps


def catch_gaps(caught):
    """Return why an escape's `catch` is refused: a field of `CATCH_FIELDS` it lacks, a history or a `control`
    that is no quoted history name, a `control` that repeats the history, a rule that is no rule text, a tally
    `tally_gaps` refuses, beside a `control` a tally whose `history` is no object named for the history or whose
    list `controls` holds no object named for the control, each with its own `runs` and `missed`, a `site` that
    is no nonblank text, an `also` beside no `site`, or an `also` that is no nonempty list of objects, each with
    a `history` that is a quoted history name and names no other history of the catch, its `control` included, a
    nonblank `site`, and a `tally` judged as the catch's own.

    The name check reads the history sources: it shows that a history constructor quotes the name, and leaves
    the history's ending to review. A `control` ends in the rule and its `history` passes, so one name cannot
    fill both fields. The tally's two names show that the row counts the histories it names; the run behind
    each count stays with review. The row states that each history of `also` fails `rule`; this judgment reads
    no history's declared ending, so review checks that."""
    caught = caught if isinstance(caught, dict) else {}
    gaps = [f"catch lacks {field}" for field in CATCH_FIELDS if field not in caught]
    for field in ("history", "control"):
        if field in caught and not (nonblank(caught[field]) and caught[field] in history_names()):
            gaps.append(f"catch.{field} {caught[field]!r} is no quoted history name in the history sources")
    if "control" in caught and nonblank(caught["control"]) and caught["control"] == caught.get("history"):
        gaps.append(f"catch.control {caught['control']!r} repeats catch.history")
    if "rule" in caught and not (nonblank(caught["rule"]) and caught["rule"] in rule_texts()):
        gaps.append(f"catch.rule {caught['rule']!r} is no rule text of narrate/rules.rs")
    gaps += tally_gaps(caught, "catch")
    tally = caught.get("tally")
    if nonblank(caught.get("control")) and isinstance(tally, dict) and tally:
        controls = tally["controls"] if isinstance(tally.get("controls"), list) else []
        for field, entries in (("history", [tally.get("history")]), ("control", controls)):
            if not any(isinstance(entry, dict) and entry.get("name") == caught.get(field) and {"runs", "missed"} <= set(entry)
                       for entry in entries):
                gaps.append(f"catch.tally holds no entry named for catch.{field} {caught.get(field)!r} with its own runs and "
                            "missed: a catch with a control tallies its history under history and each control in controls")
    if "site" in caught and not nonblank(caught["site"]):
        gaps.append("catch.site is no nonblank text")
    if "also" not in caught:
        return gaps
    if "site" not in caught:
        gaps.append("catch lacks site: a catch with further histories names its own site")
    if not (isinstance(caught["also"], list) and caught["also"]):
        return [*gaps, "catch.also is no nonempty list"]
    named = [caught.get("history"), caught.get("control")]
    for at, entry in enumerate(caught["also"]):
        label = f"catch.also[{at}]"
        if not isinstance(entry, dict):
            gaps.append(f"{label} is no object")
            continue
        gaps += [f"{label} lacks {field}" for field in ("history", "site", "tally") if field not in entry]
        if "history" in entry:
            history = entry["history"]
            if not (nonblank(history) and history in history_names()):
                gaps.append(f"{label}.history {history!r} is no quoted history name in the history sources")
            elif history in named:
                gaps.append(f"{label}.history {history!r} repeats a history of the catch")
            named.append(history)
        if "site" in entry and not nonblank(entry["site"]):
            gaps.append(f"{label}.site is no nonblank text")
        gaps += tally_gaps(entry, label)
    return gaps


def site_gaps(row):
    """Return why an escape's `site` is refused: no object with a nonblank function and a path relative to the
    checkout, or a path that names no file of the checkout while the fix is not delivered."""
    site = row["site"]
    if not (isinstance(site, dict) and repo_relative(site.get("path")) and nonblank(site.get("function"))):
        return ["site needs a path and a function, the path relative to the checkout"]
    if isinstance(row.get("fix"), dict) and row["fix"].get("state") == "not-delivered" and repo_file(site["path"]) is None:
        return [f"site.path {site['path']!r} is no file of the repository"]
    return []


def escape_gaps(name, row, records, exclusions):
    """Return why the escape row `name` is refused and, for a row with neither `catch` nor `exclusion`, what it
    lacks to leave the open list, else None.

    A row is refused for a required field missing or malformed (a class outside `ESCAPE_CLASSES`, a property
    `property_gaps` refuses, a site `site_gaps` refuses, a fix `fix_gaps` refuses), a cause `cause_gaps` refuses,
    evidence, a catch or an exclusion without a cause, a catch `catch_gaps` refuses, or an exclusion whose file is
    missing or does not cover the row. An open row lacks its cause, evidence its cause accepts, and a catch or an
    exclusion.
    """
    gaps = [f"lacks {field}" for field in ("class", "property", "site", "fix") if field not in row]
    if "class" in row and row["class"] not in ESCAPE_CLASSES:
        gaps.append(f"class {row['class']!r} is none of {', '.join(ESCAPE_CLASSES)}")
    if "property" in row:
        gaps += property_gaps(row["property"], records)
    if "site" in row:
        gaps += site_gaps(row)
    if "fix" in row:
        gaps += fix_gaps(row["fix"])
    if "cause" in row:
        causes = cause_gaps(row)
        gaps += causes
        lacks = [] if not causes else ["evidence"]
    else:
        gaps += [f"holds {field} and no cause" for field in ("evidence", "catch", "exclusion") if field in row]
        lacks = ["cause", "evidence"]
    if "catch" in row:
        gaps += catch_gaps(row["catch"])
    if "exclusion" in row:
        exclusion = exclusions.get(row["exclusion"]) if isinstance(row["exclusion"], str) else None
        if exclusion is None:
            gaps.append(f"exclusion {row['exclusion']!r} names no file under verification/intake/exclusions/")
        elif name not in covered_ids(exclusion):
            gaps.append(f"exclusion {row['exclusion']} does not cover {name}")
    opened = None if "catch" in row or "exclusion" in row else [*lacks, "catch or exclusion"]
    return gaps, opened


def action_gaps(action, records):
    """Return why an incident or contract-change row's `property_action` is refused: absent, or neither `none`
    with a nonblank `reason` nor `added` with a place of `ACTION_PLACES` and a nonblank `reference` that
    `place_gap` finds present there."""
    if not isinstance(action, dict):
        return ["lacks property_action"]
    if action.get("action") == "none":
        return [] if nonblank(action.get("reason")) else ["property_action none needs a reason"]
    if action.get("action") != "added" or action.get("place") not in ACTION_PLACES or not nonblank(action.get("reference")):
        return [f"property_action is neither none with a reason nor added with a reference and a place among "
                f"{', '.join(ACTION_PLACES)}"]
    gap = place_gap(action["place"], action["reference"], records, action.get("model"))
    return [f"property_action added {gap}"] if gap else []


def cited_sources(row):
    """Return a disagreement row's `sources` when they are two distinct nonblank citations, else None."""
    sources = row.get("sources")
    if isinstance(sources, list) and len(sources) == 2 and all(map(nonblank, sources)) \
            and sources[0].strip() != sources[1].strip():
        return sources
    return None


def disagreement_gaps(row):
    """Return why a disagreement row is refused: `sources` `cited_sources` refuses, a `holds` that states no
    answer, a `holds` without a `corrected` pull request number, or a `corrected` without `holds`."""
    gaps = [] if cited_sources(row) else ["sources needs two citations"]
    if "holds" in row and not nonblank(row["holds"]):
        gaps.append("holds, when present, states the owner's answer")
    if "holds" in row and not positive(row.get("corrected")):
        gaps.append("holds and no corrected pull request by number")
    if "corrected" in row and "holds" not in row:
        gaps.append("holds corrected and no holds")
    return gaps


def exclusion_gaps(name, exclusion, rows):
    """Return why an exclusion file is refused: another id, no reason, an empty `covers`, a covered id that repeats
    or is no escape row naming this exclusion, or an `approval` that is present and blank."""
    gaps = [] if exclusion.get("id") == name else [f"id {exclusion.get('id')!r} differs from its file name"]
    gaps += [] if nonblank(exclusion.get("reason")) else ["lacks reason"]
    covers = covered_ids(exclusion)
    if not covers:
        return [*gaps, "covers needs the escape ids it excludes"]
    gaps += [f"covers {escape!r} more than once" for escape in repeats(covers)]
    gaps += [f"covers {escape!r}, which is no escape row naming {name}" for escape in covers
             if not isinstance(escape, str) or rows.get(escape, {}).get("kind") != "escape"
             or rows[escape].get("exclusion") != name]
    if "approval" in exclusion and not nonblank(exclusion["approval"]):
        gaps.append("approval, when present, cites the owner's approval")
    return gaps


def strict_object(pairs):
    """Return the JSON object of `pairs`; a member name that repeats in one object raises ValueError."""
    found = {}
    for name, value in pairs:
        if name in found:
            raise ValueError(f"repeats the member {name!r}")
        found[name] = value
    return found


def no_constant(token):
    raise ValueError(f"holds {token}, which is no JSON value")


def finite_float(token):
    value = float(token)
    if not math.isfinite(value):
        raise ValueError(f"holds {token}, which is no finite number")
    return value


def strict_json(text):
    """Decode `text` as JSON that repeats no member name in one object and holds no `NaN` or infinity."""
    return json.loads(text, object_pairs_hook=strict_object, parse_constant=no_constant, parse_float=finite_float)


def open_directory(name, refuse, record, parent=None):
    """Return a descriptor of the directory `name`, relative to the directory descriptor `parent` when given, opened
    without following a link; None after refusing `record` when it is a link or cannot be opened as a directory."""
    try:
        if stat.S_ISLNK(os.stat(name, dir_fd=parent, follow_symlinks=False).st_mode):
            refuse(record, "is a link; the register holds regular files")
            return None
        return os.open(name, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
    except OSError as error:
        refuse(record, f"the register directory cannot be listed: {error}")
        return None


def read_register(directory, refuse, prefix=""):
    """Return the JSON objects of the `*.json` regular files of the open directory descriptor `directory` by file
    name, and the names of the subdirectories it holds.

    Each entry is judged on its own descriptor, opened relative to `directory` without following a link, and each
    refusal names the entry under `prefix`: a directory that cannot be listed, an entry whose type cannot be read,
    a link, a special file, a file with another suffix or no name before it, and a file of more than
    `REGISTER_BYTES` bytes or that is no JSON object, repeats a member name in one object or holds `NaN` or an
    infinity.
    """
    found, nested = {}, []
    try:
        with os.scandir(directory) as listing:
            names = sorted(entry.name for entry in listing)
    except OSError as error:
        refuse(prefix.rstrip("/") or ".", f"the register directory cannot be listed: {error}")
        return found, nested
    for entry in names:
        name = prefix + entry
        try:
            mode = os.stat(entry, dir_fd=directory, follow_symlinks=False).st_mode
        except OSError as error:
            refuse(name, f"cannot be read: {error}")
            continue
        if stat.S_ISLNK(mode):
            refuse(name, "is a link; the register holds regular files")
        elif stat.S_ISDIR(mode):
            nested.append(entry)
        elif not (stat.S_ISREG(mode) and entry.endswith(".json") and entry != ".json"):
            refuse(name, "is no row or exclusion of the register")
        else:
            stem = prefix + entry[:-len(".json")]
            try:
                data = bounded_read(os.open(entry, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=directory),
                                    REGISTER_BYTES)
                value = strict_json(data.decode("utf-8"))
            except (OSError, ValueError, RecursionError) as error:
                refuse(stem, f"{entry} is no JSON object: {error}")
                continue
            if isinstance(value, dict):
                found[entry[:-len(".json")]] = value
            else:
                refuse(stem, f"{entry} is no JSON object")
    return found, nested


def read_exclusions(root, nested, refuse):
    """Return the exclusion files of the register descriptor `root` by name, from its subdirectory `exclusions/`
    when `nested` names it; every other subdirectory, and any under `exclusions/`, is refused."""
    exclusions = {}
    for name in nested:
        if name != "exclusions":
            refuse(name, "is no row or exclusion of the register")
            continue
        directory = open_directory(name, refuse, name, root)
        if directory is None:
            continue
        try:
            exclusions, deeper = read_register(directory, refuse, "exclusions/")
        finally:
            os.close(directory)
        for other in deeper:
            refuse(f"exclusions/{other}", "is no row or exclusion of the register")
    return exclusions


def register_rows(directory, refuse):
    """Return the rows and the exclusion files of the register `directory` by name, as `read_register` and
    `read_exclusions` read them. A register directory that is a link, missing or cannot be listed is refused under
    `.` and holds neither; an absent `exclusions/` holds no exclusion."""
    rows, exclusions = {}, {}
    root = open_directory(directory, refuse, ".")
    if root is not None:
        try:
            rows, nested = read_register(root, refuse)
            exclusions = read_exclusions(root, nested, refuse)
        finally:
            os.close(root)
    return rows, exclusions


def intake_judgment(catalog, directory):
    """Return the intake register's refusals, each under the code `intake`, and its open rows.

    The register is `directory`'s `*.json` rows and its `exclusions/*.json` files, read by `register_rows`. An
    escape row with neither `catch` nor `exclusion` lists under
    `open_escapes` with what it lacks, a disagreement without `holds` under `open_disagreements` with its sources
    once `cited_sources` accepts them, and an exclusion without `approval` under `open_exclusions` with its count
    of distinct covered escapes. Open rows are admitted. Obligation pointers resolve against the catalog's
    shape-valid records.
    """
    refusals = []

    def refuse(record, reason):
        refusals.append({"code": "intake", "record": record, "reason": reason})

    rows, exclusions = register_rows(directory, refuse)
    records = {record["id"] for record in catalog.get("records", []) if check_shape(record) is None}
    kinds = dict.fromkeys(INTAKE_KINDS, 0)
    opened = {"open_escapes": [], "open_disagreements": [], "open_exclusions": []}
    for name, row in rows.items():
        if row.get("id") != name:
            refuse(name, f"id {row.get('id')!r} differs from its file name")
        if row.get("kind") not in INTAKE_KINDS:
            refuse(name, f"kind {row.get('kind')!r} is none of {', '.join(INTAKE_KINDS)}")
            continue
        kinds[row["kind"]] += 1
        if row["kind"] == "escape":
            gaps, lacks = escape_gaps(name, row, records, exclusions)
            if lacks is not None:
                opened["open_escapes"].append({"id": name, "lacks": lacks})
        elif row["kind"] == "disagreement":
            gaps = disagreement_gaps(row)
            if "holds" not in row:
                opened["open_disagreements"].append({"id": name, "sources": cited_sources(row) or []})
        else:
            gaps = action_gaps(row.get("property_action"), records)
        for gap in gaps:
            refuse(name, gap)
    for name, exclusion in exclusions.items():
        for gap in exclusion_gaps(name, exclusion, rows):
            refuse(f"exclusions/{name}", gap)
        if "approval" not in exclusion:
            distinct = {escape for escape in covered_ids(exclusion) if isinstance(escape, str)}
            opened["open_exclusions"].append({"id": name, "covers": len(distinct)})
    return refusals, {"intake": {**kinds, "exclusion": len(exclusions)}, **opened}


CONTROL_LESS = ROOT / "verification/control-less.json"


def ratchet_judgment(catalog, path):
    """Return the control ratchet's refusals, each under the code `control-ratchet`, and the length of the list at
    `path`. A record without a control carries a `no_control` reason or stands on the list; a list entry names a
    record without a control or a reason. Only records `check_shape` admits are judged: `admit` reports the
    malformed records and a repeated id."""
    refusals = []

    def refuse(record, reason):
        refusals.append({"code": "control-ratchet", "record": record, "reason": reason})

    listed = read_json(path)
    if not isinstance(listed, list) or not all(isinstance(name, str) for name in listed):
        refuse(None, f"{path.name} is no list of record ids")
        return refusals, 0
    entries = set(listed)
    if listed != sorted(entries):
        refuse(None, f"{path.name} is no sorted list of distinct record ids")
    named = {record.get("id") for record in catalog.get("records", []) if isinstance(record, dict) and isinstance(record.get("id"), str)}
    records = {record["id"]: record for record in catalog.get("records", []) if check_shape(record) is None}
    for name, record in records.items():
        if "no_control" in record:
            if record["controls"]:
                refuse(name, "the record has a control: remove its no_control member")
            elif not nonblank(record["no_control"]):
                refuse(name, "no_control must state the reason the record has no control")
        elif not record["controls"] and name not in entries:
            refuse(name, f"has no control, no no_control reason and no entry on {path.name}: "
                         "add a control, or record the reason it has none in no_control")
    for name in listed:
        record = records.get(name)
        if record is None:
            if name not in named:
                refuse(name, f"the {path.name} entry names no catalog record: remove the entry")
        elif record["controls"]:
            refuse(name, f"the record has a control: remove its entry from {path.name}")
        elif nonblank(record.get("no_control")):
            refuse(name, f"the record carries a no_control reason: remove its entry from {path.name}")
    return refusals, len(listed)


# The variables that name another repository than the one Git finds from the directory `-C` names.
# `GIT_WORK_TREE` names none and reaches Git: each call of `git_read` names a commit or a path from the root of
# a commit's tree, and neither reads the work tree.
GIT_PLACES = ("GIT_DIR", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY")


def git_read(*args):
    """Return the standard output of `git args` in this checkout's own repository, with every `GIT_PLACES`
    variable unset, or None when Git exits nonzero; a Git that cannot start is a crash."""
    environment = {name: value for name, value in os.environ.items() if name not in GIT_PLACES}
    try:
        done = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, env=environment, check=False)
    except OSError as error:
        raise Crash(f"git {args[0]} cannot run: {error}") from error
    return done.stdout if done.returncode == 0 else None


def base_contract(base):
    """Return the commit `admit --base` compares the tree with, the `invariant` of each record of that commit's
    catalog by id, and the names of the intake rows that commit holds.

    The commit is the merge base of `base` and `HEAD`, so a change made only on the side of `base` is none of
    the tree's. A catalog or a register absent there holds no record and no row. A `base` that names no commit
    or shares no history with `HEAD`, and a tree or a catalog there that cannot be read or decoded, are crashes.
    """
    named = git_read("rev-parse", "--verify", "--quiet", "--end-of-options", f"{base}^{{commit}}")
    if named is None:
        raise Crash(f"--base {base!r} names no commit of this checkout")
    fork = git_read("merge-base", named.decode().strip(), "HEAD")
    if fork is None:
        raise Crash(f"--base {base!r} shares no history with HEAD")
    commit = fork.decode().strip()
    catalog, register = (str(path.relative_to(ROOT)) for path in (CATALOG, INTAKE))
    # Without `--full-tree` Git reads each pathspec below the checkout's place in the work tree, so under a
    # work tree above the checkout the list is empty and Git exits 0.
    listed = git_read("ls-tree", "-z", "--full-tree", "--name-only", commit, "--", catalog, f"{register}/")
    if listed is None:
        raise Crash(f"unreadable tree of {commit}")
    names = os.fsdecode(listed).split("\0")
    invariants = {}
    if catalog in names:
        held = git_read("show", f"{commit}:{catalog}")
        if held is None:
            raise Crash(f"unreadable {catalog} at {commit}")
        try:
            records = strict_json(held.decode("utf-8")).get("records", [])
            invariants = {record["id"]: record.get("invariant") for record in records
                          if isinstance(record, dict) and isinstance(record.get("id"), str)}
        except (AttributeError, TypeError, ValueError, RecursionError) as error:
            raise Crash(f"unreadable {catalog} at {commit}: {error}") from error
    rows = {name[len(register) + 1:-len(".json")] for name in names
            if name.startswith(f"{register}/") and name.endswith(".json")}
    return commit, invariants, rows


def names_record(row, name):
    """Return whether the intake row `row` names the catalog record `name`: its `property_action` holds `name` as
    its `reference`, or its `changed` text holds `name` with no letter, digit or `-` beside it, so that the id of
    a record whose id starts or ends with `name` names that other record alone."""
    action, changed = row.get("property_action"), row.get("changed")
    if isinstance(action, dict) and action.get("reference") == name:
        return True
    return isinstance(changed, str) and re.search(rf"(?<![0-9A-Za-z-]){re.escape(name)}(?![0-9A-Za-z-])", changed) is not None


def contract_judgment(catalog, rows, invariants, held):
    """Return the refusals of the catalog's changed invariants, each under the code `contract-change`, and every
    changed record with the names of the rows that name it.

    A record is changed when `invariants`, the base's `invariant` of each record by id, holds its id with another
    value; a record whose id the base lacks is new and is not compared. A row names a changed record when it is a
    `contract-change` row of `rows`, the register's rows by name, that `held`, the names of the base's rows,
    lacks, and `names_record` finds the record in it. A changed record that no such row names is refused.
    """
    added = {name: row for name, row in rows.items() if row.get("kind") == "contract-change" and name not in held}
    refusals, changes = [], []
    for record in catalog.get("records", []):
        name = record.get("id") if isinstance(record, dict) else None
        if not isinstance(name, str) or name not in invariants or record.get("invariant") == invariants[name]:
            continue
        naming = sorted(row for row, value in added.items() if names_record(value, name))
        changes.append({"record": name, "rows": naming})
        if not naming:
            refusals.append({"code": "contract-change", "record": name, "reason":
                             f"the invariant of {name} differs from the base's, and no contract-change row that the "
                             "base lacks names the record: add one under verification/intake/ whose "
                             "property_action holds the record's id as its reference or whose changed text holds it"})
    return refusals, changes


def contract_command(catalog, base):
    """Return the `contract-change` refusals of `catalog` and the register against `base`, with the report's
    `contract_base` and `contract_changes`. A `base` of None compares nothing: both members are null, and one
    line on standard error says that a contract change without its row is admitted."""
    if base is None:
        print("verify-receipts: no --base names a commit, so no invariant is compared with an earlier text and a "
              "contract change without its row is admitted", file=sys.stderr)
        return [], {"contract_base": None, "contract_changes": None}
    commit, invariants, held = base_contract(base)
    rows, _ = register_rows(INTAKE, lambda record, reason: None)
    refusals, changes = contract_judgment(catalog, rows, invariants, held)
    return refusals, {"contract_base": commit, "contract_changes": changes}


def structure_gaps(name, job, gate):
    """Return why a credited job's workflow structure falls short: outside the gate's needs, a timeout under its
    step budgets plus the margin, or an evidence upload or credit step that is conditional."""
    if name not in gate["needs"]:
        return [f"job {name} is outside {GATE}'s needs {gate['needs']}"]
    gaps = []
    if job["timeout"] is None or job["timeout"] < job["budget"] + MARGIN_MINUTES:
        gaps.append(f"job {name} needs timeout-minutes at least {job['budget'] + MARGIN_MINUTES}")
    if not job["upload"]:
        gaps.append(f"job {name} lacks an evidence upload with if: always() and if-no-files-found: error")
    if not job["credit"]:
        gaps.append(f"job {name} lacks a verify-receipts.py credit step under if: always()")
    return gaps


def git_revision():
    try:
        return subprocess.run(["git", "-C", str(ROOT), "rev-parse", "HEAD"], capture_output=True, text=True, check=True).stdout.strip()
    except (OSError, subprocess.CalledProcessError) as error:
        raise Crash(f"git rev-parse failed: {error}") from error


def fuzz_rows(record, rows):
    """Each fuzz row whose run in `record` executed fewer than its executions past its seeds, or ran fewer seconds
    than the row's budget, with the reason."""
    runs = {"frame": record, "campaign": record.get("campaign") or {}, **record.get("parsers", {})}
    past = {target: run.get("runs", 0) - run.get("seeds", 0) - 1 for target, run in runs.items()}
    seconds = {target: run.get("seconds", 0) for target, run in runs.items()}
    return [*(f"{row['id']} ran {max(past.get(row['target'], 0), 0)} inputs past its seeds, declared at least {row['executions']}"
              for row in rows if past.get(row["target"], 0) < row["executions"]),
            *(f"{row['id']} ran {seconds.get(row['target'], 0)} seconds, declared at least {row['seconds']}"
              for row in rows if seconds.get(row["target"], 0) < row["seconds"])]


def fuzz_checkpoints(record):
    """Each worker target checkpoint `record` leaves unmet, as `target_run` checks them: the campaign and each parser
    must report every count `FUZZ_COUNTS` names, an executed count past its seeds and the empty input, a failure
    count of zero, and a positive count of generated passes no larger than its passes, which are no more than it
    executed."""
    runs = [("campaign", record.get("campaign") or {}), *sorted(record.get("parsers", {}).items())]
    unmet = []
    for target, run in runs:
        if missing := [key for key in FUZZ_FIELDS if key not in run]:
            unmet.append(f"{target} reports no {missing} counts")
            continue
        if run["executed"] <= run.get("seeds", 0) + 1:
            unmet.append(f"{target} executed {run['executed']} inputs, not past its {run.get('seeds', 0)} seeds and the empty input")
        if run["failure"] != 0:
            unmet.append(f"{target} reports {run['failure']!r} failures")
        if not 0 < run["nonseed_pass"] <= run["pass"] <= run["executed"]:
            unmet.append(f"no generated input passed the oracle for {target}" if run["nonseed_pass"] == 0 else
                         f"{target} reports {run['nonseed_pass']} generated passes, {run['pass']} passes and {run['executed']} executed")
    return unmet


FUZZ_COUNT = 1 << 62
FUZZ_SEEDS = re.compile(r"seed corpus: files: ([0-9]{1,18}) ", re.M)
FUZZ_DONE = re.compile(r"^Done ([0-9]{1,18}) runs in ([0-9]{1,18}) second", re.M)
# The fields of the worker's counts line in the order `crate::sim::fuzz::counts` prints them: the executed count,
# one count per outcome class and the generated passes.
FUZZ_FIELDS = ("executed", "pass", "unsuccessful", "invalid", "incomplete", "unsupported", "failure", "nonseed_pass")
FUZZ_COUNTS = re.compile(r"fuzz: ([a-z]+)" + "".join(rf" {field}=([0-9]{{1,18}})" for field in FUZZ_FIELDS))


def fuzz_counts(text, target):
    """The counts of the last `fuzz: TARGET ` line of `text`, keyed by `FUZZ_FIELDS`, or None when there is none or
    the line is not exactly the worker's counts line, each field once with an integer of at most 18 digits."""
    lines = [line for line in text.splitlines() if line.startswith(f"fuzz: {target} ")]
    match = FUZZ_COUNTS.fullmatch(lines[-1]) if lines else None
    if match is None or match[1] != target:
        return None
    return dict(zip(FUZZ_FIELDS, map(int, match.groups()[1:])))


def fuzz_shape_gap(record):
    """Why `record`, a fuzz lane's fuzz.json, has no fuzz record's shape, or None: an object whose frame, campaign and
    parser entries are objects, each count among them an integer from 0 below `FUZZ_COUNT`, JSON `true` refused."""
    if not isinstance(record, dict):
        return "fuzz.json holds no JSON object"
    runs = [("frame", {key: record[key] for key in ("seeds", "runs", "seconds") if key in record})]
    if "campaign" in record:
        runs.append(("campaign", record["campaign"]))
    if not isinstance(record.get("parsers", {}), dict):
        return "fuzz.json's parsers is no object"
    runs += sorted(record.get("parsers", {}).items())
    for target, run in runs:
        if not isinstance(run, dict):
            return f"fuzz.json's {target} entry is no object"
        if bad := [key for key, value in run.items() if type(value) is not int or not 0 <= value < FUZZ_COUNT]:
            return f"fuzz.json's {target} counts {bad} are no integers from 0 below {FUZZ_COUNT}"
    return None


def fuzz_log_gaps(evidence, record):
    """Each way the lane's raw logs contradict `record`: each target's log must hold the seed count, the run count and
    seconds `record` states, and each worker target's last counts line, of exactly the worker's shape, its other
    counts; each worker target's seed-pass log must show every seed of the timed run executed and passed, as
    `target_seeds` checks it; campaign-control.txt must hold the wrong-byte control's audit before its abort. Each
    log is read under `FUZZ_LOG_BYTES`."""
    def log(name):
        if not (evidence / name).is_file():
            return ""
        return bounded_read(os.open(evidence / name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), FUZZ_LOG_BYTES).decode(errors="replace")

    gaps = []
    for target, name in FUZZ_LOGS.items():
        text = log(name)
        seeds, done = FUZZ_SEEDS.findall(text), FUZZ_DONE.findall(text)
        derived = {"seeds": int(seeds[-1]), "runs": int(done[-1][0]), "seconds": int(done[-1][1])} if seeds and done else None
        if target == "frame":
            stated = {key: record.get(key) for key in ("seeds", "runs", "seconds")}
        else:
            stated = (record.get("campaign") if target == "campaign" else record.get("parsers", {}).get(target)) or {}
            counts = fuzz_counts(text, target)
            derived = {**derived, **counts} if derived is not None and counts is not None else None
            seeded = fuzz_counts(log(FUZZ_SEEDED[target]), target)
            if seeded is None or seeded["failure"] != 0 or not seeded["executed"] == seeded["pass"] >= stated.get("seeds", 0):
                gaps.append(f"{FUZZ_SEEDED[target]} shows {seeded}, not every one of the {stated.get('seeds')} seeds passing")
        if derived != stated:
            gaps.append(f"{name} shows {derived}, fuzz.json records {stated} for {target}")
    control = log("campaign-control.txt")
    audit, crash = control.find("fuzz: audited and tore down planted: planted: complete violation"), control.find("deadly signal")
    if not 0 <= audit < crash:
        gaps.append("campaign-control.txt holds no audit before the planted control's abort")
    return gaps


def positive(value):
    """Whether `value` is a positive integer count; JSON `true` decodes as `bool`, an `int` subclass, and is refused."""
    return isinstance(value, int) and not isinstance(value, bool) and value > 0


def fuzz_completion(evidence, failure, exit_code, rows):
    retained = ("artifacts", "campaign-artifacts", "record-artifacts", "wire-artifacts")
    crashes = [p.name for name in retained if (evidence / name).is_dir()
               for p in sorted((evidence / name).glob("*")) if not p.name.startswith("slow-unit-")]
    if crashes:
        return VIOLATION, f"crash inputs {crashes}"
    if exit_code in INTERRUPTED:
        return TIMEOUT, failure or f"the fuzz run exited {exit_code}"
    if failure is not None:
        return TOOL_FAILURE, failure
    if exit_code is not None and exit_code != 0:
        return TOOL_FAILURE, f"the fuzz run exited {exit_code}"
    if not (evidence / "fuzz.json").exists():
        return SKIPPED, "the fuzz lane wrote no fuzz.json"
    record = read_json(evidence / "fuzz.json")
    if (gap := fuzz_shape_gap(record)) is not None:
        return TOOL_FAILURE, gap
    if "runs" not in record:
        return TOOL_FAILURE, "the run reported no executions"
    if "campaign" not in record:
        return TOOL_FAILURE, "the campaign run did not finish"
    if set(record.get("parsers", {})) != {"record", "wire"}:
        return TOOL_FAILURE, "the parser runs did not finish"
    blocked = fuzz_rows(record, rows)
    if blocked:
        return TOOL_FAILURE, f"blocked fuzz rows: {' | '.join(blocked)}"
    unmet = fuzz_checkpoints(record)
    if unmet:
        return TOOL_FAILURE, f"unmet fuzz checkpoints: {' | '.join(unmet)}"
    if gaps := fuzz_log_gaps(evidence, record):
        return TOOL_FAILURE, f"the raw fuzz logs disagree: {' | '.join(gaps)}"
    return COMPLETED, None


def test_completion(evidence, failure, report, exit_code):
    if exit_code in INTERRUPTED or (report is not None and CANCELLED in (report.get("reason") or "")):
        return TIMEOUT, (report or {}).get("reason") or failure or f"the run exited {exit_code}"
    if report is None and failure is None and not (evidence / "run.txt").exists():
        return SKIPPED, "the lane wrote no report.json"
    if failure is not None and (report is None or report.get("credited")):
        return TOOL_FAILURE, failure
    if report is None:
        return TOOL_FAILURE, failure or "the run was not judged"
    if report.get("code") == 2:
        return TOOL_FAILURE, report.get("reason")
    return COMPLETED, None


def completion_of(evidence, job, report, exit_code):
    """Return the lane's completion category and its detail from the evidence files."""
    failure = (evidence / "failure.txt").read_text().strip() if (evidence / "failure.txt").exists() else None
    if job in FUZZ:
        return fuzz_completion(evidence, failure, exit_code, read_json(COMMITTED[0])["qualified"][job]["rows"])
    return test_completion(evidence, failure, report, exit_code)


def qualified_record(evidence, name):
    """Return the lane's record `name` (`qualified.json` or a domain's run record), or None for a missing or
    unreadable one, which credit refuses as `unqualified`."""
    try:
        return read_json(evidence / name)
    except Crash:
        return None


# The line cargo prints when the test executable of a `cargo miri test` run exits other than 0.
CONTROL_FAILED = "error: test failed, to rerun pass "


def control_log(index):
    """The lane's log of the control run on line `index` (from 1) of `controls.txt`."""
    return f"control-{index}.txt"


def control_runs(evidence):
    """The lane's `controls.txt` as records: each line is a control's test, its exit in ASCII digits and `found` or
    `absent` for its diagnostic; a missing file yields no record, and a malformed line a record of no test. The record's `diagnostic` and
    `failed` come from the control's own bound log, `control_log` of its line: whether the log holds the inventory's
    diagnostic for the test and, after it, the line cargo prints for a failed test executable, both from the log's one
    libtest start line on, which must name the line's test (`named`); a log that shows the test passing or ignored, or
    a passing summary, holds neither, and so does a missing log. `recorded` is the line's own
    flag. Every well-formed line yields a record, and only the logs of the inventory's control slots are read, so a
    log past them binds nothing."""
    path = Path(evidence) / "controls.txt"
    controls = read_json(COMMITTED[0])["miri"]["controls"]
    diagnostics = {control["test"]: control["diagnostic"] for control in controls}
    runs = []
    for index, line in enumerate(path.read_text(encoding="utf-8").splitlines() if path.exists() else [], 1):
        fields = line.split("\t")
        if len(fields) != 3 or not re.fullmatch(r"[0-9]{1,9}", fields[1]):
            # A malformed line is a record of no test, which the roster check refuses.
            runs.append({"test": None, "exit": None, "recorded": False, "named": False, "diagnostic": False, "failed": False})
        else:
            log = Path(evidence) / control_log(index)
            text = log.read_text(encoding="utf-8", errors="replace") if log.is_file() and index <= len(controls) else ""
            starts = [found for found in re.finditer(r"^test (\S+) \.\.\.", text, re.M)]
            named = len(starts) == 1 and starts[0].group(1) == fields[0]
            run = text[starts[0].start():] if named else ""
            passed = re.search(r"^test \S+ \.\.\. (?:ok|ignored)\s*$|^test result: ok\.", run, re.M) is not None
            diagnostic = diagnostics.get(fields[0])
            found, failed = run.find(diagnostic) if diagnostic else -1, run.find(CONTROL_FAILED)
            runs.append({"test": fields[0], "exit": int(fields[1]), "recorded": fields[2] == "found", "named": named,
                         "diagnostic": found >= 0 and not passed, "failed": failed >= 0 and not passed and found < failed})
    return runs


def unheld_gap(evidence, inputs):
    """Why the bytes of the workspace lane's `unheld.txt` that the receipt's `inputs` bind do not show the case that
    mounts run and pass outside the hold, or None. The case is the one `scripts/rust-lane.sh` names as `MOUNT_CASE`.
    The bytes must hold one line that libtest writes for a case, and that line the case's name with `ok`. A case's
    line is one that `STARTED` of `scripts/select-tests.py` matches, the pattern the selection judge reads a run by:
    a name, with the mode libtest appends to some names or without one, and an outcome on the line or none, as
    libtest leaves it for a case that prints. No such line, another case's, a second line of the case, a mode behind
    the case's name, an outcome other than `ok` or one on a later line is a gap, and so are bytes that are no UTF-8
    text and a file the receipt does not bind, for which `bound_bytes` yields none. A line ends at a newline alone,
    as the lane's `grep -qxF` reads it, so an outcome ahead of a carriage return is not `ok`."""
    declared = re.search(r"^MOUNT_CASE=(\S+)$", (ROOT / "scripts/rust-lane.sh").read_text(encoding="utf-8"), re.M)
    if declared is None:
        return "scripts/rust-lane.sh names no MOUNT_CASE, the case unheld.txt holds the run of"
    case = declared.group(1)
    data = bound_bytes(evidence, inputs, UNHELD)
    if data is None:
        return (f"{UNHELD} cannot be read for the run of {case} outside the hold: the evidence holds no bytes of a "
                "digest the receipt names for it")
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as error:
        return f"{UNHELD} cannot be read for the run of {case} outside the hold: {error}"
    started = load_select_tests().STARTED
    lines = [line[len("test "):] for line in text.split("\n") if started.match(line)]
    if lines != [f"{case} ... ok"]:
        return f"{UNHELD} holds the case lines {lines}, not the one passing run of {case} outside the hold"
    return None


def control_gaps(receipt, inventory):
    """Return the inventory's miri controls whose recorded run does not credit them: no line, a passing exit, an
    interrupted exit, a log of another test, the diagnostic or the failed test executable absent from the log, or a
    controls.txt flag that disagrees with it. A controls.txt whose tests are not the inventory's controls in order,
    each once, is refused whole, since line N names the log control-N.txt of inventory control N."""
    recorded = [run["test"] for run in receipt.get("controls") or []]
    declared = [control["test"] for control in inventory["miri"]["controls"]]
    if recorded != declared[:len(recorded)]:
        return [f"controls.txt names {recorded}, not a prefix of the inventory's controls {declared}"]
    runs = {run["test"]: run for run in receipt.get("controls") or []}
    gaps = []
    for control in inventory["miri"]["controls"]:
        run = runs.get(control["test"])
        if run is None:
            gaps.append(f"control {control['test']} has no recorded failing run")
        elif not run.get("named"):
            gaps.append(f"control {control['test']}'s log holds no single run of that test")
        elif run["exit"] == 0 or run["exit"] in INTERRUPTED or not run["diagnostic"]:
            gaps.append(f"control {control['test']} exited {run['exit']} with its diagnostic {'found' if run['diagnostic'] else 'absent'} in its log")
        elif not run.get("failed"):
            gaps.append(f"control {control['test']}'s log shows no failed test executable")
        elif run.get("recorded") is not True:
            gaps.append(f"control {control['test']}'s controls.txt line records its diagnostic absent, its log holds it")
    return gaps


VERDICT_FIELDS = ("code", "credited", "cfg", "module", "rows", "targets")
EXIT_CODE = re.compile(r"-?[0-9]{1,9}")


def selection_args(job, module):
    """Return the `select-tests.py` cfg arguments the lane script passes for `job` and `module`, or None for a lane
    whose `report.json` no selection judge writes."""
    cfg = LANE_CFG.get(job)
    if cfg in ("qualified", "loom"):
        return [f"--cfg={cfg}", f"--module={job if cfg == 'qualified' else module}"]
    return None if cfg is None else [f"--cfg={cfg}"]


def judged_selection(select, cfg_args, evidence, exit_text):
    """Return the report `select-tests.py run` writes under `cfg_args` for the lane's `SELECTED` files, judged in this process
    against the committed inventory, registry and catalog; the run's parsed summaries, or None when the judgment
    stopped before it parsed the run; and the reasons no judgment ran: a missing file or an exit code that is no
    integer. Each path and the exit code reach the judge in their option's own token, as the `cfg_args` do, so an
    evidence path that starts with `-` is read as a path."""
    unbound = [f"the lane holds no {name} to judge its selection from" for name in SELECTED if not (evidence / name).is_file()]
    if exit_text is not None and not EXIT_CODE.fullmatch(exit_text):
        unbound.append(f"exit.txt holds {exit_text[:40]!r}, which is no exit code")
    if unbound:
        return None, None, unbound
    try:
        judged, args = select.verdict(["run", *cfg_args, f"--list={evidence / 'list.txt'}",
                                       f"--ignored={evidence / 'ignored.txt'}", f"--output={evidence / 'run.txt'}",
                                       f"--exit={exit_text}"])
    except SystemExit as error:
        return None, None, [f"the selection judge refused its arguments {cfg_args}: exit {error.code}"]
    return judged, getattr(args, "summaries", None), []


def build_receipt(select, job, module, evidence, revision):
    """Return the receipt of the lane's evidence. A completed lane whose report a selection judge writes takes its
    selection verdict, per-target counts and execution count from `judged_selection`, and records beside them the
    saved `report.json`'s verdict and the `VERDICT_FIELDS` in which it differs. A lane that is not judged again
    counts each target's `executed` of its saved report that is a positive integer; any other value counts nothing."""
    evidence = Path(evidence)
    report = read_json(evidence / "report.json") if (evidence / "report.json").exists() else None
    if report is not None and not isinstance(report, dict):
        raise Crash(f"{evidence / 'report.json'} holds no JSON object")
    exit_text = (evidence / "exit.txt").read_text().strip() if (evidence / "exit.txt").exists() else None
    cfg_args = selection_args(job, module)
    raw = cfg_args is not None
    exit_code = None if exit_text is None or (raw and not EXIT_CODE.fullmatch(exit_text)) else int(exit_text)
    completion, detail = completion_of(evidence, job, report, exit_code)
    derived = raw and completion == COMPLETED
    judged, summaries, unbound = judged_selection(select, cfg_args, evidence, exit_text) if derived else (None, None, [])
    basis = (judged if derived else report) or {}
    executed, failed, executions = [], [], 0
    if job in FUZZ:
        fuzz = read_json(evidence / "fuzz.json") if (evidence / "fuzz.json").exists() else {}
        runs = dict_of(fuzz).get("runs")
        executions = runs if type(runs) is int and 0 <= runs < FUZZ_COUNT else 0
    elif (evidence / "run.txt").exists():
        if summaries is None:
            try:
                summaries = select.parse_summaries(select.read(str(evidence / "run.txt")))
            except select.Refusal as refusal:
                summaries = {}
                if CANCELLED in str(refusal):
                    completion, detail = TIMEOUT, str(refusal)
                elif completion == COMPLETED:
                    completion, detail = TOOL_FAILURE, str(refusal)
        for summary in summaries.values():
            executed += summary["ok"]
            failed += summary["FAILED"]
        executions = sum(count for counts in dict_of(basis.get("targets")).values()
                         if positive(count := dict_of(counts).get("executed")))
    pins = (evidence / "pins.txt").read_text().strip().splitlines() if (evidence / "pins.txt").exists() else []
    lane = f"loom {module}" if job == "loom" else job
    assumptions = ASSUMPTIONS.get(job, [])
    inputs = {name: sha256(evidence / name) for name in INPUTS if (evidence / name).exists()}
    if job == "miri" or job in FUZZ:
        inputs.update({name: sha256(evidence / name) for name in lane_evidence(job, module)
                       if name not in inputs and (evidence / name).is_file()})
    inputs.update(committed_inputs())
    qualified = qualified_record(evidence, "qualified.json") if job in ENVELOPED else None
    field, record = DOMAIN_RECORDS.get(job, (None, None))
    selection = {"credited": bool(basis.get("credited")), "reason": basis.get("reason"), "cfg": basis.get("cfg"),
                 "module": basis.get("module")}
    if derived:
        saved = report or {}
        differs = [] if judged is None else [name for name in VERDICT_FIELDS if not same_json(judged.get(name), saved.get(name))]
        selection.update(unbound=unbound, report={"credited": bool(saved.get("credited")), "reason": saved.get("reason"),
                                                  "differs": differs})
    return {
        **({"qualified": qualified} if job in ENVELOPED else {}),
        **({field: qualified_record(evidence, record)} if field else {}),
        **({"controls": control_runs(evidence)} if job == "miri" else {}),
        "job": job, "module": module, "lane": lane, "revision": revision,
        "inputs": inputs,
        # Stored qemu receipts name scripts/guest-binder.py, and aggregation and a saved receipt's import compare
        # every field, `tool.name` included.
        "tool": {"name": "cargo fuzz" if job in FUZZ else {"miri": "cargo miri test", "sweep": "cargo miri test", "asan": "cargo test -Zbuild-std -Zsanitizer=address", "qemu": "scripts/guest-binder.py"}.get(job, "cargo test"), "provenance": pins},
        "assumptions": assumptions,
        "bounds": {"targets": basis.get("targets", {}), "exit": exit_code},
        "completion": completion, "violation": detail if completion == VIOLATION else None, "detail": detail,
        "selection": selection,
        "executions": executions, "executed": sorted(executed), "failed": sorted(failed),
        "replay": f"bash scripts/rust-lane.sh {lane}",
        "ci": {key: os.environ.get(key) for key in ("GITHUB_RUN_ID", "GITHUB_RUN_ATTEMPT", "GITHUB_JOB")},
    }


def quint_blocks(catalog):
    """Quint obligation records withheld by the manifest's named external gates."""
    declared = read_json(CHECKER_JOBS["quint"])
    judge = load_script("quint_gates", CHECKER_JUDGES["quint"])
    try:
        blocked = judge.blocked_cases(declared)
    except judge.Refusal as error:
        raise Crash(str(error)) from error
    result = {}
    for record in catalog["records"]:
        if record["job"] == "quint":
            names = {*record["tests"], *(control["test"] for control in record["controls"])}
            gates = {name: gate for name, gate in blocked.items() if name in names}
            if gates:
                result[record["id"]] = gates
    return result


def blocked_lines(blocked):
    return [f"- {record}: {case} withheld at {gate}; no credit"
            for record, cases in sorted(blocked.items()) for case, gate in sorted(cases.items())]


def credit(catalog, receipt, job, module, revision, evidence, inventory):
    """Judge the records of `job` (and `module`) against `receipt`; an enveloped domain's envelope and controls
    are judged against `inventory`. A completed workspace receipt also needs the protocol contract case's passing
    line in the bytes of `contract.txt` it binds, and the library's test process within the lane's bound in the bytes
    of `peak-rss.txt` it binds. Quint records requiring blocked cases are
    withheld, with their external gates retained in the credit report."""
    refusals = []

    def refuse(code, record, reason):
        refusals.append({"code": code, "record": record, "reason": reason})

    keyed = job in ("loom", *PROFILED)
    modules = credited_modules(job, module) if keyed else set()
    blocks = quint_blocks(catalog) if job == "quint" else {}
    records = [r for r in catalog["records"] if r["job"] == job and r["id"] not in blocks
               and (not keyed or r.get("module") in modules)]
    if not records and job not in ENVELOPED:
        lane = f"{job} {module}" if module else job
        refuse("uncovered-lane", lane, f"no record names the lane {lane}; nothing to credit")
    if receipt.get("revision") != revision:
        refuse("unbound-revision", None, f"receipt revision {receipt.get('revision')!r}, expected {revision}")
    if receipt.get("job") != job or (keyed and receipt.get("module") != module):
        refuse("unbound-lane", None, f"receipt lane {receipt.get('job')!r} module {receipt.get('module')!r}, expected {job!r} module {module!r}")
    completion = receipt.get("completion")
    inputs = receipt.get("inputs") or {}
    committed = [*COMMITTED, *(checker_inputs(job) if job in CHECKER_JOBS else ())]
    evidence_files = lane_evidence(job, module)
    if job == "quint" and "quint-shards.json" in inputs:
        evidence_files = ("report.json", "pins.txt", "quint-shards.json")
    required = [*(str(path.relative_to(ROOT)) for path in committed), *(evidence_files if completion == COMPLETED else ())]
    for name in required:
        if name not in inputs:
            refuse("unbound-input", None, f"the receipt binds no digest for {name}")
    repository = {str(path.relative_to(ROOT)) for path in committed}
    for name, digest in inputs.items():
        if not isinstance(name, str) or Path(name).is_absolute() or ".." in Path(name).parts \
                or ("/" in name and name not in repository and name not in required):
            refuse("unbound-input", None, f"the receipt binds {name!r}, no committed or declared input of the lane")
            continue
        path = ROOT / name if "/" in name or name in repository else Path(evidence) / name
        if not path.is_file() or not stat.S_ISREG(os.lstat(path).st_mode) or sha256(path) != digest:
            refuse("unbound-input", None, f"{name} changed since the receipt or is missing")
    if completion not in (COMPLETED, VIOLATION):
        code = completion.replace(" ", "-") if completion in (TIMEOUT, EXHAUSTED, UNSUPPORTED, SKIPPED, TOOL_FAILURE, DRIFT) else "tool-failure"
        refuse(code, None, receipt.get("detail") or f"completion {completion!r}")
    elif completion == COMPLETED and selection_args(job, module) is not None and (gaps := raw_gaps(receipt)):
        for code, reason in gaps:
            refuse(code, None, reason)
    elif job not in FUZZ and not receipt.get("selection", {}).get("credited"):
        refuse("selection-refused", None, receipt["selection"].get("reason") or "the selection report is not credited")
    elif completion == COMPLETED and job in LANE_CFG and receipt["selection"].get("cfg") != LANE_CFG[job]:
        refuse("unbound-lane", None, f"the selection was judged under cfg {receipt['selection'].get('cfg')!r}, expected {LANE_CFG[job]!r}")
    elif completion == COMPLETED and job in QUALIFIED and receipt["selection"].get("module") != job:
        refuse("unbound-lane", None, f"the selection was judged for lane {receipt['selection'].get('module')!r}, expected {job!r}")
    if receipt.get("failed"):
        refuse("raw-failed", None, f"FAILED outcomes {receipt['failed']}")
    provenance = (receipt.get("tool") or {}).get("provenance")
    pins = Path(evidence) / "pins.txt"
    if not provenance:
        refuse("missing-provenance", None, "the receipt names no tool provenance; the lane wrote no pins")
    elif pins.exists() and provenance != pins.read_text(encoding="utf-8").strip().splitlines():
        refuse("missing-provenance", None, "the receipt's tool provenance differs from the lane's pins.txt")
    if not receipt.get("executions"):
        refuse("zero-executions", None, "the receipt counts no executions")
    executed = set(receipt.get("executed", []))
    if job == "workspace" and completion == COMPLETED and not contract_passed(evidence, inputs):
        refuse("missing-result", None, f"the protocol contract case {CONTRACT_CASE} has no passing line in the contract.txt the receipt binds")
    if job == "workspace" and completion == COMPLETED and (reason := peak_gap(evidence, inputs)):
        refuse("missing-result", None, reason)
    if job == "qemu":
        for reason in console_gaps(receipt, evidence):
            refuse("unqualified", None, f"guest console: {reason}")
    if job in ENVELOPED:
        for code, reason in qualification_gaps(job, receipt, inventory):
            refuse(code, None, reason)
    if job == "miri":
        for reason in control_gaps(receipt, inventory):
            refuse("missing-result", None, reason)
    if job == "workspace" and completion == COMPLETED and (reason := unheld_gap(evidence, inputs)):
        refuse("missing-result", None, reason)
    for record in records:
        for test in record["tests"]:
            if test not in executed:
                refuse("missing-result", record["id"], f"{test} has no ok outcome")
        for control in record["controls"]:
            if completion == VIOLATION:
                if receipt.get("violation") != control["violation"]:
                    refuse("wrong-violation", record["id"], f"receipt violation {receipt.get('violation')!r}, record {control['violation']!r}")
            elif control["test"] not in executed:
                refuse("missing-result", record["id"], f"control {control['test']} has no ok outcome")
        if completion == VIOLATION and (record["tests"] or not record["controls"]):
            refuse("wrong-violation", record["id"], f"a positive obligation met the violation {receipt.get('violation')!r}")
    return records, refusals


PREFIX = "guest-binder: "
GUEST_EXIT_CODE = re.compile(r"-?[0-9]{1,3}")
CONSOLE_BYTES = 64 << 20
LINE_CHARS = 64 << 10
REPORT_BOUND = 256
NAMESPACE_CASES = json.loads((Path(__file__).resolve().with_name("test-inventory.json")).read_text())["qemu"]["namespace_cases"]
NAMESPACE_REPORTS = [f"namespace {case['id']} passed" for case in NAMESPACE_CASES]
PASSING = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;"


def namespace_gaps(reports):
    """Require the tools and every exact namespace result once after binder release."""
    members = [report for report in reports if report.startswith("namespace ")]
    expected = ["namespace tools ready", *NAMESPACE_REPORTS]
    if collections.Counter(members) != collections.Counter(expected):
        return [f"namespace witnesses differ: expected {expected}, got {members}"]
    if "released" not in reports or reports.index("released") > min(reports.index(report) for report in expected):
        return ["namespace witnesses must follow binder release"]
    return []


def kind(report, ready):
    """Classify `report`, a console line's text after `PREFIX`: `"ready"` for the handshake, which is the first
    `ready` report alone (`ready` tells whether one came before), `"exit"` for the guest's exit report, and
    `"report"` for every other, which counts toward `REPORT_BOUND`; the record keeps the first `REPORT_BOUND`
    of them."""
    word = report.split()[:1]
    if word == ["ready"] and not ready:
        return "ready"
    return "exit" if word == ["exit"] else "report"


def console_lines(text):
    """The console lines the tool `guest-binder`'s reader reads from logged console `text`: the pieces `readline(LINE_CHARS)` returns,
    each ending at a newline or after `LINE_CHARS` characters, without its newline."""
    stream = io.StringIO(text, newline="\n")
    return [piece.removesuffix("\n") for piece in iter(lambda: stream.readline(LINE_CHARS), "")]


def console_entries(lines):
    """Each report console `lines` hold with its `kind`, in order, as the tool `guest-binder`'s reader classifies them."""
    ready = False
    for line in lines:
        if PREFIX in line:
            report = line.split(PREFIX, 1)[1]
            found = kind(report, ready)
            ready = ready or found == "ready"
            yield found, report


def exit_code(report):
    """The code an `exit` report states, or "" when it holds other than one word after `exit`."""
    words = report.split()
    return words[1] if len(words) == 2 else ""


def summary_line(line):
    """Whether the tool `guest-binder`'s reader keeps console `line` in the run's summary."""
    return line.startswith("test result: ") or line == "running 1 test"


def passing_summary(summary):
    """Whether `summary`, the kept summary lines, is one passing test."""
    return len(summary) == 2 and summary[0] == "running 1 test" and summary[1].startswith(PASSING)


def console_reports(lines):
    """The reports console `lines` hold that count toward `REPORT_BOUND`, in order: every report but the
    handshake and the exit reports. A record keeps the first `REPORT_BOUND` of them, and
    `verify-receipts.py credit` compares the two on the lane's copy of the logged console."""
    return [report for found, report in console_entries(lines) if found == "report"]


def console_ready(lines):
    """The facts of the console's handshake, the first `ready` report, as the tool `guest-binder`'s reader records them, or None."""
    return next((report[len("ready"):].strip() for found, report in console_entries(lines) if found == "ready"), None)


def console_exit(lines):
    """The guest's exit code as console `lines` report it, by the rule the tool `guest-binder`'s reader records it: the code of the one
    `exit` report when it is well formed, or None when the console holds none, several or a malformed one.
    `verify-receipts.py credit` reads the guest's exit from the lane's copy of the logged console with it."""
    codes = [exit_code(report) for found, report in console_entries(lines) if found == "exit"]
    return int(codes[0]) if len(codes) == 1 and GUEST_EXIT_CODE.fullmatch(codes[0]) else None


def console_summary(lines):
    """The libtest lines console `lines` hold that the tool `guest-binder`'s reader keeps as the run's summary: the first four that
    `summary_line` admits."""
    return [line for line in lines if summary_line(line)][:4]


def overflowed(lines):
    """Whether console `lines` hold more reports than `REPORT_BOUND`, the count a record keeps.
    `verify-receipts.py credit` calls this on the lane's copy of the logged console, so the overflow it
    refuses is the console's own."""
    return len(console_reports(lines)) > REPORT_BOUND


def console_gaps(receipt, evidence):
    """Why the QEMU lane's bound console, run.txt after its Cargo header line, framed by `console_lines` as the tool
    `guest-binder` reads it, does not support the guest record: namespace witnesses out of
    order, more reports than the record keeps, a log at its byte bound, reports other than the record's, a handshake
    missing or other than the record's ready facts, other than one exit 0 report or a guest_exit other than the
    integer 0, or a summary other than one passing test. A missing console is an empty one."""
    console = Path(evidence) / "run.txt"
    log = (console.read_text() if console.exists() else "").partition("\n")[2]
    lines = console_lines(log)
    guest = dict_of(receipt.get("guest"))
    gaps = namespace_gaps([report for _, report in console_entries(lines)])
    if overflowed(lines):
        gaps.append(f"the report count exceeded its bound of {REPORT_BOUND}")
    if len(log) >= CONSOLE_BYTES:
        gaps.append(f"the log reached its bound of {CONSOLE_BYTES} characters")
    if console_reports(lines)[:REPORT_BOUND] != (guest.get("reports") or []):
        gaps.append("the console's reports differ from the guest record")
    if (ready := console_ready(lines)) is None or ready != guest.get("ready"):
        gaps.append(f"the console's handshake {ready!r} differs from the guest record's ready facts")
    exited = console_exit(lines)
    if exited != 0:
        gaps.append(f"the guest reports exit {exited!r}, not one exit 0")
    elif type(guest.get("guest_exit")) is not int or guest["guest_exit"] != exited:
        gaps.append("the guest record's exit differs from the console's")
    if not passing_summary(ran := console_summary(lines)):
        gaps.append(f"the guest's test summary {ran} is not one passing test")
    return gaps


def bound_bytes(evidence, inputs, name):
    """Return the bytes of the evidence file `name` that the receipt's `inputs` bind, or None. The file is read once,
    and its SHA-256 must be the digest `inputs` names for it, so a caller judges the bytes the receipt holds and no
    later ones. A file that is missing or unreadable, that `inputs` does not name, or that holds bytes of another
    digest yields None."""
    try:
        data = (Path(evidence) / name).read_bytes()
    except OSError:
        return None
    return data if hashlib.sha256(data).hexdigest() == inputs.get(name) else None


def contract_passed(evidence, inputs):
    """Whether the bytes of the workspace lane's `contract.txt` that the receipt's `inputs` bind hold the protocol
    contract case's passing line as the lane's guard reads it: one whole line equal to `test CONTRACT_CASE ... ok`,
    byte for byte. A run whose filter selects no case exits 0 and prints no such line, and `bound_bytes` yields none
    for a file the receipt does not bind."""
    output = bound_bytes(evidence, inputs, "contract.txt")
    return output is not None and f"test {CONTRACT_CASE} ... ok".encode() in output.split(b"\n")


def verdict(data, record, name, bound_mib, what="the library's test process"):
    """Returns the exit status and the one line of `check` for `data`, the bytes of the record whose file name is
    `record`, with the process named as `what`. The credit of a workspace receipt, `peak_gap` below, judges a
    record's bytes here, and the lane starts `peak-rss check`, which holds the same rules,
    so one record has one verdict. A row ends at a newline and nowhere else: a carriage
    return is a character of the field it stands in, and one at a row's end leaves the last field no peak."""
    pattern = re.compile(name)
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as error:
        return 1, f"{record} is not UTF-8 text: {error}"
    # The runner ends each row with a newline, so the text behind the last newline is a row cut short.
    *lines, cut = text.split("\n")
    if cut:
        return 1, f"{record} line {len(lines) + 1} ends with no newline, as a row cut short does: {cut!r}"
    peaks = []
    for number, line in enumerate(lines, 1):
        # The peak is 1 to 19 ASCII digits, the most the kernel's figure, a C long, has, as the runner writes it.
        # `int` would also read a sign, an underscore, padding and digits beyond ASCII, and a negative peak as
        # within any bound, and it raises on more digits than the interpreter's limit on integer text.
        row = re.fullmatch(r"([^\t]*)\t([^\t]*)\t([0-9]{1,19})", line)
        if not row:
            return 1, f"{record} line {number} is not a file name, an end and a peak in KiB parted by tabs: {line!r}"
        binary, end, peak = row.groups()
        if pattern.fullmatch(binary):
            peaks.append((int(peak), binary, end))
    if not peaks:
        return 1, f"no peak resident memory recorded for a test process named {name} in {record}"
    peak, binary, end = max(peaks)
    # Whole MiB, rounded up: a peak above the bound by less than one MiB prints as the bound plus one.
    mib = -(-peak // 1024)
    if mib > bound_mib:
        return 1, f"{what} {binary} ({end}) peaked at {mib} MiB resident, above its bound of {bound_mib} MiB"
    return 0, f"{what} {binary} ({end}) peaked at {mib} MiB resident, within its bound of {bound_mib} MiB"


def peak_gap(evidence, inputs):
    """Why the bytes of the workspace lane's `peak-rss.txt` that the receipt's `inputs` bind do not hold the library's
    test process, `net_unit`'s and `failover_unit`'s, each by a row of its own, within the lane's bound, or None where
    they do. The bytes go to `verdict` above, which holds the rules of the lane's `peak-rss check`, under each
    pattern of LIBRARY_PROCESSES in the lane's order and under LIBRARY_PEAK_MIB: a record that check fails for a
    process is a gap under the check's own line for the first such process, and so is a file the receipt does not
    bind, for which `bound_bytes` yields none."""
    gap = f"the library's test process has no peak within its bound of {LIBRARY_PEAK_MIB} MiB in the peak-rss.txt the receipt binds"
    record = bound_bytes(evidence, inputs, "peak-rss.txt")
    if record is None:
        return gap
    for process in LIBRARY_PROCESSES:
        code, line = verdict(record, "peak-rss.txt", process, LIBRARY_PEAK_MIB)
        if code:
            return f"{gap}: {line}"
    return None


def raw_gaps(receipt):
    """Return the (code, reason) refusals a completed receipt earns from the selection judged again from its raw
    evidence: `unbound-input` for each raw file that is missing or malformed, `selection-refused` for a saved
    `report.json` that refused, and `raw-selection-mismatch` for a saved positive whose verdict fields differ from
    the judgment. A saved refusal stays refused whatever the judgment. The judgment writes `unbound` as a list of
    reasons; an imported receipt's `unbound` that is no list is one reason, its text."""
    selection = dict_of(receipt.get("selection"))
    saved = dict_of(selection.get("report"))
    if unbound := selection.get("unbound"):
        return [("unbound-input", str(reason)) for reason in (unbound if isinstance(unbound, list) else [unbound])]
    if not saved.get("credited"):
        return [("selection-refused", saved.get("reason") or "the saved report.json is not credited")]
    if saved.get("differs"):
        return [("raw-selection-mismatch", f"report.json differs from the selection judged again from the raw evidence in "
                                           f"{saved['differs']}: {selection.get('reason') or 'the judgment credits the run'}")]
    return []


def qualification_gaps(job, receipt, inventory):
    """Return the (code, reason) refusals an enveloped domain's receipt earns: `unqualified` for a missing or
    unreadable envelope, a domain other than the job, a missing run or attempt or one other than the
    receipt's, an unfilled field or subfield, a field off its one admissible value, a measurement or
    deadlines the envelope's writer would refuse, a required module with zero attributed executions, or, for
    qemu, a measurement from another host or a guest record `guest_gaps` refuses; `missing-result` for a
    required control without an `ok` outcome."""
    envelope = receipt.get("qualified")
    gaps = envelope_gaps(job, receipt, envelope, inventory) if isinstance(envelope, dict) else [
        "the receipt carries no qualified envelope; the lane wrote no readable qualified.json"
    ]
    if job == "qemu":
        gaps += guest_gaps(receipt, envelope if isinstance(envelope, dict) else {})
    refusals = [("unqualified", gap) for gap in gaps]
    executed = set(receipt.get("executed", []))
    for target, witnesses in sorted(required_controls(job, inventory).items()):
        refusals += [("missing-result", f"the {target} control {test} has no ok outcome") for test in witnesses if test not in executed]
    return refusals


# Deadline factors scale measured seconds.
FACTORS = {"build": 4, "handshake": 4, "run": 10}
# Deadline order determines gap order.
DEADLINES = {"asan": ("build", "run"), "qemu": ("handshake", "run")}
ACCELERATORS = ("kvm", "tcg")
GUEST_RESOURCES = ("cpus", "memory_mib", "backing_mib")
# Below this bound, scaling a measured figure by its deadline factor gives a finite float.
FIGURE_BOUND = 1 << 53


def figures(domain):
    """The measured figures `domain`'s deadlines and memory bounds read: each lane builds before it runs."""
    return (*(f"{name}_seconds" for name in DEADLINES[domain]), "build_peak_rss_mib", "peak_rss_mib", "cpus", "memory_mib")


def positive_figure(value, kinds=(int, float)):
    return not isinstance(value, bool) and isinstance(value, kinds) and value > 0


def measurement_gaps(measured, domain):
    """Return why `measured` is no basis for `domain`'s deadlines: not a record, a missing field, another
    domain, a figure that is not a positive number below `FIGURE_BOUND`, a build or run peak over the measured
    memory, or, for the guest lane, a host that is not a record of a machine, a nonempty list of runner
    registrations and an accelerator, or a guest record without positive integer cpus, memory_mib and
    backing_mib. The writer refuses the first gap and `scripts/verify-receipts.py` refuses every gap of the
    envelope it credits."""
    if not isinstance(measured, dict):
        return ["the measurement is not a record"]
    missing = [key for key in ("domain", *figures(domain), "host", "date") if key not in measured]
    if missing:
        return [f"the measurement lacks {missing}"]
    gaps = []
    if measured["domain"] != domain:
        gaps.append(f"the measurement is of domain {measured['domain']!r}, expected {domain!r}")
    unmeasured = [key for key in figures(domain) if not positive_figure(measured[key])]
    gaps += [f"the measurement records {key} as {measured[key]!r}; a positive number is required" for key in unmeasured]
    unbounded = [key for key in figures(domain) if key not in unmeasured and not measured[key] < FIGURE_BOUND]
    gaps += [f"the measurement records {key} as {measured[key]!r}; a figure below {FIGURE_BOUND} is required" for key in unbounded]
    if not unmeasured and not unbounded:
        for key, phase in (("build_peak_rss_mib", "build"), ("peak_rss_mib", "run")):
            if measured[key] > measured["memory_mib"]:
                gaps.append(f"the measured {phase} peak {measured[key]} MiB exceeds the measured memory {measured['memory_mib']} MiB")
    if domain == "qemu":
        guest = measured.get("guest")
        if not isinstance(guest, dict) or any(not positive_figure(guest.get(key), int) for key in GUEST_RESOURCES):
            gaps.append("the measurement needs positive integer guest cpus, memory_mib and backing_mib")
    host = measured["host"]
    if domain == "qemu" and not measured_host(host):
        gaps.append(f"the measurement names its host as {host!r}; the guest lane needs a record of its machine, "
                    "its runner registrations and its accelerator")
    return gaps


def measured_host(host):
    """Whether `host` names a machine, a nonempty list of named runner registrations and one of the accelerators."""
    if not isinstance(host, dict):
        return False
    machine, runners = host.get("machine"), host.get("runners")
    return (
        isinstance(machine, str) and bool(machine)
        and isinstance(runners, list) and bool(runners) and all(isinstance(name, str) and name for name in runners)
        and host.get("accel") in ACCELERATORS
    )


def unmeasured_seconds(domain, name):
    """The seconds `domain`'s `name` deadline adds to its factor times the measured seconds: for the guest lane's
    run, each QEMU inventory namespace member's declared deadline plus the inventory's `member_drain_seconds`. The
    guest binder case runs each member in a child after the measured binder checks. `ExactChild::finish` kills a
    child still running at its deadline, and once the child has ended it waits up to `member_drain_seconds` for
    the child's two output pipes to close."""
    if (domain, name) != ("qemu", "run"):
        return 0
    qemu = json.loads((ROOT / "scripts/test-inventory.json").read_text(encoding="utf-8"))["qemu"]
    return sum(case["deadline_seconds"] + qemu["member_drain_seconds"] for case in qemu["namespace_cases"])


def deadline_gaps(measured, deadlines, domain):
    """Return why `deadlines` fall short of a valid measurement `measured` for `domain`: not a record, a factor
    other than the lane's, a deadline that is not a positive whole number of minutes, or one under its factor
    times the measured seconds plus its `unmeasured_seconds`."""
    if not isinstance(deadlines, dict):
        return ["the deadlines are not a record"]
    gaps = []
    for name in DEADLINES[domain]:
        factor = FACTORS[name]
        written, minutes, seconds = deadlines.get(f"{name}_factor"), deadlines.get(f"{name}_minutes"), measured[f"{name}_seconds"]
        if written != factor:
            gaps.append(f"the {name} factor {written!r} is not the lane's factor {factor}")
        if not positive_figure(minutes, int):
            gaps.append(f"the {name} deadline {minutes}m is no positive bound")
            continue
        added = unmeasured_seconds(domain, name)
        least = math.ceil((seconds * factor + added) / 60)
        if minutes < least:
            members = f" plus the namespace members' {added} s" if added else ""
            gaps.append(f"the {name} deadline {minutes}m is below {factor} times the measured {seconds} s{members} ({least}m)")
    return gaps


def host_gaps(measured, host):
    """Return why the guest lane's `host` is not the machine its measurement was taken on, not one of the runner
    registrations the measurement names, or not under the accelerator it was measured under."""
    taken = measured["host"]
    gaps = []
    if taken["machine"] != host.get("machine"):
        gaps.append(f"the measurement was taken on machine {taken['machine']!r}, this run is on {host.get('machine')!r}")
    if host.get("runner") not in taken["runners"]:
        gaps.append(f"the measurement was taken on runners {taken['runners']!r}, this run is on {host.get('runner')!r}")
    if taken["accel"] != host.get("accel"):
        gaps.append(f"the measurement was taken under accelerator {taken['accel']!r}, this run is under {host.get('accel')!r}")
    return gaps



def guest_resource_gaps(measured, resources):
    """Refuse guest settings outside the configuration whose runtime and memory were measured."""
    expected = measured.get("guest") if isinstance(measured, dict) else None
    if not isinstance(expected, dict) or not isinstance(resources, dict):
        return ["the measured or actual guest resources are missing"]
    return [f"guest {key} {resources.get(key)!r} differs from measured {expected.get(key)!r}"
            for key in GUEST_RESOURCES
            if not positive_figure(resources.get(key), int) or resources.get(key) != expected.get(key)]


def basis_gaps(job, envelope, missing):
    """Return why the envelope's measurement and deadlines fail the rules its writer applies, leaving a
    `missing` field to the presence check; the guest lane's measurement must also be of its host, and its
    guest settings must equal the measured `guest` record."""
    if "measured" in missing:
        return []
    gaps = measurement_gaps(envelope["measured"], job)
    if gaps:
        return gaps
    if job == "qemu":
        gaps += host_gaps(envelope["measured"], dict_of(envelope.get("host")))
        gaps += guest_resource_gaps(envelope["measured"], envelope.get("guest"))
    if "deadlines" in missing:
        return gaps
    return gaps + deadline_gaps(envelope["measured"], envelope["deadlines"], job)


def required_controls(job, inventory):
    """The tests an enveloped domain's run must execute `ok`, keyed by target: the asan entry's required tests,
    or the qemu entry's exact IDs."""
    if job == "asan":
        return {target: witnesses["tests"] for target, witnesses in inventory["asan"]["required"].items()}
    return {inventory["qemu"]["target"]: inventory["qemu"]["tests"]}


def guest_gaps(receipt, envelope):
    """Return why the guest record leaves a qemu receipt unqualified: a run outside CI, a missing record, an
    outcome other than a qualified pass, a run or attempt other than the receipt's, an initrd other than the one
    the lane built at this revision, a witness short of the ordered `GUEST_REPORTS` with the
    controller's IOMMU group, a `reports_overflow` other than `False`, a set `console_truncated`, ready facts
    without the guest's kernel,
    modules and IOMMU, missing identity,
    input, IOMMU, backing or bound fields, bounds other than the measurement's `guest` record, an accelerator
    other than the envelope's, or backing the harness left behind."""
    guest = receipt.get("guest")
    if not isinstance(guest, dict):
        return ["the receipt carries no guest record; the harness wrote no guest.json"]
    gaps = []
    if guest.get("outcome") != GUEST_PASS:
        gaps.append(f"the guest run ended {guest.get('outcome')!r}: {guest.get('reason')}")
    if type(guest.get("qemu_exit")) is not int or guest["qemu_exit"] != 0:
        gaps.append(f"the guest record's QEMU exit is {guest.get('qemu_exit')!r}, not the integer 0")
    ci = receipt.get("ci") or {}
    ran, run_id = ci.get("GITHUB_RUN_ATTEMPT"), ci.get("GITHUB_RUN_ID")
    if ran is None or run_id is None:
        gaps.append("the guest run has no CI run ID and attempt; the guest domain credits a CI run alone")
    else:
        if str(guest.get("run_id")) != str(run_id):
            gaps.append(f"the guest record names run {guest.get('run_id')!r}, the receipt is of run {run_id!r}")
        if str(guest.get("run_attempt")) != str(ran):
            gaps.append(f"the guest record names attempt {guest.get('run_attempt')!r}, the run is attempt {ran!r}")
    ran_initrd = (dict_of(dict_of(guest.get("inputs")).get("initrd"))).get("sha256")
    built = dict_of(envelope.get("initrd")).get("sha256")
    if not built or ran_initrd != built:
        gaps.append(f"the guest ran initrd {ran_initrd!r}, not the one the lane built at this revision ({built!r})")
    facts = dict(fact.split("=", 1) for fact in str(guest.get("ready") or "").split() if "=" in fact)
    unstated = [key for key in ("kernel", "modules", "iommu") if not facts.get(key)]
    if unstated:
        gaps.append(f"the guest's ready facts state no {unstated}")
    reports = [report for report in guest.get("reports") or [] if isinstance(report, str)]
    found = [reports.index(report) for report in GUEST_REPORTS if report in reports]
    if len(found) != len(GUEST_REPORTS) or found != sorted(found):
        gaps.append(f"the guest reports {reports} lack the ordered witnesses {list(GUEST_REPORTS)}")
    gaps += namespace_gaps(reports)
    overflow = guest.get("reports_overflow")
    if overflow is not False:
        gaps.append("the guest report count exceeded its bound" if overflow is True
                    else f"the guest record states no report overflow flag: {overflow!r}")
    if guest.get("console_truncated"):
        gaps.append("the guest console passed its log's bound")
    if not any(report.startswith("controller ") and " group " in report for report in reports):
        gaps.append("the guest reports name no controller with its IOMMU group")
    identity = dict_of(guest.get("identity"))
    missing = [field for field in ("volume", "instance", "model", "pci") if not identity.get(field)]
    if missing:
        gaps.append(f"the guest identity lacks {missing}")
    inputs = dict_of(guest.get("inputs"))
    unhashed = [name for name in ("qemu", "kernel", "initrd") if not dict_of(inputs.get(name)).get("sha256")]
    if unhashed:
        gaps.append(f"the guest inputs {unhashed} carry no digest")
    if not guest.get("qemu_version"):
        gaps.append("the guest record lacks qemu_version")
    argv = [word for word in guest.get("argv") or [] if isinstance(word, str)]
    if not any("intel-iommu" in word for word in argv) or not any("intel_iommu=on" in word for word in argv):
        gaps.append("the guest ran without the IOMMU settings (an intel-iommu device and intel_iommu=on)")
    bounds = dict_of(guest.get("bounds"))
    gaps += guest_resource_gaps(envelope.get("measured"), bounds)
    short = [name for name in ("memory_mib", "cpus", "backing_mib", "handshake_seconds", "deadline_seconds", "accel") if not bounds.get(name)]
    if short:
        gaps.append(f"the guest bounds lack {short}")
    elif bounds["accel"] != dict_of(envelope.get("host")).get("accel"):
        gaps.append(f"the guest ran under accelerator {bounds['accel']!r}, the envelope names {dict_of(envelope.get('host')).get('accel')!r}")
    if not dict_of(guest.get("backing")).get("bytes") or not dict_of(guest.get("cleanup")).get("backing_removed"):
        gaps.append("the guest backing is unrecorded or was left behind")
    return gaps


def dict_of(value):
    """`value` when it is a record, else an empty one, so a malformed field reads as missing."""
    return value if isinstance(value, dict) else {}


def lineage_gaps(envelope):
    """Return why the envelope's `native.lineage` differs from the committed install record's identity: the
    record's sha256 when it carries a lineage line, `unrecorded` when it carries none. The record must lie
    directly under `crates/spdk-sys/src/generated/installs`, which must resolve to itself, so no link on its path
    moves the record out of the checkout. An absent `native.lineage` yields no gap here;
    the `ENVELOPE` field check reports it."""
    native = envelope.get("native") if isinstance(envelope.get("native"), dict) else {}
    if native.get("lineage") is None:
        return []
    installs = ROOT / "crates/spdk-sys/src/generated/installs"
    named = Path(str(envelope.get("install")))
    # The envelope names the record relative to the repository root; an absolute name is read only when it lies
    # inside the judging checkout.
    record = (ROOT / named).resolve()
    if installs.resolve() != installs or record.parent != installs or not record.is_file():
        return [f"the envelope names install {envelope.get('install')!r}, no committed record under {installs.relative_to(ROOT)}"]
    text = record.read_text(encoding="utf-8")
    expected = sha256(record) if re.search(r"^(Source|Patches|Build inputs|Compilers|Configure|Archive): ", text, re.M) else "unrecorded"
    if native["lineage"] != expected:
        return [f"the envelope's lineage {native['lineage']} is not {expected}, the identity of the committed "
                f"{envelope.get('install')}; the record is stale"]
    return []


def envelope_gaps(job, receipt, envelope, inventory):
    """Return why a present envelope leaves `job`'s receipt unqualified."""
    gaps = []
    if envelope.get("domain") != job:
        gaps.append(f"the envelope names domain {envelope.get('domain')!r}, expected {job!r}")
    attempt = envelope.get("attempt")
    ci = receipt.get("ci") or {}
    ran = ci.get("GITHUB_RUN_ATTEMPT")
    if not attempt:
        gaps.append("the envelope names no run attempt")
    elif ran is not None and str(attempt) != str(ran):
        gaps.append(f"the envelope names attempt {attempt!r}, the run is attempt {ran!r}")
    run, run_id = envelope.get("run"), ci.get("GITHUB_RUN_ID")
    if not run:
        gaps.append("the envelope names no run")
    elif run_id is not None and str(run) != str(run_id):
        gaps.append(f"the envelope names run {run!r}, the receipt is of run {run_id!r}")
    fields = {**ENVELOPE, **ENVELOPED[job]}
    missing = [field for field in fields if not envelope.get(field)]
    if missing:
        gaps.append(f"the envelope lacks {missing}")
    for field, admissible in fields.items():
        if field in missing or admissible is None:
            continue
        if isinstance(admissible, tuple):
            record = envelope[field] if isinstance(envelope[field], dict) else {}
            unfilled = [name for name in admissible if not record.get(name)]
            if unfilled:
                gaps.append(f"the envelope's {field} lacks {unfilled}")
        elif envelope[field] != admissible:
            gaps.append(f"the envelope names {field} {envelope[field]!r}, expected {admissible!r}")
    gaps += basis_gaps(job, envelope, missing)
    gaps += lineage_gaps(envelope)
    targets = dict_of(dict_of(receipt.get("bounds")).get("targets"))
    for target, witnesses in inventory[job].get("required", {}).items():
        executed = dict_of(dict_of(dict_of(targets.get(target)).get("witnesses")).get("executed_modules"))
        unattributed = sorted(module for module in witnesses["modules"] if not executed.get(module))
        if unattributed:
            gaps.append(f"{target} attributes no executed test to the required modules {unattributed}")
    return gaps


EVENT_HEAVY = {"pull_request": False, "push": False, "schedule": True, "workflow_dispatch": True}
PULL_REQUEST_ACTIONS = {"opened", "synchronize", "reopened"}
FAST_JOBS = ("comment-policy", "lane-script", "rust-format", "preflight", "workspace", "rc11", "campaigns", "search", "fuzz-smoke")
HEAVY_JOBS = ("long-run", "search-nightly", "verus", "loom", "miri", "sweep", "genmc", "kani", "tlc", "quint", "fuzz", "asan", "qemu",
              "isa-x86-64")
ADVISORY_JOBS = ("asan",)
ADVISORY_RESULTS = {"success", "failure", "cancelled"}
# Disabled gate dependencies name the missing prerequisite; none receives coverage credit.
PENDING_JOBS = {
    "barriers": "native AArch64 Linux runner is not provisioned",
    "isa-aarch64": "qualified native AArch64 Linux runner is not provisioned",
    "tag-compare-x86-64": "security and build owner confirmation is missing",
    "tag-compare-aarch64": "security and build owner confirmation is missing",
}
FAST_LANES = ("workspace", "rc11", "campaigns", "search", "fuzz-smoke")
BARRIERS = ROOT / "verification/barriers/expected.json"


def selected_jobs(event):
    """The jobs the Rust gate requires to succeed on `event`; every other gate dependency must be skipped."""
    return set(FAST_JOBS) | set(HEAVY_JOBS) if EVENT_HEAVY[event] else set(FAST_JOBS)


def gate_command(event, action, results):
    """Judge the gate's `needs` results: each selected job succeeded, or for an advisory job ended in any of
    `ADVISORY_RESULTS`, and each unselected one was skipped.

    A successful job is not evidence that its lane ran its domain; `aggregate` judges that from the receipts.
    """
    if event not in EVENT_HEAVY:
        return emit("gate", [{"code": "unsupported-event", "record": None, "reason": f"unsupported CI event {event!r}"}])
    if event == "pull_request" and action not in PULL_REQUEST_ACTIONS:
        return emit("gate", [{"code": "unsupported-event", "record": None, "reason": f"unsupported pull request action {action!r}"}])
    selected = selected_jobs(event)
    expected = {name: "success" if name in selected else "skipped" for name in (*FAST_JOBS, *HEAVY_JOBS, *PENDING_JOBS)}
    actual = {name: result.get("result") if isinstance(result, dict) else None for name, result in json.loads(results).items()}
    admissible = {name: ADVISORY_RESULTS if name in selected and name in ADVISORY_JOBS else {state} for name, state in expected.items()}
    refusals = [
        {"code": "lane-result", "record": name, "reason": f"{name} is {actual.get(name)!r}, the {event} policy needs {expected.get(name)!r}"}
        for name in sorted(set(expected) | set(actual)) if actual.get(name) not in admissible.get(name, ())
    ]
    return emit("gate", refusals, {"event": event, "expected": expected, "actual": actual, "pending": PENDING_JOBS})


def lane_domains(event, inventory):
    """Each lane the event selects, keyed (job, module), with its exact executed names, or None where any
    nonzero credited execution counts, and its exact execution count where one is declared."""
    domains: dict = {(job, None): (None, None) for job in FAST_LANES}
    domains[("rc11", None)] = (set(read_json(CHECKER_JOBS["rc11"])["tests"]), None)
    if "barriers" in selected_jobs(event):
        domains[("barriers", None)] = ({site["site"] for site in read_json(BARRIERS)["sites"]}, None)
    select = load_select_tests()
    for lane in QUALIFIED:
        if lane in selected_jobs(event):
            tests = select.selection_of(inventory["qualified"][lane])
            domains[(lane, None)] = (set(tests), len(tests))
    if not EVENT_HEAVY[event]:
        return domains
    sweep = inventory["miri_sweep"]
    domains[("miri", None)] = (set(inventory["miri"]["tests"]), None)
    domains[("sweep", None)] = (set(sweep["tests"]), sweep["seeds"] * len(sweep["tests"]))
    for module, declared in inventory["loom"].items():
        domains[("loom", module)] = (set(declared["tests"]) - set(declared["ignored"]), None)
    profile = "scheduled" if event == "schedule" else "pr"
    cases = genmc_cases(profile, checker_declaration("genmc"))
    domains[("genmc", profile)] = (set(cases), None)
    for job in ("fuzz", "verus", "asan"):
        domains[(job, None)] = (None, None)
    quint = read_json(CHECKER_JOBS["quint"])
    domains[("quint", None)] = (set(quint["tests"]) - set(quint.get("blocked", {})), None)
    if "qemu" in HEAVY_JOBS:
        domains[("qemu", None)] = (set(inventory["qemu"]["tests"]), len(inventory["qemu"]["tests"]))
    for job in TAG_COMPARE:
        if job in HEAVY_JOBS:
            domains[(job, None)] = (set(read_json(CHECKER_JOBS[job])["tests"]), None)
    for job in ("kani", "tlc"):
        domains[(job, profile)] = (None, None)
    return domains


# The barrier lane's raw files (the scan's report, the build identity it embeds, its extents record and its pins), and the scan report fields the tool `scan-barriers` derives from the extents record.
BARRIER_EVIDENCE = ("report.json", "identity.json", "extents.json", "pins.txt", "callers.txt", "exit.txt")
SCAN_FIELDS = ("credited", "sha256", "sites", "machine")


def judged_scan(evidence):
    """Return the scan fields the tool's `judge` derives from the lane's `extents.json` and the committed declaration, or None with the reason no judgment ran: an extents record that is missing, is no JSON or holds a malformed extent."""
    _, document = scan_tool_document("scan-barriers", ["judge", f"--extents={evidence / 'extents.json'}"], accepted=(0, 1, 2), decode=json.loads)
    if not isinstance(document, dict) or "refused" in document:
        raise Crash(str(document["refused"] if isinstance(document, dict) else "scan-barriers judge printed no JSON object"))
    return (None, f"the lane holds no extents.json to judge its scan from: {document['unread']}" if "unread" in document else "extents.json is malformed: " + (f"{shape['class']}({shape['sentence']!r})" if "sentence" in shape else f"{shape['class']}: {shape['statement']}")) if "unread" in document or (shape := document.get("malformed")) else (document, None)


def barrier_receipt(evidence):
    """The barrier lane's scan as a receipt: the credited flag and site verdicts `judged_scan` derives from the
    lane's extents record, whose passing sites are its executed names, and its build identity's revision and CI
    run are the revision and run it records. A saved report that refused stays refused as `raw-failed`; a missing or
    malformed extents record is `unbound-input`; a saved positive report whose `SCAN_FIELDS` differ from the
    judgment is `raw-scan-mismatch`. A scan whose own CI record differs from its build identity's is refused: the
    identity binds the scanned executable to a revision and run. So is a report whose embedded identity differs
    from the lane's `identity.json`, or that has none to read: the scan embeds the file the build step wrote. So is a
    build identity that records no SHA-256 of the executable, another one than the judged extents record, or another
    executable path than the report: the identity step hashes the executable the scan reads. A run of the declared
    callers that the tool scan-tag-compare's `callers-gaps` does not show passing each caller once is `raw-failed`: the
    lane scans only after that run passes."""
    report = read_json(evidence / "report.json")
    if not isinstance(report, dict):
        raise Crash(f"{evidence / 'report.json'} holds no JSON object")
    identity = report.get("identity") or {}
    judged, unbound = judged_scan(evidence)
    passed = [site.get("site") for site in (judged or {}).get("sites", []) if site.get("verdict") == "pass"]
    refusals = []
    callers = scan_tool_document("scan-tag-compare", ["callers-gaps", f"--evidence={evidence}", "--", *read_json(BARRIERS)["callers"]])[1]
    if callers:
        refusals.append({"code": "raw-failed", "record": None, "reason": f"the declared callers' run: {'; '.join(callers)}"})
    if not report.get("credited"):
        refusals.append({"code": "raw-failed", "record": None,
                         "reason": report.get("reason") or "a declared site lacks a sufficient barrier"})
    elif unbound:
        refusals.append({"code": "unbound-input", "record": None, "reason": unbound})
    elif differs := [name for name in SCAN_FIELDS if not same_json((judged or {}).get(name), report.get(name))]:
        refusals.append({"code": "raw-scan-mismatch", "record": None,
                         "reason": f"report.json differs from the scan judged again from extents.json in {differs}"})
    if (report.get("ci") or {}) != (identity.get("ci") or {}):
        refusals.append({"code": "identity", "record": None,
                         "reason": f"the scan records CI {report.get('ci')}, its build identity {identity.get('ci')}"})
    try:
        recorded = read_json(evidence / "identity.json")
    except Crash as error:
        refusals.append({"code": "identity", "record": None, "reason": f"the lane left no build identity to read: {error}"})
    else:
        if recorded != report.get("identity"):
            refusals.append({"code": "identity", "record": None,
                             "reason": "the report's build identity differs from identity.json"})
    if identity.get("sha256") is None or identity.get("sha256") != (judged or {}).get("sha256"):
        refusals.append({"code": "identity", "record": None,
                         "reason": f"the build identity hashed {identity.get('sha256')!r}, the extents record {(judged or {}).get('sha256')!r}"})
    if identity.get("executable") != report.get("executable"):
        refusals.append({"code": "identity", "record": None,
                         "reason": f"the build identity names {identity.get('executable')!r}, the scan {report.get('executable')!r}"})
    inputs = {name: sha256(evidence / name) for name in BARRIER_EVIDENCE if (evidence / name).is_file()}
    inputs[str(BARRIERS.relative_to(ROOT))] = sha256(BARRIERS)
    return {"job": "barriers", "module": None, "completion": "completed" if (judged or report).get("sites") else "tool failure",
            "executions": len(passed), "executed": sorted(passed), "ci": identity.get("ci") or {},
            "revision": identity.get("revision"), "inputs": inputs}, refusals


def barrier_judgment(evidence, revision, saved=None):
    """Return the barrier lane's receipt derived from `evidence` by `barrier_receipt` and the refusals credit gives it:
    the scan's refusals, `unbound-revision` for a scan of another revision than `revision`, the revision the caller
    expects, and, beside a `saved` receipt, `unbound-input` when the saved receipt differs from the derived one in any
    member, its `ci` included, which the derived receipt takes from the bound build identity."""
    derived, refusals = barrier_receipt(evidence)
    if saved is not None and not same_json(saved, derived):
        refusals.append({"code": "unbound-input", "record": None, "reason": "the receipt differs from the receipt derived from the evidence"})
    if derived.get("revision") != revision:
        refusals.append({"code": "unbound-revision", "record": None, "reason": f"the scan's revision {derived.get('revision')!r}, expected {revision}"})
    return derived, refusals


def identity_gap(receipt, expected):
    """The first identity component a lane receipt records empty or other than `expected`, the revision, run and
    attempt the workflow passed, as a reason, or None when all three match. A receipt with a `host` member is of a
    host run, which is no run of the workflow, and the reason names it."""
    if "host" in receipt:
        return (f"the receipt is of the host run {dict_of(receipt.get('host')).get('QUINT_HOST_RUN')!r}; "
                "the aggregate credits a receipt of the workflow's run alone")
    ci = receipt.get("ci") or {}
    recorded = {"revision": receipt.get("revision"), "run": ci.get("GITHUB_RUN_ID"),
                "attempt": ci.get("GITHUB_RUN_ATTEMPT")}
    for name, value in recorded.items():
        if not value or str(value) != str(expected[name]):
            return f"the receipt records {name} {value!r}, not the expected {expected[name]!r}"
    return None


# The exceptions malformed lane evidence raises in a judgment; each is that lane's `unbound-input`.
LANE_FAULTS = (Crash, OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, ArithmeticError, RecursionError)


@cache
def quint_shards_uploaded():
    """Whether the committed workflow's `evidence-quint` upload carries the join's `shards/` directory, read from
    `.github/workflows/agent-checks.yml` in this checkout; a workflow whose upload step has another shape is a
    `Crash`."""
    found = re.search(r"evidence-quint-\$\{\{ github\.run_id\s*\}\}-\$\{\{ github\.run_attempt \}\}\n\s*path: \|\n((?:[ ]+\$\{\{[^\n]*\n)+)",
                      WORKFLOW.read_text())
    if found is None:
        raise Crash("the committed workflow holds no evidence-quint upload step of the shape this checkout reads")
    return "/shards" in found.group(1)


# The refusal of a quint artifact that holds the join's saved report and manifest and no shard run to judge them from.
SAVED_JOIN_ONLY = "saved-join-only"


def saved_join_only(catalog):
    """The ids, sorted, of the shape-valid quint records whose lane aggregation refuses as `SAVED_JOIN_ONLY` while the
    committed workflow's `evidence-quint` upload leaves out `shards/`: every quint record that no external gate
    withholds, and none once the upload carries the shard runs."""
    if quint_shards_uploaded():
        return []
    records = [record for record in catalog.get("records", []) if check_shape(record) is None and record["job"] == "quint"]
    blocked = quint_blocks({"records": records})
    return sorted(record["id"] for record in records if record["id"] not in blocked)


def recredit(select, catalog, inventory, receipt, evidence, expected):
    """Return the refusals credit gives a lane at aggregation, judged in this process from the lane's evidence at the
    expected revision against the committed catalog, inventory and registry, with no admission. A checker lane's
    receipt is its judge's derive, run with host false (for GenMC the started `judge-genmc derive`) and, for quint, over the shard runs of the expected run and
    attempt; a fuzz lane's and a selection lane's is `build_receipt`'s. The derived receipt carries the saved receipt's
    `ci`, the run identity the lane recorded, and the lane's `report.json` must be the derived report and the saved
    receipt the derived one, or it is `unbound-input`; a refusing report.json therefore stays refused. Evidence that
    cannot be read or judged is the lane's own `unbound-input`, so the other lanes are still judged.

    A quint artifact without `shards/` holds the join's saved report and manifest and no shard run to judge, and is
    `SAVED_JOIN_ONLY`. A lane of a job that no judge here derives is `unbound-lane`. Neither reads the saved
    `credit.json`."""
    job, module, revision = receipt.get("job"), receipt.get("module"), expected["revision"]
    if job == "quint" and not (evidence / QUINT_SHARDS).is_dir():
        return [{"code": SAVED_JOIN_ONLY, "record": None,
                 "reason": "the quint artifact holds the join's saved report and manifest and no shards directory to judge"}]
    if job not in CHECKER_JOBS and job not in FUZZ and selection_args(job, module) is None:
        return [{"code": "unbound-lane", "record": None, "reason": f"no judge in this checkout derives the credit of job {job!r}"}]
    try:
        if job in CHECKER_JOBS:
            ci = {"GITHUB_RUN_ID": str(expected["run"]), "GITHUB_RUN_ATTEMPT": str(expected["attempt"])}
            derived, reported = derive_checker_receipt(job, module, evidence, revision, ci)
        else:
            derived, reported = build_receipt(select, job, module, evidence, revision), True
        derived = {**derived, "ci": receipt.get("ci")}
        judged = credit(catalog, derived, job, module, revision, evidence, inventory)[1]
    except (*LANE_FAULTS, select.Refusal) as error:
        return [{"code": "unbound-input", "record": None, "reason": f"the lane's evidence cannot be judged again: {error}"}]
    refusals = [] if reported else [
        {"code": "unbound-input", "record": None, "reason": "report.json differs from the report derived from the evidence"}]
    if not same_json(receipt, derived):
        refusals.append({"code": "unbound-input", "record": None, "reason": "the receipt differs from the receipt derived from the evidence"})
    return refusals + judged


# The top-level receipt fields aggregation reads from a saved receipt before it judges the lane, each with the types its
# value may have. `host` is the member a join of a host run's Quint shards holds in the place of a CI run.
RECEIPT_SHAPES = {"job": (str,), "module": (str, type(None)), "ci": (dict,), "host": (dict,), "completion": (str,),
                  "revision": (str, type(None)), "executed": (list,), "executions": (int,)}


def receipt_shape_gap(receipt):
    """Why a saved receipt has no shape aggregation and import read, or None: no JSON object, a `RECEIPT_SHAPES`
    field of another type (a boolean count included), no `job` or an empty one, which names no lane to list the
    receipt under, an executed name or a `ci` member that is no string or null, a `host` member that is no string,
    or a `host` member beside a `ci` that holds a value: a receipt names one kind of run, and import leaves `ci`
    out of its comparison with the derived receipt."""
    if not isinstance(receipt, dict):
        return f"receipt.json holds {type(receipt).__name__}, no JSON object"
    for field, kinds in RECEIPT_SHAPES.items():
        value = receipt.get(field)
        if field in receipt and (not isinstance(value, kinds) or isinstance(value, bool)):
            return f"the receipt's {field} is {type(value).__name__}, not {' or '.join(kind.__name__ for kind in kinds)}"
    if not receipt.get("job"):
        return "the receipt names no job"
    if not all(isinstance(name, str) for name in receipt.get("executed", [])):
        return "the receipt's executed names hold a value that is no string"
    if not all(value is None or isinstance(value, str) for value in receipt.get("ci", {}).values()):
        return "the receipt's ci holds a value that is no string or null"
    if not all(isinstance(value, str) for value in receipt.get("host", {}).values()):
        return "the receipt's host holds a value that is no string"
    if "host" in receipt and any(value is not None for value in receipt.get("ci", {}).values()):
        return "the receipt names a host run beside a CI run, attempt or job"
    return None


@cache
def lane_guards():
    """The link and size guards `scripts/acceptance.py` reads lane evidence under: `scripts/hit-gate.py`'s
    `plain_tree` and its `Refusal`."""
    return load_script("hit_gate", ROOT / "scripts/hit-gate.py")


# The directory of the quint join's raw shard runs inside its artifact.
QUINT_SHARDS = "shards"
# The bounds of one lane artifact's reading and of its re-judgment at aggregation: the wall time and the address space,
# beyond the aggregating process's own, of the child process that runs it.
REJUDGE_SECONDS = 300
REJUDGE_BYTES = 4 << 30
# The largest result one child returns to the aggregating parent; a receipt and its refusals fit well inside it.
RESULT_BYTES = 64 << 20
# The wall time one aggregate spends reading and judging lanes: the rust-gate job's 15 minutes less five for the
# checkout, the artifact download and the steps after it.
AGGREGATE_SECONDS = 600
# The seconds a contained child keeps behind its last start of `judge-kani`, so the tool's own limit ends ahead of
# the parent's kill of the child; the private build every such start execs, the reason a private build failed, and
# the contained child's deadline on the monotonic clock, None outside one.
KANI_MARGIN, KANI_BUILD, KANI_UNBUILT, CHILD_DEADLINE = 15, [], [], None


def contained(call, what, seconds=None):
    """Return the JSON value of `call()`, run in a forked child process limited to `seconds` (`REJUDGE_SECONDS` when
    the caller passes none) of wall time and
    `REJUDGE_BYTES` of address space beyond this process's, or raise `Crash` with the reason it returned none: an
    exception of any class, a child that ran past the deadline or wrote more than `RESULT_BYTES` and was killed, or
    one that ended without a result."""
    global CHILD_DEADLINE
    seconds = REJUDGE_SECONDS if seconds is None else seconds
    reader, writer = os.pipe()
    deadline = time.monotonic() + seconds
    pid = os.fork()
    if pid == 0:
        CHILD_DEADLINE = deadline
        code = 1
        try:
            os.close(reader)
            contained.forked = True
            try:
                pages = int(Path("/proc/self/statm").read_text().split()[0])
                hard = resource.getrlimit(resource.RLIMIT_AS)[1]
                soft = pages * os.sysconf("SC_PAGE_SIZE") + REJUDGE_BYTES
                resource.setrlimit(resource.RLIMIT_AS, (soft if hard == resource.RLIM_INFINITY else min(soft, hard), hard))
                payload = json.dumps({"value": call()})
                code = 0
            except BaseException as error:
                payload = json.dumps({"fault": f"{type(error).__name__}: {str(error)[:2000]}"})
            with os.fdopen(writer, "w", encoding="utf-8") as pipe:
                pipe.write(payload)
        finally:
            os._exit(code)
    os.close(writer)
    chunks, read = [], 0
    with os.fdopen(reader, "rb") as pipe, selectors.DefaultSelector() as waiting:
        waiting.register(pipe, selectors.EVENT_READ)
        while True:
            left = deadline - time.monotonic()
            if left <= 0 or not waiting.select(left):
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
                raise Crash(f"{what} ran past {seconds:.0f} s")
            chunk = os.read(pipe.fileno(), 1 << 16)
            if not chunk:
                break
            read += len(chunk)
            if read > RESULT_BYTES:
                os.kill(pid, signal.SIGKILL)
                os.waitpid(pid, 0)
                raise Crash(f"{what} returned more than {RESULT_BYTES} bytes")
            chunks.append(chunk)
    _, status = os.waitpid(pid, 0)
    try:
        result = json.loads(b"".join(chunks))
    except ValueError as error:
        raise Crash(f"{what} ended with wait status {status} and no result") from error
    if "fault" in result:
        raise Crash(f"{what} failed: {result['fault']}")
    return result["value"]


def ingest(evidence, expected, selected, judge=True):
    """Read one lane artifact for aggregation: the artifact under `lane_guards`' checks, then the judgment of a `selected`
    barrier lane, which derives its receipt, or the saved receipt, whose refusals `recredit` gives later. Return
    `{"refused": reason}` for an artifact left unread, `{"unread": True}` for one without a receipt, or the receipt
    and its refusals, None until judged."""
    guards = lane_guards()
    try:
        guards.plain_tree(evidence, f"lane evidence {evidence.name!r}")
    except guards.Refusal as error:
        return {"refused": str(error)}
    present = (evidence / "receipt.json").is_file()
    saved = read_json(evidence / "receipt.json") if present else None
    barrier = evidence.name.startswith("evidence-barriers-") or dict_of(saved).get("job") == "barriers"
    try:
        reported = stat.S_ISREG(os.lstat(evidence / "report.json").st_mode)
    except FileNotFoundError:
        reported = False
    if barrier and selected and reported and not judge:
        return {"scan": True}
    if barrier and selected and reported:
        receipt, refusals = barrier_judgment(evidence, expected["revision"], saved)
        if (gap := receipt_shape_gap(receipt)) is not None:
            return {"refused": f"the receipt derived from the barrier lane's evidence: {gap}"}
        if present and saved is None:
            refusals.append({"code": "unbound-input", "record": None, "reason": "the lane's receipt.json holds null"})
        return {"receipt": receipt, "refusals": refusals}
    if barrier and not selected and (evidence / "report.json").is_file():
        try:
            ci = dict_of(dict_of(read_json(evidence / "report.json")).get("identity")).get("ci")
        except Crash as error:
            return {"refused": str(error), "barrier": True}
        receipt = {"job": "barriers", "module": None, "ci": {} if ci is None else ci}
        return {"refused": gap, "barrier": True} if (gap := receipt_shape_gap(receipt)) is not None else {"receipt": receipt, "refusals": None}
    if saved is None and barrier and not selected:
        return {"refused": "the barrier lane's artifact holds no report.json and no receipt.json", "barrier": True}
    if saved is None:
        return {"unread": True}
    if (gap := receipt_shape_gap(saved)) is not None:
        return {"refused": gap, "barrier": barrier}
    if barrier:
        return {"receipt": {**saved, "job": "barriers", "module": None}, "refusals": [{"code": "unbound-input", "record": None,
                                                "reason": "the barrier lane's artifact holds no report.json to judge its scan from"}]}
    return {"receipt": saved, "refusals": None}


def rejudged(select, catalog, inventory, receipt, evidence, expected, seconds=None):
    """`recredit`'s refusals for one lane, run under `contained`'s bounds for at most `seconds`; a judgment that
    returns none, or no time left to judge, is the lane's own `unbound-input`."""
    if seconds is not None and seconds <= 0:
        return [{"code": "unbound-input", "record": None, "reason": f"the aggregate's {AGGREGATE_SECONDS} s ran out before the lane was judged"}]
    try:
        return contained(lambda: recredit(select, catalog, inventory, receipt, evidence, expected), f"judging {evidence.name}",
                         None if seconds is None else min(REJUDGE_SECONDS, seconds))
    except Crash as error:
        return [{"code": "unbound-input", "record": None, "reason": f"the lane's evidence cannot be judged again: {error}"}]


def aggregate(lanes, event, expected, inventory):
    """The aggregate verdict over the lane evidence under `lanes`: per lane, its executed domain or why it is incomplete.

    `expected` holds the `revision`, `run` and `attempt` the workflow passed; a receipt of another attempt is listed
    and left unread, and one of this attempt credits only when it records all three. Reading and judging share
    `AGGREGATE_SECONDS`: each child, and the parent's one build of the tools binary, runs for the smaller of
    `REJUDGE_SECONDS` and the time left, and an artifact or lane reached after the time ran out is that lane's own
    refusal, so the report is still written. Every artifact is read and every lane that needs no tool is judged again
    ahead of that build, so the build's time is taken from the lanes that need it alone: the barrier artifacts, read
    with their judgment behind it, and the TLC and tag comparison lanes."""
    if not all(expected.get(name) for name in ("revision", "run", "attempt")):
        raise ValueError(f"the aggregate needs a nonempty expected revision, run and attempt: {expected}")
    attempt = expected["attempt"]
    ends = time.monotonic() + AGGREGATE_SECONDS
    domains = lane_domains(event, inventory)
    select, catalog = load_select_tests(), read_catalog()
    found, other, unread, refused, marked = {}, [], [], {}, set()
    lane_guards()
    if lanes.is_symlink():
        raise Crash(f"the lane collection {str(lanes)!r} is a symbolic link")
    tools = ("tlc", *TAG_COMPARE)

    def built(ends):
        """Build the tools binary once in this process, cached, within the smaller of `REJUDGE_SECONDS` and the seconds
        left before `ends`, ahead of the fork that judges a lane of `tools` again; return True."""
        scan_tool_binary.seconds = min(REJUDGE_SECONDS, ends - time.monotonic())
        return scan_tool_binary() is not None

    def owed(key):
        """The one entry of `key` whose receipt is still to be judged again, or None."""
        entries = found.get(key, [])
        if key in domains and len(entries) == 1 and entries[0][2] is None and identity_gap(entries[0][1], expected) is None \
                and entries[0][1].get("completion") == COMPLETED:
            return entries[0]
        return None

    def order(key):
        return key[0] in tools, key[0] or "", key[1] or ""

    queue, scans = [(path, False) for path in (sorted(path for path in lanes.iterdir() if path.is_dir()) if lanes.is_dir() else [])], []
    while queue or scans:
        if not queue:
            # Each first read is done. The lanes that need no tool are judged here, ahead of the build that the
            # first barrier artifact of `scans` starts.
            for key in sorted(found, key=order):
                if key[0] not in tools and (entry := owed(key)) is not None:
                    found[key] = [(*entry[:2], rejudged(select, catalog, inventory, entry[1], entry[0], expected, ends - time.monotonic()))]
            queue, scans = scans, []
        evidence, judge = queue.pop(0)
        left = ends - time.monotonic()
        if left <= 0:
            refused[evidence.name] = f"the aggregate's {AGGREGATE_SECONDS} s ran out before the artifact was read"
            continue
        try:
            if judge:
                built(ends)
                left = ends - time.monotonic()
                if left <= 0:
                    refused[evidence.name] = f"the aggregate's {AGGREGATE_SECONDS} s ran out before the artifact was read"
                    continue
            read = contained(lambda evidence=evidence, judge=judge: ingest(evidence, expected, ("barriers", None) in domains, judge),
                             f"reading {evidence.name}", min(REJUDGE_SECONDS, left))
        except Crash as error:
            refused[evidence.name] = str(error)
            continue
        if "scan" in read:
            scans.append((evidence, True))
            continue
        if "refused" in read:
            refused[evidence.name] = read["refused"]
            if read.get("barrier"):
                marked.add(evidence.name)
            continue
        if "unread" in read:
            unread.append(evidence.name)
            continue
        receipt, refusals = read["receipt"], read["refusals"]
        ran = (receipt.get("ci") or {}).get("GITHUB_RUN_ATTEMPT")
        if ran is not None and str(ran) != str(attempt):
            other.append({"lane": evidence.name, "attempt": ran})
            continue
        if not evidence.name.endswith(f"-{(receipt.get('ci') or {}).get('GITHUB_RUN_ID')}-{ran}"):
            refusals = [*(refusals or []), {"code": "identity", "record": None,
                        "reason": f"the artifact {evidence.name} is not of the run and attempt its receipt records"}]
        key = (receipt.get("job"), receipt.get("module"))
        found.setdefault(key, []).append((evidence, receipt, refusals))
    if any(job == "kani" for job, _ in found):
        kani_prepare(ends - time.monotonic())
    lanes_out, complete = [], True
    barred = [] if ("barriers", None) in domains else [name for name in refused if name in marked or name.startswith("evidence-barriers-")]
    for key in sorted(set(domains) | set(found) | {("barriers", None) for _ in barred[:1]}, key=order):
        job, module = key
        name = f"{job} {module}" if module else job
        entries = found.get(key, [])
        names, count = domains.get(key, (None, None))
        reason = None
        if key not in domains:
            reason = (f"a receipt for {name}, which the {event} event does not select" if entries else
                      f"an artifact for {name}, which the {event} event does not select, is left unread: {barred[0]}: {refused[barred[0]]}")
        elif not entries:
            prefix = f"evidence-{job}-{module}-" if job == "loom" else f"evidence-{job}-"
            held = [artifact for artifact in unread if artifact.startswith(prefix)]
            unsafe = [artifact for artifact in refused if artifact.startswith(prefix)]
            reason = (f"the lane's artifact {unsafe[0]} is left unread: {refused[unsafe[0]]}" if unsafe else
                      f"the lane ran, and its artifact {held[0]} holds no receipt" if held else
                      "no receipt: the lane did not run (an unavailable runner, a skipped prerequisite or a missing artifact)")
        elif len(entries) > 1:
            reason = f"{len(entries)} receipts: {[entry[0].name for entry in entries]}"
        else:
            evidence, receipt, refusals = entries[0]
            executed = set(receipt.get("executed", []))
            if (gap := identity_gap(receipt, expected)) is not None:
                reason = gap
            elif receipt.get("completion") != COMPLETED:
                reason = f"completion {receipt.get('completion')}"
            elif (refusals := rejudged(select, catalog, inventory, receipt, evidence, expected, ends - time.monotonic())
                  if refusals is None and (job not in tools or built(ends)) else refusals):
                reason = f"credit refused: {sorted({refusal['code'] for refusal in refusals})}"
            elif not receipt.get("executions"):
                reason = "zero executions"
            elif names is not None and executed != names:
                reason = f"executed {len(executed)} names, missing {sorted(names - executed)[:5]}, outside the domain {sorted(executed - names)[:5]}"
            elif count is not None and receipt.get("executions") != count:
                reason = f"{receipt.get('executions')} executions, declared {count}"
        entry = {"lane": name, "complete": reason is None, "reason": reason}
        if job == "quint":
            entry["blocked"] = quint_blocks(read_catalog())
        if len(entries) == 1:
            receipt = entries[0][1]
            entry.update(executions=receipt.get("executions"), executed=len(receipt.get("executed", [])),
                         artifact=entries[0][0].name)
        advisory = job in ADVISORY_JOBS and key in domains
        if advisory:
            entry["advisory"] = True
        complete &= reason is None or advisory
        lanes_out.append((key, entry))
    lanes_out = [entry for key, entry in sorted(lanes_out, key=lambda pair: (pair[0][0] or "", pair[0][1] or ""))]
    other.sort(key=lambda entry: entry["lane"])
    for job, reason in PENDING_JOBS.items():
        if not any(key[0] == job for key in found) and not (job == "barriers" and barred):
            lanes_out.append({"lane": job, "complete": False, "pending": True, "reason": reason})
    return complete, lanes_out, other


def aggregate_command(lanes, event, expected):
    select = load_select_tests()
    inventory = select.load_inventory(select.INVENTORY)
    complete, entries, other = aggregate(lanes, event, expected, inventory)
    lines = [f"### Rust gate evidence: {'complete' if complete else 'incomplete'} ({event})"]
    for entry in entries:
        if entry["complete"]:
            lines.append(f"- {entry['lane']}: {entry['executions']} executions over {entry['executed']} names, `{entry['artifact']}`")
        elif entry.get("pending"):
            lines.append(f"- {entry['lane']}: pending, no coverage credit, {entry['reason']}")
        elif entry.get("advisory"):
            lines.append(f"- {entry['lane']}: advisory, incomplete, {entry['reason']}")
        else:
            lines.append(f"- {entry['lane']}: incomplete, {entry['reason']}")
        lines.extend(blocked_lines(entry.get("blocked", {})))
    lines += [f"- `{item['lane']}`: attempt {item['attempt']}, kept and not read" for item in other]
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8", errors="backslashreplace") as summary:
            summary.write("\n".join(lines) + "\n")
    print("\n".join(lines), file=sys.stderr)
    refusals = [{"code": "incomplete", "record": entry["lane"], "reason": entry["reason"]}
                for entry in entries if not entry["complete"] and not entry.get("advisory") and not entry.get("pending")]
    return emit("aggregate", refusals, {"lanes": entries, "other_attempts": other, "event": event})


def emit(command, refusals, extra=None):
    code = REFUSED if refusals else ADMITTED
    print(json.dumps({"command": command, "code": code, "credited": code == ADMITTED, "refusals": refusals, **(extra or {})}, sort_keys=True))
    for refusal in refusals:
        print(f"verify-receipts: {refusal['code']}: {refusal['reason']}", file=sys.stderr)
    return code


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Admit obligation records and credit them from lane receipts.",
        formatter_class=partial(argparse.HelpFormatter, width=78),
    )
    parser.add_argument("command", choices=["admit", "receipt", "credit", "aggregate", "gate"])
    parser.add_argument("--lanes")
    parser.add_argument("--event")
    parser.add_argument("--action", default="")
    parser.add_argument("--run")
    parser.add_argument("--run-attempt")
    parser.add_argument("--job")
    parser.add_argument("--module")
    parser.add_argument("--evidence")
    parser.add_argument("--revision")
    parser.add_argument("--receipt")
    parser.add_argument("--read-only", action="store_true")
    parser.add_argument("--base")
    args = parser.parse_args(argv)
    if args.base is not None and args.command != "admit":
        parser.error("--base names the commit admit compares the catalog with")
    if args.command == "gate":
        try:
            return gate_command(args.event, args.action, os.environ["RESULTS"])
        except (KeyError, ValueError, AttributeError) as error:
            print(json.dumps({"command": "gate", "code": CRASHED, "credited": False, "refusals": [], "crash": f"{type(error).__name__}: {error}"}))
            return CRASHED
    if args.command == "aggregate":
        if args.lanes is None or args.event not in EVENT_HEAVY:
            parser.error(f"aggregate needs --lanes and --event, one of {sorted(EVENT_HEAVY)}")
        if not (args.revision and args.run and args.run_attempt):
            parser.error("aggregate needs the expected --revision, --run and --run-attempt")
        try:
            expected = {"revision": args.revision, "run": args.run, "attempt": args.run_attempt}
            return aggregate_command(Path(args.lanes), args.event, expected)
        except LANE_FAULTS as error:
            print(json.dumps({"command": "aggregate", "code": CRASHED, "credited": False, "refusals": [], "crash": f"{type(error).__name__}: {error}"}))
            return CRASHED
    if args.command != "admit" and (args.job is None or args.evidence is None):
        parser.error(f"{args.command} needs --job and --evidence")
    if args.job in ("loom", *PROFILED) and args.module is None:
        parser.error(f"the {args.job} job needs --module")
    refusal_types = LANE_FAULTS
    try:
        select = load_select_tests()
        refusal_types += (select.Refusal,)
        catalog = read_catalog()
        inventory = select.load_inventory(select.INVENTORY)
        admission, reported = [], []
        if args.command != "receipt":
            admission = admit(catalog, inventory, workflow_jobs(WORKFLOW.read_text()))
            census, reported = census_judgment(catalog, inventory)
            admission += census
        if args.command == "admit":
            intake, opened = intake_judgment(catalog, INTAKE)
            ratchet, listed = ratchet_judgment(catalog, CONTROL_LESS)
            contract, compared = contract_command(catalog, args.base)
            joined = saved_join_only(catalog)
            if joined:
                print(f"verify-receipts: {SAVED_JOIN_ONLY}: aggregation refuses the quint lane and credits none of its {len(joined)} "
                      "records, because the evidence-quint upload carries no shard run", file=sys.stderr)
            return emit("admit", admission + intake + ratchet + contract,
                        {"records": len(catalog.get("records", [])), "census_needs_kernel": reported,
                         "control_less": listed, SAVED_JOIN_ONLY: joined, **opened, **compared})
        revision = args.revision or git_revision()
        if args.read_only and not (args.command == "credit" and args.receipt):
            parser.error("--read-only judges an imported receipt: it needs credit --receipt")
        if not args.read_only:
            Path(args.evidence).mkdir(parents=True, exist_ok=True)
        imported, scanned, fallback = [], [], None
        guards = lane_guards()
        refusal_types += (guards.Refusal,)
        if Path(args.evidence).exists():
            guards.plain_tree(args.evidence, f"lane evidence {args.evidence!r}")
        if args.receipt:
            # The imported receipt may lie outside the evidence tree, so its own read refuses a link, a special file
            # and a file past the guard's byte limit before it parses.
            try:
                linked = stat.S_ISLNK(os.lstat(args.receipt).st_mode)
            except OSError as error:
                raise Crash(f"unreadable {args.receipt}: {error}") from error
            if linked:
                raise guards.Refusal(f"the imported receipt {args.receipt!r} is a symbolic link")
            try:
                receipt = json.loads(guards.read_file(args.receipt, "the imported receipt").decode("utf-8"))
            except (ValueError, RecursionError) as error:
                raise Crash(f"unreadable {args.receipt}: {error}") from error
            if (gap := receipt_shape_gap(receipt)) is not None:
                imported.append({"code": "unbound-input", "record": None, "reason": f"the imported receipt has no receipt's shape: {gap}"})
                receipt = {}
            if args.job == "barriers":
                _, scanned = barrier_judgment(Path(args.evidence), revision, receipt)
            elif args.job in LANE_EVIDENCE:
                if args.job in CHECKER_JOBS:
                    derived, reported = derive_checker_receipt(args.job, args.module, args.evidence, revision)
                    if not reported:
                        imported.append({"code": "unbound-input", "record": None, "reason": "report.json differs from the report derived from the evidence"})
                else:
                    derived = build_receipt(select, args.job, args.module, args.evidence, revision)
                if not same_json({k: v for k, v in receipt.items() if k != "ci"}, {k: v for k, v in derived.items() if k != "ci"}):
                    imported.append({"code": "unbound-input", "record": None, "reason": "the imported receipt differs from the receipt derived from the evidence"})
                if shaped := [name for name, value in receipt.items() if name in derived and value is not None
                              and derived[name] is not None and type(value) is not type(derived[name])]:
                    # The refusal keeps the import refused; the records are judged over the receipt the evidence derives.
                    imported.append({"code": "unbound-input", "record": None, "reason": f"the imported receipt's {shaped} have another shape than the derived receipt's"})
                    receipt = {**derived, "ci": dict_of(receipt.get("ci"))}
                fallback = {**derived, "ci": dict_of(receipt.get("ci"))} if imported else None
        elif args.job == "barriers":
            receipt, scanned = barrier_judgment(Path(args.evidence), revision)
            if (gap := receipt_shape_gap(receipt)) is not None:
                raise Crash(f"the receipt derived from the barrier lane's evidence: {gap}")
            guards.write_receipt(Path(args.evidence) / "receipt.json", json.dumps(receipt, indent=2, sort_keys=True) + "\n")
        else:
            receipt = build_receipt(select, args.job, args.module, args.evidence, revision)
            guards.write_receipt(Path(args.evidence) / "receipt.json", json.dumps(receipt, indent=2, sort_keys=True) + "\n")
        if args.command == "receipt":
            return emit("receipt", [], {"receipt": str(Path(args.evidence) / "receipt.json"), "completion": receipt["completion"]})
        if admission or args.job == "barriers":
            records, refusals = [], admission or scanned
        else:
            try:
                records, refusals = credit(catalog, receipt, args.job, args.module, revision, args.evidence, inventory)
            except LANE_FAULTS:
                # An imported receipt that already differs from the derived one and that credit cannot read, a null
                # nested member for one, is judged over the derived receipt, so the import stays one refusal.
                if not args.receipt or fallback is None:
                    raise
                records, refusals = credit(catalog, fallback, args.job, args.module, revision, args.evidence, inventory)
        refusals = imported + refusals
        extra = {
            "job": args.job, "module": args.module, "obligations": [r["id"] for r in records],
            "executions": receipt.get("executions"), "completion": receipt.get("completion"),
        }
        if args.job == "quint":
            extra["blocked"] = quint_blocks(catalog)
        if args.read_only:
            return emit("credit", refusals, extra)
        guards.write_receipt(Path(args.evidence) / "credit.json", json.dumps({"refusals": refusals, **extra}, indent=2, sort_keys=True) + "\n")
        lane = f"{args.job} {args.module}" if args.module else args.job
        verdict = f"credited {len(records)}" if not refusals else f"refused {' '.join(sorted({r['code'] for r in refusals}))}; {len(records)} judged"
        if os.environ.get("GITHUB_STEP_SUMMARY"):
            with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as summary:
                summary.write(f"- obligations for {lane}: {verdict}\n")
                summary.writelines(line + "\n" for line in blocked_lines(extra.get("blocked", {})))
        return emit("credit", refusals, extra)
    except refusal_types as error:
        print(json.dumps({"command": args.command, "code": CRASHED, "credited": False, "refusals": [], "crash": f"{type(error).__name__}: {error}"}))
        print(f"verify-receipts: crash: {error}", file=sys.stderr)
        return CRASHED


if __name__ == "__main__":
    sys.exit(main())
