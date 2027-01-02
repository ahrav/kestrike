# Simulation testing and findings

Apply this guide when you write or change a simulation profile or scripted
history, run or monitor a deterministic simulation campaign, triage one of its
results, report a finding from one, or add or change a kestrike
determinism-lint exception. The simulator exists to find safety and
correctness defects in the cache. Every finding you report carries a class,
the agreed property it was judged against, and replayable evidence.

## Determinism lint

The kestrike Clippy gate checks direct uses of the clocks, entropy sources,
threads, sockets and hash collections listed in `crates/kestrike/clippy.toml`.
Clippy matches each use against the listed paths. A use of another path to the
same source passes the gate: `SystemTime::elapsed` on `UNIX_EPOCH` reads the
wall clock and `TcpStream::connect_timeout` opens a socket.
The non-test build checks production code outside `bind`, `native`, `soak` and
`storage::device::spdk`. The `bind` exception also covers helpers called from
simulated code. The library test build and worker check listed methods in the
harness trees: `sim`, `oracle`, `net::world_tests` and the worker's cases. Those
two builds allow hash collections in the harness trees, except in
`sim::lint_tests::plants`. `net::takeover_history_tests::fleet` checks both
lists in both builds.
`sim::fork` and `sim::fork_tests` allow the method lint for the whole module;
other harness exceptions cover one site each. Other test-only code in those two
builds allows both lints, including simulation doubles such as
`storage::device::sim`. Each integration-test root checks both lists unless it
opts out. Give each exception a reason naming the seam or explaining why the use
lies outside simulation. For a listed use in simulated code with no confirmed
seam, [classify the finding](#classify-every-result) and obtain owner approval
before recording the open point in an exception. Fresh-process replay checks
determinism on the paths the worker runs with recovery helpers inline, and
with a store lane inline when a path starts one under the worker's flag.
Thread timing needs separate evidence.

## Classify every result

| Class | It is this when | Priority |
|---|---|---|
| Safety bug | The cache serves or publishes bytes other than the object's, loses an object it published or an upload whose publication it acknowledged, admits one wire identity twice, releases custody a device still holds, or crosses a session or owner isolation boundary. | Critical |
| Correctness bug | The cache breaks any other agreed property: an assertion in cache code fails, a frame states something false, a state machine reaches a state its invariant excludes, or a model invariant fails. | Critical |
| Minor bug | An agreed property breaks and the effect stays in a report counter, a diagnostic, a status more conservative than the contract states, a document or comment that misstates a contract the code keeps, or the test harness. | Normal; fix it |
| Availability or performance observation | Every agreed property holds, and the cache refuses, delays or spends more than it could: a typed refusal or a timeout inside the request's deadline, latency, memory, or repeated work. | The lead of the ticket decides |
| Design question | The cache does what its agreed contract says, and you propose a different contract. | The lead of the ticket decides |
| Harness result | The run ended `unsuccessful` or `inconclusive`, or the scenario's own goal or generator stopped it. | Fix when it costs coverage |

Classify a violation by the effect its replay shows. When the effects with
and without debug assertions fall in different rows, the earlier row of the
table sets the class. A campaign replay runs with debug assertions, so list
the effect without them under `Unknown` until a build without them shows it.
Report each class under its own name, so its priority is visible.

A profile that arms chaos points, such as `contended`, makes production
functions return rare outcomes at the seeded places
`crates/kestrike/src/sim/chaos.rs` catalogs. A finding from such a run
lists each point its bundle fired and states the production cause of each
fired outcome, the `cause` its catalog row names: a production path that
holds the same lock at that place, or other writers that win every
exchange the budget pays for. A fired `exchange-lost` counts each of
those exchanges as lost, so a one-thread run's lease report can show
failed credit exchanges.
Read a point's reached and fired counts from the finding's saved bundle
with `sim::chaos::census`, a `cfg(test)` function a library test build
reaches: load the bundle with `sim::trace::load` and pass the loaded
bundle's tape. Build that test from the source that built the bundle's
pinned worker, with the build-time checkout for a dirty build, since the
catalog and the choice layout are that source's; report counts read from
another checkout as unverified. A bundle that fails to load, or a census
that returns nothing, is unavailable evidence and not zero fires. Report
counts you did not read as unavailable. The counts
cover the tape the bundle holds: a bundle cut by a record cap or by a
panic ends before its run did, and a panic's bundle holds none of the
decisions of the turn that panicked. In that turn, a point may have fired
at each armed reach inside an action: a `Gate::try_lock` that read the word
open, a `Pool::capture_membership_lock` call, and, once per `update_after`
call, the last attempt, which its budget paid and its `next` admitted. These
are possible fires, not fires the tape records. State the causes before you
classify the finding. When production cannot return a fired
outcome at its place, the finding is a
harness result. A `contended` run whose one upload a
fired point refused issues no read. It finishes once the world drains and
ends unsuccessful under `the upload published`, which is the expected
ending of that run and is not a finding. An inconclusive `contended` run
is triaged as any other.

## An agreed property

A finding is a bug only when it breaks an agreed property. A property is
agreed when it existed before your finding in one of these places:

1. An obligation record in `verification/obligations.json`.
2. A rule text in `crates/kestrike/src/net/world_tests/narrate/rules.rs`
   that an existing profile or history already judges.
3. An invariant in the tracker spec for the feature or for
   the campaign.
4. An invariant a module's documentation states and its code asserts.
5. An invariant of a model under `tla/` or `quint/`.
6. The stated invariant or the disclosed behavior of a merged pull request.

Cite the place and the identifier. Search all six before you classify. A
merged pull request or a module's documentation that states the behavior you
observed makes that behavior the contract unless another of the six places
forbids it, and your finding is then an observation or a design question.

A bound, deadline or expectation that you introduce is a hypothesis. A run
that exceeds it is an observation until the lead of its ticket adopts the
bound as a property, with the reason in `docs/DECISIONS.md`. When two
sources disagree, such as a comment and a merged pull request's notes, or a
merged pull request's disclosure and an obligation record, report the
disagreement and classify the finding against the source that forbids the
behavior. The lead of the ticket decides which one holds, behind one read by
a reviewer of another model family, and records the reason. Correct the
other text in the same change; that correction is a minor bug fix.

## Write a profile or scripted history

- Start from one agreed property. Name it, with its citation, in the
  history's documentation.
- Judge through existing rule texts and cataloged bounds, such as a request's
  one deadline. A new rule text enters with the citation of the property it
  states and with its catalog line, in the same change. A check makes its
  text with `rule!`; a text that arrives at run time goes through
  `cataloged`.
- Keep premises apart from judgments. A premise that fails to form ends the
  run `Unsuccessful` under the premise's name. Read each premise from state
  that exists with and without the defect.
- Judge cumulative evidence when the property is about history: a count that
  stays unchanged, a collected outcome, a delivered frame.
- Add a sibling history that runs the same steps without the fault and
  passes. For a new check, add a control that fails through the named rule
  and list it in its family's control test, such as
  `every_incident_control_fails_through_its_named_check` for an incident.
  For a check that judges swept runs, declare the control beside its
  profile in the supervisor's `controls.rs`, sweep the profile, and confirm
  that `campaign sweep-status` lists the rule under `rules.caught`. A
  sweep takes the registered histories in turn, one batch in 16, and
  judges a control history by the failure its `Expect` declares. Sweep
  the control history by name and confirm that its rule is listed there
  too. Violation rules use their full catalog text; unsuccessful witnesses
  appear as printed by the summary, at most 41 bytes. An unsuccessful
  control history earns credit when its run completes unsuccessful and
  its printed witness equals a declaration shorter than 41 bytes.
- Run the history under a range of roots, 500 for a scripted history, and
  record the tally in the pull request. Pin two or three roots in a seeded
  test. A history whose ending changes with the root declares the premise
  that separates the endings, so each root ends as registered or
  `Unsuccessful` under that premise.
- Register the history and run the [commands](#commands).

## Run a campaign and triage

Follow `crates/campaign-supervisor/README.md`. Explore with `campaign sweep`,
then run `campaign confirm` on its root: each listed suspect of a profile
that is no control becomes a supervised job in `confirm/state`, which is
the `$STATE` of the commands below. Read a root first with
`campaign sweep-status --root "$ROOT" --summary`, which prints as text
lines the totals this section reads, among them the histories with no run
and each control with runs and none caught; the status without the flag
holds the entries each line counts. A sweep's `uncredited` counts are
`unsuccessful` and `inconclusive` runs; read them by the table, and admit
one of its `uncredited_runs` as a supervised job when you need its
bundle: `campaign admit` takes `--campaign` from the root's `campaign`
member, one `--set KEY=COUNT` for each pair of its `counts` member and
`--run` from `uncredited_runs`, as `sweep-status` prints them. A sweep also runs
its profiles' controls and takes the scripted histories its worker lists
in turn. A
history that expects a failure is a control there: a run of it that
passes is a suspect of class `control passed` under the history's name.
When its totals carry `alarm`, a control's plant
took effect and no check failed, or such a history passed. A passing run
of a pin, the history a row of the known-findings table names, shows that
the real defect did not reproduce under the suspect's seed: the row's fix merged
without retiring the pin, or the pin's ending changes with the root and
its premise is undeclared. Read it as one of those two causes, and not as
a check that let a planted defect through. Replay the suspect's seed as
[Replay a control run](#replay-a-control-run) directs. When the row's fix has merged and
the pin passes under root 3, the seed of the checks every history runs,
flip the pin to a pass and delete the row, and update any seeded test of
its family that pins it under other roots. When the fix has merged and
the pin still ends in its violation under root 3, keep the pin as
declared and examine that run as an incomplete fix or a second defect
under the row's issue. While the fix has not merged, the pin's ending
changes with the root: declare the premise that separates the endings, as
[Write a profile or scripted history](#write-a-profile-or-scripted-history)
directs. Before you
call a sweep's histories clean, compare `histories.ran` with
`histories.profiles` in `sweep-status`: a history with no run was not
reached, and its regression is unchecked in that root. When the missed control is `asserting`
and the archive's worker was built without debug assertions, rebuild the
archive and sweep a new root. Report any other missed control that is not
a passing pin as a candidate minor bug in the
harness, with the suspect's line from `suspects.jsonl`. Report
no pass of that sweep as evidence until the missed control is explained.
A control
run counted under `controls.no_effect` finished before its plant took
effect; it is no evidence about the checks either way. No alarm fires for
a control whose plant never takes effect, nor, in an archive whose worker
reports no plant effect, for a `cluster-` control the checks stop
catching, whose runs are counted under `controls.other`. Before you
report a sweep's `cluster-` passes as evidence, compare each `cluster-`
control's `caught` with its `runs` under `profiles` in `sweep-status`.
Report a `cluster-` control with runs and none caught as a candidate
minor bug in the harness, and give its run count. A `cluster-swarm-`
control's run can end with no effect with every check working, as on a
member of one owner, so a few such runs alone show no defect. A
`cluster-order-` control is caught only on a root whose run forms its
premise, about one run in 23 at depth 3 (13 of the roots 1 to 300 at
generator version 5 and the default counts; about one in a hundred, 3 of
those roots, at generator version 4), so give its run count and
report none caught as a candidate minor bug in the harness only from
about 1,000 finished runs at the default counts, a working value. Count
the no-effect endings the supervisor lists as uncredited, leave out runs
stopped at a `turns`, `same_time` or `no_progress` limit, and check the
sweep's count overrides first. A no-effect run of such a control shows neither
that the checks work nor that they missed a plant; a positive
`controls.missed` keeps its response at any run count.
When the totals carry `no_pass`, a listed profile had 64 runs or more and
none was counted under `pass` or `caught`. The entry shows that the
profile earned nothing; find the cause before you class it. Read the
profile's `uncredited` rules and its suspects. When the cache's behavior
keeps the scenario from completing, classify that behavior by
[the class table](#classify-every-result): a bug only when it breaks an
agreed property. When the profile, its generator, its goal or the root's
counts are the cause, it is a harness result.
When `unreached` lists an event, the checkpoint records zero covered passes
of that profile that reached it. Those passes give evidence only for events they reached.
Classify the entry as a harness result. Report the root's `counts` alongside
the entry. The [required-event table](../../crates/campaign-supervisor/src/campaign/seeds/required.rs)
was measured with `counts: {}`. An override can equal the default. The
gate applies to roots swept with either setting.

A positive `covered` with an empty `reached` map means every covered pass
reported unavailable coverage. A drawn pass creates the counter entries even
when all counts are zero. For mixed coverage, the checkpoint records the
covered-pass total and per-event totals. A `replay differs` suspect can also
carry the replay's summary. To inspect one execution, admit the same campaign,
profile and run number with the pinned archive and count overrides. Run
`campaign dispatch` against that state and archive. If the attempt passes,
read its `run.stdout` coverage line. It describes that execution.
If a cache change prevented the event, classify that behavior separately under [Classify every result](#classify-every-result).
Fix the generator or shape, or correct the required-event table
and cite the rate measured at the table's stated counts in the same change.
Keep the root's entry as the finding.
Sweep a new root only for a new build or a corrected table.

Before reporting passes for a recovery profile, check its `windows` totals
in `sweep-status`. An empty `windows` map means coverage is unknown.
A `windows_missing` entry is a harness result to explain: eligible runs
counted zero cuts under that stored name. Inspect or reproduce a contributing
run. Check its Skipped and Checked events. For an activation, use the cut
index into the recorded profile's ordered `Recovery::table` in
`crates/kestrike/src/sim/recovery.rs` from the source that built the
archive. For a dirty build, use the build-time checkout with its local changes.
If only the revision is available, report the comparison as unverified.
Compare the observed class and landing with that cut. In `drained_evidence`,
`yes` means the expected disposal disposition and zero pending commands;
`no` leaves the individual results unknown. Read the evidence code alongside
it. During reproduction, record the disposal return and the pending-command
count immediately afterward. Classify
an underlying failure when replay shows which agreed property broke.

The default `restarts=1` can leave later cuts at zero. Sweep a new root with
`--set restarts=20` to allow every built-in cut. With reported totals, a
profile absent from `windows_missing` has a positive count per stored planned
name. Limit the report to those names. In a root whose counts set `restarts`
to 20 or more, `no_window` lists the `windows_missing` entries of each profile
with 64 runs or more, and the sweep exits 1 while it holds one. Classify each
such entry as a `windows_missing` entry is classified, and report the root's
`counts` with it. `no_window` also lists a name whose total sums distinct
counted rows under a shortened name or `other`: `null` under the profile's
`windows_folded`, or, for a profile with no such record, `other` or a name of
251 escaped bytes or more. A name can be both at zero and folded. A folded
positive total shows neither a missed cut nor full coverage: read the full
names and counts from contributing runs with the pinned worker before you
report a gap, and state that one run gives that run's rows only.
See [Recovery crash windows](../../crates/campaign-supervisor/README.md#recovery-crash-windows)
for the evidence a cut requires.

Each `rules.scopes.<scope>.uncaught` list contains texts with zero catches
credited to that scope. Check the
scopes each run reaches: `boundary`, `world` and `cluster` for live runs,
`fleet` alone for the runs of a fleet profile, which the other checks do not
judge, and `history` and, when the history records rows, `oracle` for
histories.
A passing result records its observed outcome; only a caught control
shows that a check can reject its planted defect. Shared texts can be
credited to an earlier scope even when they appear in a later scope's
`uncaught` list. Once every history has a credited run, the status's
`unlisted_uncaught` names the uncaught texts outside the committed list
of texts a sweep may leave uncaught, as
[Rules in a sweep](../../crates/campaign-supervisor/README.md#rules-in-a-sweep)
describes. A text in the key is a catalog text outside that list that no
caught control run or failing history run of the root ended under. A
catch credits the text, not the check that raised it, and each text
counts under its first catalog scope. The key carries no verdict: the
sweep's exit code reads `alarm`, `no_pass`, `unreached` and `no_window`.
Its texts are coverage gaps of the root, which need no triage or
classification; a finding that names the same text is triaged as the
table below directs.
Read each result as follows.

| Result | Meaning | Action |
|---|---|---|
| `findings` holds an unresolved `verified` row of a `violation`, a crash (`panic` or `abort`) or a `watchdog` kind | Unclassified triage result. The row's kind decides by default whether it blocks release: a `violation`, `panic` or `abort` row does, and a `watchdog` row does not unless a `release-blocker` disposition makes it; read the row's `blocker`. `oom` is a finish class of an attempt and no finding kind: an attempt the memory limit ended leaves no findings row unless its bound evidence shows another failure, and that row is then read by its kind | Replay it on its pinned build, or rerun it when it retains no bundle, then reduce it, narrate it and classify it. A reduce of a cluster profile's bundle ends `unreducible`, since the worker reduces a mixed-world bundle alone; where the reduce reached the worker, the step's artifact record holds the worker's first line in its `reason`. A finding whose profile and key a row of `known` lists goes to that row's issue, as the paragraph on `known` below directs |
| `findings` holds a row with `held_code` `capture-missing` | An attempt whose non-pass outcome is not yet captured; the row blocks release | Rerun `campaign dispatch` and list the findings again. Read a row that turns `verified` by its class, as this section directs. Report a row that stays held as a capture hold, with its attempt id |
| `findings` holds a row with another `held_code` | The supervisor could not read or verify a record; the row blocks release | Report the row's `held` text and `held_code`, and repair the state that text names before you triage |
| `unsuccessful` | A premise or a coverage minimum was not reached | Harness result; record the profile and the rule |
| `inconclusive` | A turn, time or progress limit ended the run before its verdict, or the run counted no verdict for another cause, such as an oracle verdict, the recorder's cap or a pass that earned no credit | Harness result. For a limit, narrate the last progress and what the world waited for. For another cause, report the cause its summary names and the coverage left unjudged, as far as the replay shows them |
| `pass` | The checks completed with their witnesses | None |

```sh
campaign findings --state "$STATE"
campaign triage --state "$STATE" --from-run <finding> --step replay
env -i LD_LIBRARY_PATH="$ARCHIVE/lib" "$ARCHIVE/worker" \
  --narrate BUNDLE --output FAILURE --failure
env -i LD_LIBRARY_PATH="$ARCHIVE/lib" "$ARCHIVE/worker" \
  --narrate BUNDLE --output EVENTS --events --from N --to M
```

`$ARCHIVE` is the archive the finding's job pins. `BUNDLE` is the path
`triage --step replay` prints under `comparison.output`, where the
replay printed one: that bundle holds the replay's run, also where the
replay diverged. Where `comparison` or its `output` is null, as for a
replay whose worker a signal ended, narrate the bundle the finding's
attempt retained, and a finding that retained none has nothing to
narrate: read its worker streams. `--failure` narrates the failure of
the whole bundle, and `--events` with `--from` and `--to` the events of
that range. Each form writes a file that does not stand yet, so the two
take different names, and a bundle whose run reached no terminal gives
an incomplete narrative.

The table lists the results with a fixed reading. Examine any other result
once, such as a verified `engine` or `truncated` finding, a limit class, or a
profile that starts ending `inconclusive`, then classify it and state what
you could not determine.

A suspect under `known` in `sweep-status` is the finding of its row's
issue and needs no new triage, within the limits
[Known findings in a sweep](../../crates/campaign-supervisor/README.md#known-findings-in-a-sweep)
lists. Examine as new a row whose `suspects` per run of its profiles,
read from `runs` under `profiles`, rises well above its rate in earlier
roots of the same profiles and counts, and a suspect of
the row's rule whose profile and key no row lists under `keys`. Such a
suspect counts under `new_suspects`. Triage each suspect that
`new_suspects` counts as this section directs. `confirm` admits each
listed known suspect as it admits any other, and a job that fails records
its finding under `campaign findings`. A verified finding whose profile
and key a row lists under `keys` goes to that row's issue: report it
there. The match routes the finding by its signature alone. When the
replay shows another trigger or mechanism, classify the finding as new.

A simulation pass is evidence about the simulated device. Before you report
a pass as evidence about how the production driver or an EBS volume
behaves, read the differences table in
`crates/kestrike/src/storage/device/fidelity_tests.rs`. Each row states
one behavior in which the simulated device and the production driver
differ, and a pass on the simulated device, a campaign's or a disk
contract run's, shows nothing about a row's production side. A row's
treatment describes the disk contract, a shared test over any `Disk`
implementation: `Within` names how the contract runs over the
difference, and `Outside` names the condition that keeps it out of every
contract run. When a defect escaped simulation because the two devices
differ, add a row and a pin for each side in the fix's pull request. The
guard `every_listed_difference_is_pinned` checks each pin against the
obligation catalog, the test inventory and the hardware manifest, and names
what is missing. A reviewer of another model family than the author's
approves, in that pull request, each new or changed row whose treatment is
`Outside`.

### Replay a control run

A control or a failing history can also end in a `violation` other than
its declared one, or in a `panic`. Such a suspect raises no alarm, and
`confirm` refuses it, since campaign admission takes no control. Keep
its `suspects.jsonl` line. Copy `manifests/PROFILE.manifest` from the
sweep root to a directory outside it, change only its
`root` to the suspect's exact `seed`, and use the same pinned archive and
counts. Capture it with
`campaign sim run --archive DIR --manifest PATH --artifacts DIR`, then
replay the returned run directory with
`campaign sim replay --from-run DIR`. Keep the original evidence if
capture is incomplete or replay differs, and classify the observed effect
by [the class table](#classify-every-result).

### Score the planted defects

`verification/plants/` holds one directory a planted defect: `plant.patch`,
a diff against the head that restores a fixed defect or removes or narrows
one condition the head holds, and `plant.json`, which
names the fix, its regression test (`proof`), the profiles the run sweeps for
it, which the rule below selects (`expected`), and the cause of a miss
(`miss_cause`). A plant of a removed or narrowed condition says in `restores`
that it restores no fixed defect, takes the next free `row`, names in `fix`
the commit that the branch which added the plant was cut from, and takes a
test of the condition as its `proof`. A plant that restores a fixed defect
names in `fix` the commit of the fix. The
score counts both kinds in `n`. No crate compiles a plant. The runner refuses
a plant whose
files differ from the commit it scores. Commit the plants, then run the store
from a checkout of the head, with that head's `campaign` on `PATH` and the
checkout's `Cargo.lock` as the head tracks it, unchanged: the runner writes
that file into each worktree that holds none and refuses a worktree whose own
`Cargo.lock` differs from it:

```sh
bash scripts/tool.sh plant-runner
```

The work directory, by default under `$TMPDIR`, must lie outside the
checkout, on a mount `campaign` accepts (xfs, or ext4 with a journal), under
ancestors only you or root can write. Where `$TMPDIR` is unset or shared, as
`/tmp` is, the bare command is rejected: pass `--work DIR` or set `TMPDIR` to
such a directory. The runner runs on Linux alone and reads its umask from
`/proc/thread-self/status`. It starts each proof rerun as the tool
`reproduce-test` of its own image, `/proc/self/exe`, with the proof's
worktree as the tool's top and working directory. The
runner sweeps each plant's archive
in a scratch worktree and writes `target/plants/score.json`, which reads
"k of n plants at commit C". A run with `--plant` writes a score over the
selected plants and names them in its `settings`. A swept miss is one
sample: a rerun at the same commit builds another archive and sweeps other
seeds, and the work directory the run prints holds the archives and roots
that replay it. A plant with no expected profile is missed with no sweep, on
its `miss_cause` alone. `bash scripts/tool.sh plant-runner --help` gives each
result, the score's fields and the exit codes. Before you push a change to the
tool or to the library modules under `crates/kestrike-tools/src/plants/`, run
those modules' unit tests with the unit tests of
`crates/kestrike-tools/src/process.rs`, then the tool's cases with the case of
`crates/kestrike-tools/tests/ignored_sigchld.rs`:

```sh
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test -p kestrike-tools --lib -- plants:: process::
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test -p kestrike-tools --test tools -- plant_runner:: ignored_sigchld::
```

These two runs are the base selection. Add the tests of every other module
whose callers the change reaches, as `AGENTS.md` directs. A change of
`crates/kestrike-tools/src/plants/roots.rs` or of `plants_due` in
`scripts/rust-lane.sh` reaches the selection rule's cases, which run on Linux:

```sh
CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test -p kestrike-tools --test tools -- plants_due::
```

The lane `plants` of `scripts/rust-lane.sh` makes that run and judges its
score. From the top of a checkout of the head, with `STABLE` set to the
stable toolchain that `.github/workflows/agent-checks.yml` pins:

```sh
bash scripts/rust-lane.sh plants [ID...]
```

It builds the head's `campaign`, runs the runner (`bash scripts/tool.sh
plant-runner`) over the store, or over
the plants named to it, and writes the runner's output, its exit and the
score into `EVIDENCE`. The runner gets a copy of that binary, in a directory
the lane makes for the run under `RUNNER_TEMP`, `TMPDIR` or `/tmp` and
removes behind the runner, at a stop of the lane or where the copy fails: every plants lane of one user on one host builds
in one target cache, so a second lane's build replaces the cache's binary
and leaves the first run's copy as it was. That directory must lie where
programs run: the runner rejects a copy on a filesystem mounted `noexec` at
its start, ahead of any worktree, with exit 2 and `no campaign binary at`
the copy's path. Behind the runner the lane starts the tool's judge (`bash
scripts/tool.sh plant-runner judge`) on the score, the runner's exit and
the work directory the runner names on its error output, in the first line
there that starts with `work: `. A work directory whose path holds a line
feed or bytes outside UTF-8 reaches the judge altered, so the judge reads no
record there and the lane is red.
The lane is green when the score names the checkout's
`HEAD` and holds exactly the selected plants, a plant named twice counting
once, each proof exits 0 on the head
and 1 on its plant, each plant is `caught` or is `missed` with the
`miss_cause` its record declares, and the runner exits 0. The judge reads
each proof's two exits from the record that the tool `reproduce-test`
wrote for each rerun under the work directory,
`artifact.json`: the score names that file and the SHA-256 of its bytes in
`proof_logs`, and the lane is red where a named record is missing, has other
bytes, states another exit than the score's `proof_exits`, or is the record of
another package, test, target or revision than the plant's proof at the score's
commit. The runner writes those names and digests itself, so the lane
catches a run that sums its reruns up wrongly and credits a run that writes
false records; `bash scripts/tool.sh plant-runner judge --help` states the
rule whole. A miss with its
declared cause therefore keeps the lane green, and the summary names it: the
heading of a credited summary carries the tally, as `credited, 0 of 9
caught, 9 missed with their declared cause`.
`PLANTS_WORKERS` sets the sweep's workers, by default one a processor up to
the runner's 28, and `PLANTS_WORK` names the runner's work directory. The
lane credits no record of `verification/obligations.json`.

No workflow job runs this lane, on a pull request, on a push or at night,
and no hook does: on a worker of 8 processors the run of the nine plants
took 52 minutes, 16 of them the proofs' reruns. The check that keeps a
stored patch applying reads no proof, so this lane's run is the one place
where a proof shows red on its plant. The lane's selection rule names the
changes it covers:

```sh
bash scripts/rust-lane.sh plants-due [BASE]
```

That command reads the change from the merge base of `BASE`, by default
`origin/main`, to `HEAD` and prints the lane command that covers it, with
each plant's name quoted for the shell. Set `STABLE` for it as for the lane
`plants`: the command asks rustup for that toolchain's Cargo by its path
(`rustup which --toolchain "$STABLE" cargo`) and hands the path to the tool,
which starts that file and searches no `PATH` for the roots of the crate's
test targets. With `STABLE` unset, or where rustup names no such Cargo, the
command asks none, and each plant with a `target` is due for every change. It reads the
proofs' paths from the checkout's files and the change list from
`BASE...HEAD`, so it reads a clean checkout as the change stands. A change
to the runner, the tool `plant-runner` of the tools crate
(`crates/kestrike-tools/src/plants/`, `crates/kestrike-tools/src/plants_tests.rs`,
`crates/kestrike-tools/src/tools/plant_runner/`), to its cases
(`crates/kestrike-tools/tests/plant_runner/`), to the
`Cargo.lock` at the checkout's top, which every tree the runner reruns a
proof or builds an archive in holds as the head tracks it, or to a file of
the store outside a plant's directory makes the whole store due; the modules
of the tools crate that the runner shares with other tools stand outside
the rule. So does a
changed path of fewer than four parts under the store, one the checkout
holds or one the change removed: a plant's files lie four parts deep, so
such a path is the store's own or one directly under it. So does a
file removed from a directory of the store that the checkout still holds
without its `plant.json`, or a change in a directory whose `plant.json` the
command cannot read: the runner rejects such a store. A record that does
not parse, one nested past the interpreter's depth among them, is left out
of the store the command reads: a change of that record makes the whole
store due, and a change that leaves it as it is does not name its plant.
The runner refuses a store that holds such a record, whichever plants the
run names, with exit 2 and `plant.json is unreadable`. A change
under a plant's directory, to a file its record names in `files`, or to the
file that holds its proof makes that plant due. A record names its proof by
test ID and no file, so the command takes the proof's file from the ID: the
file that the module walk of `crates/kestrike-tools/src/verify_receipts/module_walk.rs` reaches for the ID's
module path from the root of the proof's test target, through each `mod`
declaration and each `#[path]` attribute, as the compiler looks a module up.
A record without a `target` walks from the library's root of `kestrike`. A
record with one walks from that target's root as Cargo names it. The command
starts the tool `bash scripts/tool.sh plant-runner roots` in the checkout and,
where the change touches the crate, in the merge base's tree, and the tool
asks `cargo metadata --no-deps` for the crate's test targets;
`bash scripts/tool.sh plant-runner roots --help` states the answer's form.
Cargo therefore decides every spelling of the manifest: a `path` in each
string form and behind each key form, an inline table, and, for a table
without `path` or a target without a table, the one default root Cargo finds.
A change of that root file makes the plant due, under the path Cargo names in
the merge base as under the one it names in the checkout, inside
`crates/kestrike/` or outside it. So does every change of
`crates/kestrike/Cargo.toml`: Cargo's answer carries a target's root and
leaves out keys of its table, `harness` among them, so the command takes a
change of the file as a change of every target. The walk starts at a root
that is a regular file of the tree and that the path Cargo names resolves to.
Where the tool gives no answer for the checkout, every changed path makes
each plant with a `target` due, and the plant's line names those paths:
`STABLE` is unset or names a toolchain rustup does not hold, the launcher or
Cargo cannot be started, the host is not Linux, where the tool exits 2, or
Cargo refuses the checkout's manifest or the manifest of another member of
the workspace. Every other state without a start leaves the target undecided,
and every change under `crates/kestrike/` then makes its plant due:

- the tool gives no answer for the merge base's tree, as where Cargo refuses
  that tree's manifest;
- Cargo lists no test target of that name, which is also its answer for a
  table without `path` that has two default roots or none;
- the root is a link, lies behind a directory that is a link, lies outside
  the tree, or is a directory or absent;
- the record's `target` is neither a string nor null.

A record with a `target` whose proof the walk reaches in neither tree is due
for every such change too. A record whose `target` is null reads as a record
without one; the runner refuses a record whose `target` is present and no
string, null among them. The merge base's tree is the archive of
`crates/kestrike` alone, in which the crate is its own workspace: a manifest
that takes a key from the workspace's root, as `edition.workspace = true`
does, is refused there, and a root outside the crate is absent there, so
each leaves the target undecided for a change under the crate. The command
starts the tool at the checkout's top for both trees, and the tool gives
Cargo the tree as `CARGO_HOME`. Cargo ends its search for a workspace root at
its home, so a `Cargo.toml` above the checkout or above the temporary
directory changes no answer. Cargo and rustup read their configuration and
toolchain files from the checkout's top and the directories above it, as
every Cargo call made there does, and none from the directories above the
merge base's tree; Cargo reads a `config.toml` at a tree's top as its home's
configuration. The launcher builds the tools crate
on a checkout's first call, which took 104 s on a host of 64 processors, and
each later call starts the built tool. The plant's line says
`Cargo names no root file for the test target`, with the target as JSON text,
only where no changed path names the plant: where the change holds a file
under the plant's directory, one its record names in `files`, its proof's
file, its target's root or the crate's manifest, the line names those changed
paths in place of that sentence. A record with a `target`
is due by its target's walk alone, so a change of the library's root that
leaves the target's root and files as they are makes its plant not due. The walk follows the first
route to the proof's module. It skips a module under `#[cfg(any())]` or
`#[cfg(false)]` and weighs no other `cfg` on the way, so a change of a
condition, of another file that a `cfg_attr` gives a module as its `path`,
or of a file that supplies a test through `include!` makes a plant due by
the rules above alone: where the changed file is the proof's file, the
target's root or one the record names in `files`, or where the change puts
a module on the proof's route under `#[cfg(any())]` or `#[cfg(false)]`, so
that the walk no longer reaches the proof. Where the
change touches that crate, the command also walks the merge base's tree:
a removed proof file makes its plant due, and so does a changed declaration
that moves the proof's module to another file or cuts it off. A file the
proof draws on beside its own, such as a fixture another module holds, is
selected only where `files` names it. One limit of the root's reading stays:
a root that is a link, or lies behind one, and whose file lies outside
`crates/kestrike/` is undecided, so a change of that file that touches
nothing under the crate does not name the plant. One limit of the merge
base's tree stands beside it: that tree holds no link outside `src`, so a
default root that is a link at the merge base is absent from it, and where
the merge base holds two default roots, one of them such a link, and the
change removes the link, the target reads as decided in both trees. The
command writes that tree from the names Git lists for the merge base, each
file and link by its last name inside the directory that holds it, and ends
the run with the reason on standard error, the lane's error line and no
verdict where a name has an empty, `.` or `..` component, where a name is
listed twice or below a file or a link, and where a link under `src` is
absolute or leaves the tree, by its text or through another link. A walk
that starts at a target's root reads files of the tree, so a proof module
outside the crate, behind a root outside it, is found; a walk from the
library's roots reads files of the crate alone. The changed paths are read
from Git as bytes, so a path with a carriage return in its name is matched as
it stands. A launcher that cannot be started at all, or a reply of the tool
at exit 0 that is no such object, ends the run with the lane's error line and
no verdict.

Before you add a plant, show that its `proof` exits 0 on the head and 1 on the
plant, with a Cargo target directory of each tree's own:

```sh
bash scripts/tool.sh reproduce-test --package kestrike --target lib --test PROOF --attempts 1
```

`PROOF` is the plant's `proof`. A proof that builds in another test target of
`kestrike` than the library's takes that target's name in the place of
`lib`, and the plant's record holds it as `target`: the unit tests of
`failover` build in `failover_unit`, but for those of the modules that define
their own `unit_test!`, those of `host` in `failover_unit` too, with no such
module, those of `storage` in `storage_unit`, but for those of
the 42 modules a lane names in the library's target, which define their own,
those of the trees `batch`, `cell` and `gated` below
`storage/device/spdk/hardware_tests/` in `cell_unit`, but for the ignored
commands that stand directly in the modules of those trees that define
their own (a module declared above such a module's `unit_test!`, as
`cell::binding::kinds::tests` and `cell::measure::recovery_tests` are,
builds in `cell_unit`),
and those of `net` in `net_unit`, but for the modules
`net/mod.rs` declares above its `unit_test!` and those of `body_check`,
`client`, `owner`, `takeover_history_tests::preserve_replay` and its sibling
`join_replay`, which define
their own and keep their tests in the library's
target. The library's executable does
not list such a test, and the tool rejects an ID its target does not list
(exit 2), which leaves the plant with no verdict;
`bash scripts/tool.sh select-tests check` holds each stored plant to the
target its proof builds in. On the plant it must exit 1 through the
regression's own assertion: name that assertion from the planted attempt's
output, since a fixture panic or an earlier guard also exits 1. The runner
reruns that command at the scored head, on the head and on each plant that
applies, before it builds the plant's archive. Both reruns start the
runner's own image as that tool, which a patch of the tree leaves as it is,
and the runner reads the verdict by its own texts. The tool gives Cargo
`--locked`, so a rerun in a tree that holds the run's `Cargo.lock`, where
that lock does not satisfy the tree's manifests, ends with exit 2; a tree
without the run's lock is the runner's own check, below. A
rerun counts when it exits 0 or 1, the last line of its output opens with
the verdict of that exit,
`not reproduced` or `reproduced`, and leaves the run's `Cargo.lock` in the
tree as it was. Any other ending on either the head or the plant leaves the
plant with no verdict. So does an apply or a reset that fails in the proof's
worktree, or a rerun that changes the `Cargo.lock`, for that plant and each
later one; the lockfile is checked after a rerun whose output is UTF-8 text,
so one that prints no UTF-8 text leaves its own plant with no verdict and
the next rerun on the head still starts. The runner reads the tree's root
`Cargo.lock` once a plant's patch is applied there. Where the tree then lacks
the run's bytes, because the patch changes the `Cargo.lock` the head tracks or
an earlier rerun that printed no UTF-8 text changed an untracked one, that
plant has no verdict with the reason of a patch that changes the lock, the
runner skips the plant's own rerun and resets the tree, and once the reset
succeeds it judges the next plant. When both reruns count, the plant is live only when its proof
exits 0 on the head and 1 on the plant; the runner then builds its archive.
Any other pair of exits makes the plant `not live`: `n` does not count it,
the score names it under `not_live`, and the run exits 3. The runner removes
no plant. Name each `not live` plant in the pull request that changes the
store, and in that pull request repair its patch or remove its directory
from the store.

A stored patch names lines of the planted file as context, so a change that
rewrites one of them leaves the patch `does not apply`, and the runner reruns
no proof on it. The case `each_stored_plant_applies_to_the_checkout_s_files`
of the tools crate (`crates/kestrike-tools/tests/plant_runner/stored.rs`),
which the workspace lane runs with the workspace's tests, fails on such a
patch and names its plant. In the change that
rewrote the line, make the patch anew: restore the defect in the file as it
stands, write that `git diff` to `plant.patch`, and show the proof's two
exits as for a new plant.

Start a plant's scratch traces from the cluster profiles for a plant under
`net/`, from `upload`, `faulted` and the cluster profiles for one under
`storage/`, and from the fleet profile
([Sweep a fleet scenario](#sweep-a-fleet-scenario)) for one in a file that
the fleet world alone runs, as `crates/kestrike/src/failover/reconcile.rs`
is. List in `expected` each traced profile one of whose runs executes
a planted line, as a scratch trace at that line shows, and no other profile,
with one exception. Leave out a profile with no passing run on the unpatched
head at the default counts, such as `cluster-long`, when other expected
profiles remain, and give the reason in the evidence sentence or, where the
plant's `miss_cause` is `null`, in the decision entry of the change that
made it so. An `expected` entry is a traced profile, a scripted history's
among them. The runner does not
sweep the head: a `no_pass` in the planted sweep blocks a miss, and a plant
that lets such a profile pass could still miss. A scripted history that
passes on the head and fails on the plant through the rule it judges enters
`expected` by its name beside those profiles: `campaign sweep` takes a
history's name as a profile's, and the runner counts a catch only for a
suspect of a name `expected` holds. Show the history's two endings as the
proof's two exits are shown, each tree with a Cargo target directory of its
own, and name the rule the planted run ends in. A plant that such a history
catches holds a `miss_cause` of `null`. Give a plant that sweeps miss
a `miss_cause` with one sentence of evidence and one of these causes:

- `environment`: the planted file lies in code that no profile, control or
  history a sweep schedules runs. Name in the evidence any worker case outside
  the sweep, such as an ignored long-run case, that runs it.
- `workload`: profiles run the planted file and no run reaches the planted
  line or state.
- `ordering`: runs reach the planted code and the defect needs an order of
  events no run took.
- `property`: runs execute the defect and no rule judges its effect.

The runner checks that the cause is one of these words and that the evidence
is there; the evidence carries its meaning. When a confirmed suspect's seed
also fails on the unpatched head, the plant's record lists it under
`head_failures`, beside a catch too, and a plant without a catch ends with no
verdict. A suspect whose profile, run and seed also have a `replay differs`
line in the root gives no catch, since its seed does not determine its run;
it leaves the plant with no verdict unless another suspect's seed catches.
A confirmed `panic` in a test source catches no plant, whether its seed
passes on the unpatched head or not. The runner reads a test source from the
path in the panic's key alone: the text behind `panic: ` up to its first
`:`, split at `/`, is a test source where a directory is `tests` or ends
`_tests`, or where the file is `tests.rs` or ends `_tests.rs`, a directory
above the checkout included. Where such a panic's seed
passes on the head, the plant has no verdict unless a `violation` or a panic
whose key names no test source catches; a key that holds no path, such as
`panic: an unknown location` or `other`, names no test source. With no
differing or possibly unlisted replay, failing seed or unchecked seed of any
confirmed suspect,
whatever its place in the list, the reason names the first such panic in
`suspects.jsonl`. A panic inside an
inline test module of a production file stands at a production path and
catches, as does one in a file compiled for tests alone when no directory or
file in the path its key records is a test name, such as
`panic: crates/kestrike/src/storage/owner_fixture.rs:482:10`, and a
check of a history, an oracle or the harness that fires as a
panic in a test-named source catches nothing.
The sweep lists the first eight suspects of a key and counts the rest. When
a profile's status counts more suspects than the list holds under a `replay
differs` key or under `other`, gives no count by key, or gives one that does
not sum to its suspects or counts fewer under a key than the list holds, a
differing replay of any of its runs may be unlisted, so no suspect of that
profile gives a catch. Classify each such suspect by
[the class table](#classify-every-result) before you report it.

## The takeover histories

`net::takeover_history_tests` records histories of one shard across host loss
and judges each with the history oracle. The Quint guide's section
[Outcome witnesses through the implementation](../../quint/README.md#outcome-witnesses-through-the-implementation)
names the model cases that these histories reach and describes what their
tenures share: the reservation table, the Report table and the serving clocks.

**The tenures.** Tenure A publishes objects whose bytes the oracle generates,
captures them and writes its checkpoint through its own unit commands. The test
drives each of these steps, and A's volume drops with no quiesce. A successor
runs `Takeover::run` over the store double and a scripted reservation card,
attaches the same media with the capability it reached, and serves a client
through `Owner::poll`. The reconciler's own steps attach, enroll and designate a
fresh host. In a suffix history (`suffixed`) the tenure before A is the one that
captures, and its suffix holds one block, which the test places on the media. A,
the owner that the record then names, runs no volume: the test records A's
suffix through `checkpoint::reserve_unbound`, appends the removal records to a
bare `SuffixLog`, and copies the sealed blocks to the media where the history
says that they landed.

**The fence.** Once a takeover's preempt has removed a tenure's registration, a
script of the harness completes each read and write that the tenure's device has
not executed with Reservation Conflict. The controls that let such a write land
clear the script. A command that the device executed ahead of the preempt keeps
its bytes. Where a test goes on stepping a tenure behind a preempt, it first
asserts that no command waits on that tenure's device; the Quint guide's section
names the two exceptions and the premise that the script supplies there. The
held-write histories (`held_write`) kill an owner and never step it again. In
their held arms a write whose completion has not been posted ends with the drop
of the owner's device, and the script plays no part in it. Their obligation
records name END-foreign and NEW-EXCLUSION as external assumptions of the
product's fence and END-self as one of the preservation model alone, which
[the storage assumptions](../storage-assumptions.md) record as measured false on
`io2`. The held-write histories exercise none of the three.

**Damage.** A damage row comes from the test's injector alone, and it names the
device unit that the test changed or the whole volume. A successor's report of
what it lost excuses nothing. A bootstrap read that the harness answers with
success and other bytes (`Lie`) is such a fault with the media unchanged: its row
names the unit that the read lied about and stands behind the activation of the
tenure that took the lie, so it excuses no loss of an earlier tenure. Where a
load refuses a whole cut on a damaged journal history, a refusal row for each
journal block that the load read and a recorded fault names excuses the members
of that cut (`report_match::Load::refused_on` states the conditions).

**The judges.** `World::judged` runs four judgments in this order, and its
documentation states what each returns and where it panics:

1. The client's acceptances over the whole history (`check_clients`), since the
   route's high-water spans every key of the shard.
2. The oracle's preservation rule over each group of at most `MAX_KEYS` objects
   (`World::key_groups`): each member of a retained set is served or lies on
   damage that a row records. A row that names no object stands in every group.
3. The ownership monitor over the steps that the volume's tenures emitted
   (`World::ownership`).
4. The two legs of `report_match`, which hold each load's own report to the
   rows: its `installed` count to the restores, and its `failed_units` to the
   damaged units that the load read.

`World::judged_history` runs the first two alone, and `World::judged_group` the
second over one group, so a history judged by either is held to no monitor and
to no leg. A published cut whose entries were its tenure's at no point of its
pass joins `World::off_walk`, which the fleet's retention check reads and
`World::judged` does not.

## The fleet world

`net::takeover_history_tests::fleet` runs several shards on several hosts
over the production host agent, owner processes, serving duties and zone
loop, with doubles for the store, the devices and the control plane. Every
tenure's serving duties hold a capture policy and a roll cap, as a deployed
owner's do (`Fleet::duties_of`); `Scenario::ColdFallback` names its faulted
cell in `Fleet::plain` for the cells `Intact` and `Damaged`, and a case that
needs an owner with neither names its cell there. A
scenario is a fault script and the outcome it requires, and
`fleet::catalog` lists, with that outcome, the scenarios `catalog::catalog`
names and each cell of the crash, replacement, unknown-reply, restart,
takeover and successive-owner cell tables. The other scenarios of
`hosts::Scenario` run on their own tests: the drawn cycles, the deploy waves
and their cases, the planned handoffs and their fault cells, `UnknownBump`,
`Forged`, `ForeignAttach`, `RecordNamespace`, `SharedStall`, `EarlierFormat`,
`ColdFallback`, `Reaches`, `SingleLoss` and the two
reconciler-read scenarios. A legal scenario requires credit `pass`: every fleet check the
scenario judges passes and every witness `hosts::expected` names is reached.
A hostile scenario runs under a profile whose episodes break a premise of the
fleet's rules; its line names that profile, and it never counts as a legal
pass. A new scenario takes a catalog entry in `catalog::catalog`, a root-1
test on the fast tier and its members in the `fleet-scenarios` row of
`scripts/test-inventory.json`, with the verdicts it judges and the names of
the situations it requires in the row's `judged` table, in a group with the
scenarios that judge the same verdicts and require the same names, or, for a
hostile entry, its profile, the verdicts it judges, its credit and the names
of the situations it requires in the row's `hostile` table. The row's member
expression follows from those two tables and the row's members: it holds one
form for each group and one for each hostile entry, and the case
`the_member_expression_is_the_text_the_row_s_tables_give` of the selector's
samples forms the text from the row and fails on a committed text that
differs, so a change of a table takes the text that the case gives. The
verdict that carries a hostile entry's `FAIL` credit stands in `FAILED` of
`crates/kestrike-tools/src/selector/samples.rs`, since the table names none;
the catalog is kept by hand, so a
scenario with no entry runs in no scheduled member. The entry also changes
the row's `witnesses`: the run counts of the count line, the name of each new
situation in the situations line, and the count of the digest line.
`crates/kestrike-tools/src/selector/samples.rs` derives the row's sample
run lines, count line, situations line, digest rows and digests line from the row: a run line with the
names its scenario's list holds, the situations line with each name
counted once for each run line that names it, and one digest row for each
scenario the members name and for the drawn cycles, as the lane's own process prints it and under the label of each of the two fresh processes.
Its sample run files each line under the test that prints it. The names of the hostile entries stand in a
list ahead of the member expression's legal forms, which the fleet's case
`the_inventory_rows_list_the_pinned_runs_and_the_swept_roots` reads from the
text and holds to the catalog's entries of another required outcome than
pass. The lane's judges are
functions of the selector library: `judge_fleet_scenarios` of
`crates/kestrike-tools/src/selector/fleet_scenarios.rs` for the
`fleet-scenarios` row, and `judge_fleet_cycles` and `judge_fleet_cycle_set` of
`crates/kestrike-tools/src/selector/rows.rs` for the `fleet-cycles` row and
the rows that `FLEET_CYCLE_SETS` names.
`judge_fleet_scenarios` credits a member line only when it names the
verdicts the `judged` table holds for its scenario, in their order, each
with the word `pass`, requires as many situations as that table names for
its scenario and reaches each, and a hostile line only when its credit
equals the `hostile` table's, it requires as many situations as that table
names for its scenario and reaches each, it names
the verdicts that table holds for its scenario, in their order, each with
its word, and the first verdict it fails reads its credit; a credit that
names a failure needs such a verdict on the line.
A member line names the situations its run reached, in brackets behind its
two counts and in the order `hosts::situations` gives them, as
`situations 2 of 2 [final-status-handed-over, supervised-restart-served]`,
and a run that reached none prints `[]` (`catalog::line`). The judge credits
a line only when it names as many situations as it counts reached and each
name is one that the row's table names for its scenario, none more often
than the table names it. Two runs that exchange what they reached at equal
counts therefore block the row, each by the names its scenario does not
require. The judge holds no order of the names. A line that holds its
counts and no bracketed field is outside the form
the judge reads; a line otherwise in the form whose brackets hold fewer names than it counts
reached is in the form and is refused on that count. A run of the lane that a worker printed before its lines
carried the bracketed field holds lines without it alone, and the judge reads that run
as not judged: each member line counts as a scenario line outside the form,
no run line stands behind the count line or the situations line, and the row
is blocked. A stored output of such a run earns no credit under this judge,
and no stored record is rewritten for it.
`judge_fleet_cycles` reads no table: the `fleet-cycles` row's member
expression holds a root line's verdicts in their order with every
situation reached, and the judge credits such a line only in the form of a
passing legal run. Each of these two judges credits a closing line only
when it stands once and its totals agree with the run lines. The situations
line of the `fleet-scenarios` row is judged name by name from the run lines:
the line holds each name that a run line names once, with the count of the
places in which the run lines name it, and no other
name, so a count moved from one name to another at an unchanged sum blocks
the row; a run line that names one situation twice adds two.
The inventory's schema rule refuses a row whose table holds a count
or another value in the place of a scenario's names. The digests line
credits nothing by itself: where it stands, the judge requires, on the root
the line names, one digest row for each scenario the row's members name and
one for the drawn cycles from the lane's own process, which prints them in
`fleet::every_scenario_reports_its_root_1_digest`, and from each of the two
fresh processes, whose rows `fleet::every_scenario_passes_on_roots_1_to_16`
prints under the labels `process 1` and `process 2`. Each fresh process's row
holds the value of the lane's own and the line counts one process's rows, so
a row that is missing, repeated or changed, a row under another label, of
another scenario or root, or outside the form blocks the row. The judge
reads each line from the test that printed it. The run lines, the count
line, the situations line, the rows under a label and the digests line count
from `fleet::every_scenario_passes_on_roots_1_to_16` alone, and the rows
with no label from `fleet::every_scenario_reports_its_root_1_digest` alone.
A line of one of those kinds in the output of another test that the row
lists counts for no other rule of this judge, and the judge gives one
reason for each pair of such a test and the test whose lines it printed,
with their count, which blocks the row. Both tests may pass in such a
run, and the row's witnesses and member expression, which search the joined
lines of the row's tests, still hold: a digests line in the digest case's
output meets its witness, and the judge reads no digests line. A digest row
holds its form from its own first character to its line's end in the text
the judge is given, on a line of its own and behind the `... ` of a test's
start line alike: the judge reads the row untrimmed where that text of it,
once it is stripped, begins as a row of the test that printed it begins, so
a row with a blank ahead of it or behind it is outside the
form, and so is one whose process label or root holds a leading zero, as
`process 02` or `root 01`, since the worker prints each as a plain decimal
number; a text of the other test's beginning is not held to the form there,
and the judge refuses it as a line of the other test's by the same text. The
judge compares a row as the selector's reader gives the run: with a
terminal's colour sequences taken out, and split at every line break that
the reader knows. That is not the worker's own comparison, which reads its
lines as the process printed them.
Its value is the run's credit word as the worker
writes it, `; digest ` and the 64 lower-case hexadecimal digits of the
report's hash, and a row with another value is outside the form, so three
equal rows of a scenario that hold no digest block the row. Each process's
rows stand in the order of the row's members, the drawn cycles last, which
is the catalog's order that the worker prints them in and compares a fresh
process's rows by: two rows of one process in each other's places block the
row. A carriage return ends a line as a line feed does, so a run with either
line ending gives the judge the same rows. The lane's own
row carries the credit its scenario requires, the `credit` of the scenario's
entry in the `hostile` table and `pass` for a scenario without an entry and
for the drawn cycles, so three equal rows that report a failed or an
incomplete run block the row as well. A
scenario line or a cycles root line outside the form
the judge reads blocks its row. The cycles' census is credited only when it reads both
required sites covered and lists no gap, as the row's census witness states; the named counts of
the drawn kinds are each at least 1 and are
judged by their sum and by the bounds the draw gives: no zone loss and no
volume loss more often than the runs, no control-plane outage more often
than two a run, and a host's loss, pause and isolation, a device stall, a
restart with an unknown bump reply and a released volume's loss together no
more often than six a run, one for each host that owns a shard at boot, on a
line whose sum stands. On such a line the kinds that crash hosts, each
counted once for each host that a round of it crashes, one for a restart or
a loss of a host and six for a zone's loss, count the crashes of the closing
line, which the worker sums from the runs it credited; a closing line that
names no crashes blocks the row there too. The worker adds the composed line
up from each run's drawn kinds and no run line names them. The judge holds
each kind at 1 or more, the sum, the three bounds, the joint bound and the
crashes: the row credits that each kind was reached, and not how the rounds
split among the kinds inside those bounds. The named counts of the situations line are each at
least 1 and are judged by name. The root lines of the rows that `FLEET_CYCLE_SETS`
names hold `credit pass` and their row's counts, with no verdict and no
count of situations; the next paragraph states the rule of
`judge_fleet_cycle_set` with those rows.

Every other row of more than one test names in its member `printed` which
of its tests prints which line, since its `bound`, its `witnesses` and its
member expression search the joined lines of its tests: `printed` is an
object from a test of the row to the list of the patterns of the lines that
test prints, and the judge blocks a row in which a test prints a line that a
pattern of another matches and none of its own does, with the reason
`<test> prints N lines that <other> prints`. Both tests may pass in such a
run and the joined lines may stand as they were. The judge also blocks a row
in which a line that the row's `bound`, a witness or its member expression
takes is printed, by the patterns of `printed`, by no test or by more than
one: such a line counts for the row only where exactly one test prints it
and that test's output holds it.
`bash scripts/tool.sh select-tests check` refuses such a row without the
member, a line that `samples.json` stores for the row and that the
patterns of other than one of the row's tests match, and such a line whose
search under one of those patterns passes the matcher's bound of steps. The
`campaigns` row
`fleet-replay` credits what its two tests print and no more: the digests of
the lane's own process for its pinned runs, from
`fleet::pinned_runs_report_their_digests`, and the one sentence of
`fleet::two_fresh_processes_report_one_digest_for_every_pinned_run`, which
says that two fresh processes reported the pinned digests alike. Where the
second case passes, the lane prints its one sentence and no pinned line of a
fresh process. That case computes the pinned lines itself and compares each
fresh process's lines with its own computation, and not with the lines that
the first case printed, so the comparison is that case's own and the judge
repeats none of it.

The fast tier runs root 1 of the scenarios, cells and planted controls that
its tests select, and the scheduled rows alone run the others, among them
`zone-paused` with its three zone-rule controls and the live controls of a
withheld listing and of withheld detaches in `fleet-scheduled-roots`, and the
drawn cycles in the `fleet-cycles` row. `zone-paused`'s exact-ends,
served-ends and pair-drop witnesses keep one planted control each on the fast
tier.
Its serving duties poll with the
control plane the fleet publishes from its zone doubles before each round's
duties run. The fleet reaches the pair drop, the detach and the gone mark
after a zone's return: its loops run a detach settle time of 21 rounds, and
the zone loop's own tests judge the gone mark under the floor of 120 s. The
`long-run` lane's `fleet-scenarios` row runs every catalog entry on roots 1
to 16, replays each run from its identity and tape to an equal report,
prints on each run's line the names of the situations it reached,
counts the runs that reached each situation the scenarios require, and has
two fresh worker processes print the root-1 digest of every entry and of the
drawn cycles of `Config::large` (`catalog::cycles_digest`), each row of which
the case prints again under its process's label. Every run
is a member of that row: its member expression accepts a legal entry's line
with credit `pass`, a hostile entry's line with its required outcome, and no
other line that begins as a run line. The form of a group or of an entry
holds the names, the roots of their members, the profile, each verdict in
its order with its word, the credit, the two counts and the names of the
situations, which may stand in any order. The lane's
`fleet-cycles` row runs `Config::large`, two zones of six hosts and 16
shards, on roots 1 to 8: each run's root draws 16 rounds of legal fault
episodes, and before each round and after the last the fleet samples every
serving tenure's transient counts and judges its storage tables with the
conservation judge. A crash round fires at an offset it draws into its span,
and each span runs a background GET, FILL and INVALIDATE workload on the
serving tenures, so a crash can drop an owner that holds a GET or an
INVALIDATE. The crash-window census reads each crash's window from the
production owners it drops and requires both of its host-loss sites
covered over the eight roots. The draw holds the kinds `cycles::Kinds::DRAWN`
names. A kind held out of it runs only when a configuration names it: a fast
test draws each such kind and asserts its episodes, and a case pinned to a
root, such as the held restart's standby takeover on `large` root 6, names an
explicit set of kinds of its own, so a kind that joins the draw leaves the
pinned tape as it is. The drawn set plus the link
delay runs on roots 1 to 4 as the `long-run` row `fleet-cycles-delay`: each
run that drew delays is credited when each delay held a pair of hosts
delayed for 40 host rounds or more, counted apart, and a message was sent
under one, and a run that drew none delayed neither a round nor a message;
under a link delay the untouched-shards check can read unrun, so that row
witnesses no pass of it. Two more rows of the lane run a set of their own:
`fleet-cycles-errors` adds a window of device errors to the drawn set on
roots 1 to 4, where a run that drew windows is credited with one failed
device command at least and the row with one window and one failed command
over its roots; and `fleet-cycles-reconcilers` runs the drawn set less the
reconciler crash (`cycles::reconciled_config`) on two reconcilers a zone
on roots 1 and 2, each run credited with every reconciler ticking and each
drawn reconciler fault's window naming the drawn reconciler alone while its
zone's other reconciler ticks inside it, an outage stopping a request of
the named one and none of its peer's, and a latency charging the named one
and not its peer in the rounds from the window's firing through its heal;
the row's witness reads store
windows, and a crash opens none. A set row's judge
(`judge_fleet_cycle_set`) blocks the row when a line of its prefix is
neither a root line in the form nor its one closing line, when a root
breaks the set's rule or draws more faults than a run has rounds, or when
the closing line's run count or totals differ from the root lines' or a
named total is 0; a new set row takes a `FLEET_CYCLE_SETS` entry, or its
expressions alone judge it. The
`search-nightly` lane's `fleet-scheduled-roots` row runs the further roots
and replays, and on root 1 the crash, store-result, restart and takeover
cells and the planted controls that the fast tier leaves out. These runs are unpowered
discovery. To triage a scheduled failure, rerun the enclosing worker case by exact
name on the same build, or a temporary test that calls `fleet::run` on the
failing entry's configuration for that root: the same report lines, ending
in its `report` hash, reproduce it, and other lines are a harness defect to
fix first. Classify the finding as this guide states, then
freeze the failing configuration by hand as a named fast-tier test.

### Sweep a fleet scenario

A fleet profile is a sweep profile whose run is one run of a fleet scenario,
under a root its bundle's chooser draws from the manifest's root
(`net::world_tests::fleet`). The worker lists two:
`fleet-standby-across-flip`, which runs `Config::standby_across_flip`, and its
control `fleet-standby-across-flip-advanced`. A sweep takes them by name, as
it takes any profile:

```sh
campaign sweep --root "$ROOT" --archive "$ARCHIVE" --campaign "$(hostname)" \
  --profiles fleet-standby-across-flip
```

The profile judges one property, the last clause of the obligation record
`admitted-set-enrollment-is-not-ownership`: a standby's attach record whose
volume write commits across a flip returns no witness. Read its endings as
follows.

- A pass is a fleet report with credit `pass` whose flip applied inside the
  standby's step. The run fires the Contain obligation, the one of the
  oracle's eight whose rule the property is a case of.
- A violation carries the rule text "a standby's attach record returned its
  witness on a volume a flip displaced", which the worker's catalog lists
  under the scope `fleet`. Triage it as any violation, and rerun the fleet
  for its report lines: a temporary test that calls `fleet::run` on
  `Config::standby_across_flip` of the fleet's root prints them. The fleet's
  root is not the suspect's seed: it is the bundle's one recorded decision,
  eight bytes drawn from that seed, and the bundle's Config field holds the
  fleet configuration's text with it.
- An unsuccessful run names, in at most 41 bytes, the fleet rule that failed
  or the witness the run missed. The profile raises no violation for a fleet
  rule other than its own: the `fleet-scenarios` row judges those. Classify
  such a run by [the class table](#classify-every-result) from the fleet's
  report, as a failure of a scheduled fleet row is triaged, and do not report
  it as a harness result before you have read the rule it names.
- A run for which the fleet returned no report ends unsuccessful under one
  of two texts. `a fleet wait passed its turn budget` is a stall: a wait of
  the fleet spent its turns with its condition still false, and the run's
  verdicts are undecided. Read it as a liveness result of the fleet on that
  root and not as a harness refusal. Rerun the fleet at the root as for a
  violation: `fleet::run` returns `Stopped::Stalled` with the shard, the wait
  and the round, and the stall has no report to classify from, so classify
  it by [the class table](#classify-every-result) from that wait. `the fleet
  stopped before its report` is any other stop, a bound of the fleet's
  topology or an episode its profile refuses. The profile's scenario has a
  fixed shape and script, so no root reaches one: fix it as a harness
  defect.
- A run whose fleet rounds pass the manifest's `turns` ends inconclusive at
  that limit, with no credit, as a run of any profile that reaches its turn
  limit does. The scenario's runs take a few hundred rounds, 347 at root 3,
  so the default counts leave them whole; a root that ends so under the
  default counts ran far past the scenario's length and is a finding to
  rerun.

The control replaces the step's verdict in the fleet's report with the
verdict of a witness before the report is judged, so it is caught by the
profile's rule on each root whose run forms the flip, and ends unsuccessful
under the no-effect text on any other. The bundle of a fleet run records one
choice and no turn: its chooser draws the fleet's root, the fleet draws its
own decisions from that root and keeps its own tape, and a replay feeds the
fleet the recorded root. A new fleet profile
takes its shape in `net::world_tests::fleet::PROFILES`, its two names in the
worker's catalog, each rule text it raises in
`crates/kestrike/src/net/world_tests/narrate/rules.rs` under `fleet`, and
its control beside it in
`crates/campaign-supervisor/src/campaign/calibration/controls.rs`.

## Triage a fuzz finding

`campaign fuzz` stores the first failure of each key as `failures/ID/`
under its root and lists it in `findings.jsonl`, as
[the supervisor README](../../crates/campaign-supervisor/README.md#findings)
describes. A finding is a candidate until this section classifies it. Its
build is an aarch64 archive, so rerun it on an aarch64 host, with the
archive whose build digest `record.json` names. The campaign adds no rule:
a failure with a claim is a violation of a rule text that the scenario's
profile judges, a harness defect or a panic. A finding without a claim,
under a `libfuzzer:` or `worker:` key of
[the key table](../../crates/campaign-supervisor/README.md#findings), is
a process end that the driver did not judge; read its `stderr.tail`.
A key `libfuzzer: crash in <place>: <error type>`, or the same form
under `libfuzzer: timeout`, names the first function outside the
runtimes of the report that names the finding's input file, and that
report's error type, as the
key table states: the place is the innermost function of the failing
stack outside the runtimes, and the defect can lie in one of its
callers. Two keys with one place
and two error types are two findings. The report stands in
`stderr.tail`, or, for an input of a merge whose report lies ahead of
the output's last 64 KiB, in `runs/N/merge.stderr` of the run that
`record.json` names, while that run is one of the 16 the root keeps; step 2's rerun starts the worker with no `PATH`, so its
own report names no frame.
A key `worker: input without a claim: <SHA-256 of the input>` is the
exception: the worker kept the input as a failure, its claim file is
missing or empty, and the output that intake read holds no
`fuzz: audited and tore down` line for the input. Where intake's rerun
kept a claim, read it in `rerun/first-failure.claim` of the finding's
directory. A root that an earlier `campaign` wrote can hold the key
`worker: input without a claim` with no digest, under which that build
counted every such input.

1. Read `record.json`: the key, the run, the build digest, the revision,
   `dirty` and `untracked`, and the rerun's result. A revision from a
   dirty checkout does not name its source; report it as such. A record
   without `revision`, `dirty` and `untracked` is a failure that another
   build's run left: read the three from the `build` file of the archive
   with the recorded digest. `input_sha256`, in a record of a failure
   that kept an input, is the SHA-256 of `failures/ID/input`. Reduce or
   edit a copy of the input outside the root: while the stored bytes
   differ from that digest, each repeat of the key keeps its files and
   leaves the key's count in `fuzz.json` as it is, as
   [the fuzz root](../../crates/campaign-supervisor/README.md#the-fuzz-root)
   states. A repeat of the key `other` keeps its files too and raises
   that key's count, whatever the stored input holds. A rerun of an input
   with another digest gives no result about the finding, and the digest
   says nothing of the bundle or the claim. A record without the member
   leaves its input unverified.
2. Rerun a copy of the input in the form of `rerun_arguments` in
   `record.json`, with `$OUT` and `$OUT.input` in place of its two paths.
   `$OUT` names a new artifact directory outside the root, since the
   worker keeps the first failure of a directory. The block copies the
   input to `$OUT.input`, compares the copy with `input_sha256` and gives
   the worker that copy. It stops ahead of the copy where an entry of
   either name stands, so name a new `$OUT` for each try. The block runs the
   worker only when `$ARCHIVE` is the recorded build, the SHA-256 of its
   `build` file, and `campaign sim capabilities` verifies the archive's
   files into `$CHECK`, a private directory as the archive's is. Each
   check holds at its own time; keep the archive unchanged through the
   triage. `env -i` starts the worker with no inherited loader
   variable. For a finding of the `campaign` target:

   ```sh
   RECORD="$ROOT/failures/$ID/record.json"
   DIGEST='if type == "string" and test("\\A[0-9a-f]{64}\\z") then . else error("no digest") end'
   BUILD=$(jq -er ".build | $DIGEST" "$RECORD") &&
     INPUT=$(jq -r "if has(\"input_sha256\") then .input_sha256 | $DIGEST else \"\" end" "$RECORD") &&
     [ "$(sha256sum < "$ARCHIVE/build" | cut -d' ' -f1)" = "$BUILD" ] &&
     campaign sim capabilities --archive "$ARCHIVE" \
       --artifacts "$CHECK" > /dev/null &&
     [ ! -e "$OUT" ] && [ ! -L "$OUT" ] &&
     [ ! -e "$OUT.input" ] && [ ! -L "$OUT.input" ] &&
     cp "$ROOT/failures/$ID/input" "$OUT.input" &&
     { [ -z "$INPUT" ] ||
       [ "$(sha256sum < "$OUT.input" | cut -d' ' -f1)" = "$INPUT" ] ||
       { echo "$OUT.input is not the finding's input" >&2; false; }; } &&
     mkdir "$OUT" &&
     env -i LD_LIBRARY_PATH="$ARCHIVE/lib" "$ARCHIVE/worker" \
       --fuzz campaign --artifacts "$OUT" -- "$OUT.input"
   ```

   A block that stopped before the worker gives no result: `$OUT` is
   absent or older than the block. A stop at the comparison leaves the
   copy at `$OUT.input`. It is not the finding's input: the README's
   [fuzz root](../../crates/campaign-supervisor/README.md#the-fuzz-root)
   says how to put the input back or keep the finding as it is.

   The rerun repeats the key when `$OUT/first-failure.claim` and
   `failures/$ID/claim` hold one text through the bytes of its JSON form
   that the key keeps: 256, or 249 for a claim keyed with the `claim: `
   prefix. For a panic at a known place, compare the first lines of
   the two claims with each value read as `#`, as the key table
   states. For a finding with no `claim`, it repeats the
   key when the worker ran the input, ended nonzero and wrote no claim;
   a worker whose output shows that it ended before it ran the input
   gives no result. The stored `rerun` also compares the two runs'
   bundles, so report a stored `diverged` beside a rerun that repeats
   the key. A `worker:` key whose directory holds
   no `input` has nothing to rerun; read its `stderr.tail`. A panic keeps
   no bundle, and a failure whose feed ended before
   its run did keeps a bundle that a replay refuses as exhausted, so the
   rerun is the first check of every finding.
3. When `bundle` exists and its run reached its terminal, replay and
   narrate it with the archived worker's own forms. A fuzzed run's
   manifest pins a placeholder build in place of the archive's, so
   `campaign sim replay` refuses its bundle. Where step 2's block stopped
   at the copy of the input or at its comparison, make `$OUT` first. Where
   it stopped ahead of them, the archive is not verified, so run neither
   command:

   ```sh
   env -i LD_LIBRARY_PATH="$ARCHIVE/lib" "$ARCHIVE/worker" \
     --replay "$ROOT/failures/$ID/bundle" --output "$OUT/replay"
   env -i LD_LIBRARY_PATH="$ARCHIVE/lib" "$ARCHIVE/worker" \
     --narrate "$ROOT/failures/$ID/bundle" --output "$OUT/narrative" --failure
   ```

4. Classify the result by [the class table](#classify-every-result), with
   the agreed property it breaks, before you call it a bug. Its fix is a
   separate change.

Read the rerun result of a `libfuzzer: timeout` key, with a place or
without, or of a `libfuzzer: oom` key as
weak evidence. The rerun passes the input alone, so libFuzzer's defaults
apply in place of the run's `-timeout=60` and `-rss_limit_mb`, which
`worker` in `record.json` lists (6144 under the default `--memory`): 1,200
seconds for an input, past the 600 seconds at which the supervisor ends
a rerun, and 2,048 MiB of memory. A timeout finding whose input ends
within 600 seconds reads `unreproduced`, and `reproduced` on an oom
finding shows only that the input passes 2,048 MiB. Rerun it by hand
with those two flags before you judge it. One memory cause can
appear under two keys, `libfuzzer: oom` and `worker: out of memory`:
libFuzzer's limit lies a quarter below the cgroup's, and the kernel
kills the cgroup when its charge reaches the limit before libFuzzer's
check; read
the two together. One hang or slow input can appear under several
`libfuzzer: timeout in <place>` keys: its report holds the stack at the
moment libFuzzer's alarm fired, so the place is the function the worker
was in at that moment; read such keys together where one loop or call
path reaches their places. A `diverged` or `unreproduced` finding keeps
its first failure: report both results.

## Prove a bug

A safety or correctness bug is proven when all of these hold. Until then,
report it as a candidate.

1. The failing bundle replays to an equal digest on its pinned build.
2. The mechanism is traced to named code, and the agreed property is cited.
3. A regression test or scripted history fails on the unfixed code and passes
   on the fix; [the lane evidence rules](ci.md#lane-evidence-and-flaky-tests)
   name the receipt the pull request cites. A planted mutation that restores
   the defect fails the test or history again.
4. Two read-only reviewers on different models judge it independently and
   agree. A split verdict keeps it a candidate at its class; report both
   verdicts. A verdict that depends on what is intended makes it a design
   question, which the lead of the ticket decides. When the question is which
   of two disagreeing sources holds, the finding keeps the class that
   disagreement gives it until that decision is recorded.
5. When a model under `tla/` or `quint/` covers the property, its model case
   passes.
6. The effect is stated for builds with and without debug assertions, and the
   data at risk is named.

Reproduced bugs become permanent tests, and unresolved violations of a
release guarantee are listed as release blockers, as the campaign spec
requires.

## Act on each class

- **Safety, correctness and minor bugs.** Preview a ticket with the class,
  the property, the trigger, the effect and the evidence, and open it after
  approval of the exact preview, as [the tracker guide](issue-tracker.md)
  directs. Land the fix and its regression in one pull request that names the
  invariant.
  When the ticket opens ahead of its fix and a scripted history can reach
  the finding's defect with no plant, register the finding: add that
  history, declaring the violation it ends in, list it in its family's control test, record its 500-root
  tally, and add its row to `KNOWN` in
  `crates/campaign-supervisor/src/campaign/known.rs`, as
  [Known findings in a sweep](../../crates/campaign-supervisor/README.md#known-findings-in-a-sweep)
  describes. List in the row each passing profile whose runs can reach the
  defect's trigger. When the pin alone reaches it, leave the row's profile
  list empty, so the row explains no suspect and a violation of its rule in
  a sibling history counts under `new_suspects` unless another row lists
  that history. A finding that no scripted history reaches gets no row of its
  own: its violations count under a row whose obligation and rule they
  fail in one of that row's profiles, and otherwise under `new_suspects`.
  Panics and audit failures get no row and count under `new_suspects`.
  A second open finding that fails an existing row's obligation and rule
  in one of that row's profiles shares that row, and `defects` refuses a
  second row for it. When the first finding's fix deletes the row and the
  second finding's issue is still open, register the second finding with
  its own pin and row. The fix flips the history to a pass and deletes the row in the
  same pull request; the protocol contract case fails while a row's pin
  declares no violation. Delete a row when its issue closes for any reason.
- **Observations and design questions.** Report the finding under its class
  and state the current contract. If a ticket's run gave the finding, its
  lead decides; otherwise, if a ticket's change gave it, that ticket's lead
  decides. Where no ticket did, preview and open one for the finding as for a
  bug, and its lead decides. A pull request may pin the current behavior with
  tests and correct documentation.
- **Improvements.** A pull request that improves availability or performance
  proceeds when it preserves every agreed property. Title and describe it as
  an improvement. State each model or obligation-catalog edit it makes, and
  report its cost: memory per unit, work added to a hot path, and
  model-checking time. The lead of the ticket decides on a large cost before
  the change continues, and records the reason.
- **Harness results.** Fix the profile, generator or goal when the result
  costs coverage, and report the lost coverage until then.

## Report format

```text
Class:     safety bug | correctness bug (prefix "candidate" until proven) |
           minor bug | availability observation | performance observation |
           design question | harness result
Property:  the citation, or "none found" with the six places searched
Trigger:   the steps and faults that reach it
Effect:    with debug assertions; without them; the data at risk
Evidence:  build, roots, bundle digest, replay result, tests and controls
Unknown:   what you could not determine
```

## Examples

| Finding | Class | Why |
|---|---|---|
| After a device write submit unwinds, the owner still counts a fragment it dropped. Later turns fail the held-count assertion, and a build without assertions acknowledges the dropped fragment. | Correctness bug | The module documents the invariant and asserts it, and the ACK states something false. |
| A GET refused on a bound wire slot, whose one ERROR the link lost, ends `TimedOut` at its deadline. | Availability observation | The request ends inside its one deadline, and a merged change states that this path keeps no answer to replay. |
| A request on an ended upload's wire slot is refused `RequestPressure` until the upload's write drains. | Availability observation | The client receives a typed refusal inside its deadline. Freeing the slot earlier is an improvement. |
| A run idles to its no-progress limit because the workload never collects a decided upload. | Harness result | The service finished its work, and the generator offered no further action. |

## Commands

After a change under `crates/kestrike/src/net/world_tests/`, run these
with the checks `AGENTS.md` lists for Rust changes:

```sh
cargo test -p kestrike --test net_unit -- net::world_tests
cargo test -p kestrike --test sim_worker -- --exact histories::each_history_replays_in_a_fresh_process
bash scripts/tool.sh select-tests check
bash scripts/tool.sh verify-receipts admit
```

The tests of `net::world_tests` build in the `net_unit` test target, with
the other tests of `net`, and the library's test target lists none of them.
A frame of one in a backtrace reads `net_unit::net::world_tests::`.

The unit tests of `storage` build in a fourth unit-test target,
`storage_unit`, but for those of the 42 modules that define their own
`unit_test!`: the SPDK hardware tests with
`warm_cycle`, and the modules whose tests a lane, a record or the
inventory's `loom` entries name in the library's target, which
`STORAGE_LIBRARY` of `crates/kestrike-tools/src/selector/check.rs` lists. After a change
under `crates/kestrike/src/storage/`, run
`cargo test -p kestrike --test storage_unit -- storage::` and then
`cargo test -p kestrike --lib -- storage::` as two commands. A frame of a
test of `storage_unit` reads `storage_unit::storage::`. The workspace lane
builds the target in its step `build-storage`, whose deadline follows the rule
[the CI guide](ci.md) states for each build step. In
the cycle that made the move, on an aarch64 host in a cgroup of 12 GiB with
no swap and four CPUs, on two Cargo jobs, the library's test compiler read
9,673 MiB behind the move, against 12,014 MiB before it, and
`storage_unit`'s 7,689 MiB.

The unit tests of three trees below the SPDK hardware tests, `batch`, `cell` and
`gated`, build in a fifth unit-test target,
`cell_unit`, and those of `host` build in `failover_unit`. After a change
under one of the three trees, run
`cargo test -p kestrike --test cell_unit -- storage::device::spdk::hardware_tests::`;
after a change under `crates/kestrike/src/host/`, run
`cargo test -p kestrike --test failover_unit -- host::`. A frame of a test
of `cell_unit` reads `cell_unit::storage::`. The 55 ignored commands of
those trees build in both the library's test executable, which a cell and
its recipe run, and `cell_unit`, where the trees' cases start them in a
child of their own executable. The workspace lane builds the target in its
step `build-cell`.

After a change to `KNOWN` or to a history a row pins, also run the
protocol contract case. It compiles only under its own cfg, so build it in
a target directory of its own, and check that the output holds the line
`test contract::the_supervisor_parses_every_worker_form ... ok`:

```sh
env -u CARGO_ENCODED_RUSTFLAGS RUSTFLAGS="--cfg protocol_contract" CARGO_TARGET_DIR=target/contract cargo test -p kestrike --test sim_worker -- --exact contract::the_supervisor_parses_every_worker_form
```

### Measure the typed-outcome register

`verification/reach/<family>.json` holds one row for each variant of each
listed enum of `crates/kestrike/src/<family>/`: an enum of a non-test
file there whose name ends in `Error`, `Refusal`, `Refused`, `Rejection`,
`Reason` or `Failure`. The families are `storage`, `net` and `failover`.
A row's state is `reached` with the named run's
count at the sites the tool can count (a lower bound; see the limits
below), `unreached` with how far the run came (`measured`) and a reason row,
`unplaced` when the mapping rules cannot place it, or `unmeasured` for a
variant declared after the named run, and for one whose later site needs
nothing that a profile lacks. The header names the run and keeps
the live count of `unplaced` rows. The tool under `verification/reach/tool/`
writes the register. `oracle::reach_guard_tests` in the workspace suite
fails when the listed variants and the rows disagree or a row stands out of
the order `sync` writes, and it reads the form alone of a row's `sites`. The
cases `reach_paths` of the tools' test target compare them with the source
through the tool's own parser, and fail on each row whose `sites` a `sync`
would change and on each path the tool refuses.

Each reason row that an `unreached` row names carries `kind` and
`missing`. `kind` is `step` (a workload step no profile takes), `fault` (a
fault no profile draws, a corrupted in-memory word or a panic under a
gate included), `configuration` (a setting or count no profile uses),
`environment` (a part of production the simulation replaces or leaves
out) or `unconstructible` (no code of the workspace's non-test build
constructs the outcome, whatever its inputs, with memory holding only what
the code wrote). An outcome whose only construction path is a function no
non-test code calls is `unconstructible`. For an eager argument or a
function value, constructing means the variant left its function through
the `?` that ends the chain, as for `reached` below. `missing` is one
sentence, written from the construction sites and the conditions that
guard them. For the first four kinds it names the step, fault, setting or
part concretely enough that a reader could add it; for `unconstructible`
it names the condition that rules the outcome out. Rows that lack the same
thing share a reason row. A reason row serves rows of one `measured`
value, because `measure` keeps a row's reason only while the row's
`measured` equals the reason's, so a key whose rows span `measured`
values keeps one reason row per value, `<measured>:<key>`, with equal
`kind` and `missing`. `measure` writes each new group's reason row with
`id`, `measured`, `functions` for a function group, and an empty
`sentence`; `kind` and `missing` are written by hand. `sentence` is the
tool's own field: the reader requires it, `measure` keeps what it finds
there, and no check reads its text, so the text a reader wants is
`missing` and `sentence` stays empty. On every reason row
an `unreached` row cites, the guard requires a listed `kind` and a
nonempty `missing`, a `measured` value equal to that of each citing row,
and equal `kind` and `missing` across the rows of one key. On every reason
row, cited or not, it requires one row per id, the tool's key order with
`id`, `measured` and `sentence` present, text values, a `measured` value of
`file-not-run`, `function-not-entered` or `not-constructed`, an `id` that
opens with that value and a colon, no empty `functions`, `kind` or
`missing`, which `render` leaves out, and the layout `render` writes. It
fails a reason row that no `unreached` row names: `sync` and `measure` keep
such a row, so delete it when the guard reports it.

When `reach_paths` reports a path, the path names a variant that two
or more enums of one name hold, one of them listed, and the tool's rule
gives the path to no single one of them, so `sync`, `measure` and `compare`
exit 2 on it. The tool follows no re-export: write the path from the crate
root through the module that declares its enum, or through a parent of
that module that holds no second enum of the name, as
`crate::net::driver::Refusal::Busy`, or import the enum by such a path.

When the guard reports a variant without a row, a row without a variant or
a row out of order, or `reach_paths` reports a row that differs from the
source, run this command for the family that failed and commit the
register. The command parses the source alone and takes seconds:

```sh
cargo run --locked --release --manifest-path verification/reach/tool/Cargo.toml -- sync storage
```

`sync` adds an `unmeasured` row for each new variant, removes the row of
each deleted one, and writes the source's `sites` into every other row. That
row's state, count, `measured`, reason and cause stay those of the named run,
so its `sites` can name a function that the run's commit did not hold. `sync`
prints each row whose `sites` it changed as `moved`, with the sites that went
and came and the row's reason. Read that reason against the new sites before
you commit. Where its `missing` no longer says why each site is absent from
the run, change `missing` on every reason row of the key, or point the row
at a reason row of the same `measured` value that does; bring a function
group's `functions` to its rows' sites. Where a new site needs nothing that
a profile lacks, no `missing` holds: give the row the state `unmeasured`
without its `count`, `measured` and `reason`. `sync`
also keeps every reason row, so delete a reason row that no row names before
you commit. `sync --status`
prints the number of `unmeasured` rows and the rows. This line reads the
date of the oldest `unmeasured` row of any family on `main`:

```sh
for family in storage net failover; do git blame --first-parent --line-porcelain origin/main -- "verification/reach/$family.json" | awk '/^committer-time / { t = $2 } /^\t.*"state":"unmeasured"/ { print t }'; done | sort -n | head -1 | xargs -r -I{} date -u -d @{} +%F
```

The register's maintainer, whom the owner names, measures again when a row
stays `unmeasured` for more than seven days. The pull-request tier checks
neither the number nor the age of `unmeasured` rows. To measure, run this
on an aarch64 worker from a clean checkout, inside the delegated cgroup of
the supervisor's [host requirements](../../crates/campaign-supervisor/README.md#host-requirements),
with `rustup component add llvm-tools` done once:

```sh
verification/reach/measure.sh storage /data/dst/reach-1 "$TMPDIR/reach-1"
```

The second argument is a new directory that meets the supervisor's state
requirements and receives the coverage-instrumented archive and four sweep
roots that freeze the manifests: default counts, `restarts=20` for the
profiles the worker's listing marks `class=recovery`, `turns`,
`records` and `bytes` raised for `cluster-long`, and `same_time=800` for
`cluster-extent`. The third is a new
scratch directory, which the script creates with mode 0700, for the
build, the profiles and the export. The named run is roots 1 to 50 of each live and
recovery profile the worker lists. The script starts the batches of five
roots itself, at most `BATCH_WORKERS` at once (28 by default) and never
more than the count `nproc` prints. No supervisor check counts these
workers, so size the delegated cgroup's limits for them as well. When
SIGHUP, SIGINT or SIGTERM ends the script, it sends SIGTERM to every batch.
The script refuses a host that is not aarch64 and a checkout with an
uncommitted change or an untracked file. Before the merge it stops with
status 2 at a root whose run was refused, panicked, did not load or ended
in an infrastructure terminal, that ran another profile, or whose `code`,
`counts` and `terminal` disagree. A complete run that does not count adds
its coverage and no pass. The script names each root that ended in a
violation on standard error, after the tallies and again as its last
lines, and still writes the register: state that root in the pull request
and [classify it](#classify-every-result) before you call it a bug.
The script prints each profile's passing
roots, then, through `compare`, each row whose state or count the new run
changes, and writes the register. `compare`
writes nothing and exits 0. The script writes the register of the family
it names. To write another family's register from the same run, so that
every header names one run, run the tool's `compare` and then its
`measure` on the export and the run record the script left in the scratch
directory. Run them only after the script exited 0, from the checkout it
ran in, while `crates/kestrike/src` equals the commit `run.json` names:
the tool maps the export's lines and columns onto the source it parses and
checks neither. Run `compare` first when the family's register exists,
since `measure` overwrites the register `compare` reads; `compare` checks
each row's state and count, so an empty report shows that both are equal
for every row. It shows neither the source's identity nor equal sites,
`measured` values or reasons:

```sh
commit=$(bash scripts/tool.sh json-field "$TMPDIR/reach-1/run.json" commit)
git diff --quiet "$commit" -- crates/kestrike/src &&
  cargo run --locked --release --manifest-path verification/reach/tool/Cargo.toml -- compare net --export "$TMPDIR/reach-1/export.json" &&
  cargo run --locked --release --manifest-path verification/reach/tool/Cargo.toml -- measure net --export "$TMPDIR/reach-1/export.json" --run "$TMPDIR/reach-1/run.json"
```

Before committing, give each reason row `measure` added for a new group
its `kind` and `missing` from the construction sites' guards, or point the
rows that name that reason row at an existing reason row of the same
`measured` value that fits them, add the new row's `functions` pairs to
the kept row's `functions` (each pair once), and delete the new row.
`measure` and `sync` keep every earlier reason row as written: after
either, delete each reason row that no row names, and recheck the
`missing` of each kept reason row whose rows, construction sites or run
changed, a figure tied to the named run included, against the new run's
profiles and the rows' construction sites: an equal `measured` value or an
empty `compare` output does not show that the cause still holds. Run the
guard, then commit the register with the run's figures. To compare another
export with the committed register, from a checkout whose
`crates/kestrike/src` equals the export's commit:

```sh
cargo run --locked --release --manifest-path verification/reach/tool/Cargo.toml -- compare storage --export "$TMPDIR/reach-1/export.json"
```

Run directly, `measure` and `compare` map the export they are given onto
the checked-out source and attach the run record they are given; they
check neither against the other. `measure.sh` builds the export from the
clean checkout at `HEAD` and checks the archive's commit and flags.

The register's limits: "reached" means the named run constructed the
variant at a construction site of the crate's non-test build, and branches
that end in one outcome count as one. The tool reads that build with the
feature `measure` off as well, so an item that only `test` or that feature
compiles, the measurement cell among them, holds no listed site. A `reached` row's count sums the
sites the tool can count, so it is a lower bound when another of the row's
sites is a function value or a closure that no counted `?` ends, as for
`net::namespace::Refusal::Pressure`, whose tail `map_err` in
`Namespace::admissible` is not counted. A variant that only a test-gated
part of the simulation constructs, such as `net::datagram::DatagramError::Failed`,
which the in-memory link of `crates/kestrike/src/net/link.rs` returns,
reads as not reached. The tool reads enum declarations as written: an enum
that a macro declares has no rows, as `failover::report::Refusal`, which
the `labels!` macro of `crates/kestrike/src/failover/report.rs` declares
with 11 variants, has none. For the eager argument of `ok_or`
(`x.ok_or(E::V)?`) and the function value of `map_err`
(`.map_err(E::V)?`), "reached" means the variant left its function
through the `?` that ends the chain. An argument of another eager method,
of a call nested in such an argument, or of any other call a `?` ends
takes no `?` count, and reads `unplaced` when the run evaluated it. These
rules read method names alone and assume the standard library's
`ok_or`, `map_err` and `ok_or_else`. A construction inside an operand of
`==` or `!=` or of the first two arguments of an `assert_eq!`-style macro
is no reach, inside a call argument of the operand too.
A path that names an enum and a variant counts for the one crate enum of
that name that holds the variant, whatever module or crate its qualifier
names; the qualifier chooses only among several crate enums of one name.
A construction of another crate's enum that shares a listed enum's name
and variant therefore counts for the listed variant.
The instrumented worker is the test build of `sim_worker`, and every root
of the named run adds its counts, the roots that did not pass included.
The rows list construction sites of the non-test build only, so an
`unreached` row leaves open a construction at a test-only site such as
the simulated device or store.
The record is evidence about that run of the simulated environment only. An `unreached` row is a record of reach, not a
finding. A drop of a `reached` row fails no sweep; the required-event table
stays the sweep's gate. The 50 roots of each profile, the seven days,
the guard's bound of 5 seconds in the pull-request tier and `measure.sh`'s
bound of 3600 seconds for each batch of five roots (`BATCH_SECONDS`, a
positive integer) and of 1800 seconds for each start of the tool
`reach-measure` (`TOOL_SECONDS`) are working values for the owner's adoption.

The tool's own checks run in no lane. After a change under
`verification/reach/tool/` or to `verification/reach/measure.sh`, run:

```sh
cargo test --locked --manifest-path verification/reach/tool/Cargo.toml
cargo clippy --locked --manifest-path verification/reach/tool/Cargo.toml --all-targets -- -D warnings
```

`verification/reach/tool/src/cfg.rs` and
`verification/reach/tool/src/source.rs` also compile in the test target
`tools` of `kestrike-tools`, where
`crates/kestrike-tools/tests/reach_paths.rs` runs them, so a change to
either runs the workspace's check and clippy commands and
`cargo test -p kestrike-tools --test tools -- reach_paths::` as well.
