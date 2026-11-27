# Failover runbooks

This directory holds the operator procedures and investigation guides of the
EBS kestrike failover system. `index.json` lists one entry per runbook
slug, and `python3 scripts/readiness.py check` checks the entries against the
alarm catalog `crates/kestrike/src/failover/report/alarms.json`, as
[the readiness section of the CI guide](../../agents/ci.md) states. An alarm
row's `runbook` is the `id` of an index entry. A paging alarm is a row with
`severity: "page"`.

Read [the header and step contract](#header-and-step-contract) before you write
or change a runbook. Read [the rules every runbook follows](#rules-every-runbook-follows)
before you execute one.

## Kinds of runbook

- A **procedure** (`kind: procedure`) holds the operator's acts for one
  condition or one planned action. Its steps may mutate.
- An **investigation guide** (`kind: investigation`, files `RB-route-<route>.md`)
  covers one route class of the alarm catalog. It is READ-ONLY: it says what
  each alarm of the class means, what to read first and which procedure to
  open. A guide holds no mutating step.

A paging row whose slug is a route guide resolves to its procedure through
the guide's decision table, which names that procedure's index id.

## Rules every runbook follows

- **An alarm confers no authority.** A page names a condition for a person to
  read. It never licenses a takeover, a replacement, a retirement or a hold
  release. Every mutating act is a step of a procedure, under that step's
  approvals.
- **Observe before you act.** Read-only steps come first and each mutating
  step names the observation that licenses it (its target proof).
- **An unknown fact blocks.** A command, threshold, output or approver that
  the merged code and the owner have not fixed reads `TBD - BLOCKS EXECUTION`.
  Stop at such a step and escalate to the contact the runbook's Escalation row
  names, with the evidence read so far: the procedure cannot run past it, and a
  game-day package that exercises it cannot run.
- **An unknown ownership write is read, never retried.** After a shard-record
  write whose outcome is unknown, read the shard record before any other act,
  and act on what it names ([RB-unknown-write](RB-unknown-write.md)).
- **Honor a format refusal.** A rollback or deploy refused for an incompatible
  format set ends the procedure before any host restarts.
- **Never restart the fleet cold.** No procedure creates a volume to replace a
  retained one on host evidence, and none restarts every host of a zone at once.
- **Two-person control.** A step marked TWO-PERSON-REQUIRED needs a requester
  and a different approver, each named in the evidence. Destructive cleanup and
  an irreversible hold release are always two-person steps.
- **Parameters, not names.** Accounts, roles, endpoints, contacts, hosts and
  table names appear as named parameters in braces, such as `{store_table}`.
  Resolve them from the operator file, which stays outside this repository.
  No runbook holds a value for one.

## Header and step contract

Each runbook starts with its title, then a header table with these rows:

| Row | Content |
| --- | --- |
| Owner | The owning role, a parameter. |
| Revision | The runbook's revision, raised on every change. |
| Status | `DRAFT` until someone other than its author rehearses it; the index entry holds the same status. |
| Outcome | The state the procedure ends in. |
| Applies to / excludes | The conditions it covers, and the nearby ones it hands to another runbook. |
| Entry conditions | What must hold before step 1. |
| Global abort | Conditions that stop the procedure at any step. |
| Required access | The access each step needs, as parameters. |
| Decision authority | Who decides each mutating step. |
| Highest effect and overlays | The strongest effect class of any step, and its control overlays. |
| Execution ownership | Who runs the steps and who observes. |
| Verification | How the operator confirms the outcome. |
| Escalation | Where to go when a step deviates, as parameters. |
| Entry points | The alarm ids, status fields or planned actions that open the runbook. |
| Evidence | What the operator keeps, and where. |

Each step is a heading `### Step N: <name>` followed by these fields:

- **Effect**: READ-ONLY, REVERSIBLE or IRREVERSIBLE, with any overlay
  (TWO-PERSON-REQUIRED, HIGH-BLAST-RADIUS, EMERGENCY-BYPASS).
- **Precondition**: what holds before the step.
- **Target proof**: the observation that shows the step acts on the right
  shard, volume, host or zone.
- **Action**: the command or the observation. A command no production binary
  provides reads `TBD - BLOCKS EXECUTION` and names the function it would drive.
- **Expected invariant**: what stays true and what the operator should see.
- **Timeout**: how long to wait, as a parameter or a code constant.
- **Deviation**: what to do when the expected result does not appear.
- **Retry or reconcile**: whether the step may repeat, and what to read first.
- **Rollback or roll-forward**: how the step is undone, or why it cannot be.
- **Evidence**: what to record.

Effect classes: READ-ONLY reads state and changes nothing. REVERSIBLE changes
state that a later step or a second run can return. IRREVERSIBLE changes state
that nothing returns, such as a released replacement or a deleted volume.

## Rehearsal

A runbook stays `DRAFT` until someone other than its author executes it. The
author may observe and answer factual questions; each answer that fills a gap
is a finding and changes the runbook. The rehearsal record stays outside the
repository and enters the index by its digest, executor, author, date, rungs,
paths and result. `check` refuses an entry whose executor is its author, and
reads an entry `STALE` when its file or an action anchor's source changes after
its digest was recorded. A pass of `check` does not show that a procedure
works; only a non-author rehearsal does, for the paths it lists.

A runbook with an IRREVERSIBLE or HIGH-BLAST-RADIUS step, and every runbook a
paging alarm links, reaches `VERIFIED` at the isolated live rung or the game-day
rung in staging before the first writable wave. Every other runbook gets at
least a non-author tabletop.

## Changing a runbook or the rows it answers

- A change of an alarm row's `runbook`, `severity` or `route`, of an operator
  entry point an index entry anchors, or of a label a row reads, revises the
  runbook in the same change and raises its revision.
- A commit that adds, removes or re-routes a row edits the `alarms` of the
  entries it touches and recomputes `runbooks_sha256` in
  `verification/readiness/failover.json` in the same commit; `check` refuses an
  entry whose `alarms` are not exactly the rows that name it, and a pin that
  differs from its file.
- A commit that changes `verification/readiness/gamedays.json` recomputes
  `gamedays_sha256` the same way.
- A change to a rehearsed runbook's bytes, or to an action anchor's source,
  reads the entry `STALE` until a new rehearsal records its digest.
- An index entry anchors one declaration of every Rust or Python production
  source file its runbook cites by path; a test file needs no anchor. The
  anchor's digest covers the whole file, so after a rehearsal a change
  anywhere in a cited source reads the entry `STALE`. `check` anchors no other
  file type: a change of the reconciler's unit file
  `crates/kestrike-reconciler/kestrike-reconciler.service` revises
  RB-control-plane and RB-store-degraded in the same change, as the first rule
  of this list states for an entry point.
- A change to a section of this README that a runbook uses (the shared reads,
  the directory-file edit rules) changes what every such runbook does. `check`
  hashes each runbook's own bytes only, so the change names the runbooks that use
  the section, and their rehearsals are repeated before they read `VERIFIED`
  again.

## Shared observations

Procedures name these reads instead of repeating them.

### Reading the reconciler status

The zone reconciler service replaces `status.json` in its state directory on
every tick, replaces `status.sealed` or removes it when the tick's seal failed,
and prints one status line, as
[the reconciler guide](../../agents/reconciler.md#status-output) states. The
document holds the zone's fields, among them `tick`, `observed_us`,
`observed_at_us`, `directory_version`, `client`,
`store_alarm`, `census`, `cap`, `cap_below`, `inflight`, `holds`, `verdicts`,
`complete`, `unnamed_volumes` and `gate`, and one row per shard under `shards`
(`shard`, `state` and its fields, `blocker`, `closed`, `target`,
`exposure_us`, `overdue`). The state and blocker names are those of
`ShardState` and `Blocker` in
`crates/kestrike/src/failover/zone_loop/status.rs`. `status.json` prints variant names
(`StoreUnavailable`, `Halted`, `ProgressUnverified`); the sealed status and the
alarm rows read the same values as kebab-case labels (`store-unavailable`,
`halted`, `progress-unverified`). A runbook names a value in the form of the
field it reads.

```sh
sudo -u {reconciler_user} /usr/bin/cat -- {state_dir}/status.json | jq .
sudo -u {reconciler_user} /usr/bin/cat -- {state_dir}/status.json | jq '.shards[] | select(.shard == <shard>)'
journalctl -u kestrike-reconciler --since '{since}'
```

The read role's one sudo rule allows exactly `/usr/bin/cat -- {state_dir}/status.json`
as `{reconciler_user}`; the directory file, the status key file and `watermark`
stay unreadable to it. Judge liveness by whether new documents keep arriving:
`status.json` stays after the service stops, and after a tick whose publish
failed it still holds the previous tick. The alarm evaluator reads the sealed status under the
labels of `crates/kestrike/src/failover/report/status_contract.json`
(`zones.blockers.<label>`, `zones.flags.<flag>`). Some fields live only in
`status.sealed` (`zones.stale_serving`, `zones.budgets.*`, `zones.hosts.*`,
`zones.events.*`, `stale_oldest_us`); the command that shows an operator a field
of the sealed status: `TBD - BLOCKS EXECUTION`. An absent field there does not
mean its condition ended.

### Reading a host report

A host report entry carries the fields of
`crates/kestrike/src/failover/report/contract.json` (`entries.recovery.*`,
`entries.flip`, `entries.withdrawal`, `entries.registrants`, `entries.exit.status`
and the rest), one entry per owner process and volume. An alarm names the
series (writer host, shard, volume) whose entry fired. The tool that shows an
operator a host report: `TBD - BLOCKS EXECUTION` (`{report_viewer}`). On this
tree no production binary runs an owner process or a host agent, so no host
report exists yet, and the reconciler's report source answers `Unreachable` for
every host (`crates/kestrike-reconciler/src/sources.rs`).

### Reading a store record

The store is one DynamoDB table. An item's key `pk` is the text of its store key
(`crates/kestrike/src/storage/store/dynamo.rs`, `fn text`): `shard#<shard>`
for a shard record, `volume#<volume id>` for a volume record,
`replacement#<shard>` for a replacement receipt, `standbys#<zone number>` for
the standby census and `page#<shard>#<page>` for a coverage page. The item holds
the record's bytes in `val` and its version in `ver`. Read it strongly
consistent:

```sh
aws dynamodb get-item --profile {store_read_profile} --region {region} --table-name {store_table} \
  --consistent-read --key '{"pk":{"S":"shard#<shard>"}}'
```

The command that decodes `val` into the record's fields: `TBD - BLOCKS
EXECUTION`. No production binary decodes a store record; the decoder it would
call is `Record::decode` of `crates/kestrike/src/failover/records.rs` (shard
and volume records), `failover/standbys.rs` (the census) and `failover/loss.rs`
(the receipt).

## Parameters

Every name in braces is a parameter, resolved from the operator file outside
this repository: people and roles (`{oncall}`, `{approver}`, a person other than
the requester, `{runbook_owner}`, the `{escalation_*}` contacts), places
(`{reconciler_host}`, `{state_dir}`, `{config}`, `{directory_file}`,
`{region}`, `{zone_name}`, `{store_table}`, `{evidence_store}`), access
(`{store_read_role}` and `{ec2_read_role}`, used through the AWS CLI profiles
`{store_read_profile}` and `{ec2_read_profile}`), tools (`{report_viewer}`) and
the waits, wave values and controller commands each runbook names. A read step
runs under a read-only role. A runbook that needs a value the operator file
does not hold stops at that step.

## Evidence

Evidence goes to `{evidence_store}`. Record versions, digests, times and the
names of the persons who acted. Never copy key material: for a key in the
directory file, record its host and a SHA-256 of the key.

## Editing the directory file

Several procedures change the fleet directory file `{directory_file}` (a host's
`state`, `zone_hold`, a key). Every such edit follows these rules:

- Hold the zone's directory lock `{directory_lock}` for the whole edit, so two
  operators never edit one zone's file at once.
- Target proof: the latest `status.json` comes from a tick whose `observed_at_us`
  is later than the file's last modification, its `directory_version` equals the
  file's `version`, no shard reads `Unobserved` with source `Succession` or
  `Directory`, and the change from the current file holds only this step's edit
  and the `version` raised by one. This proof does not cover a writer that
  ignores `{directory_lock}`, or the first directory a restarted run admits.
- Write the new file with mode 0600, owned by `{reconciler_user}`, read it back
  and compare it with the current file, then rename it over the old one
  ([the reconciler guide](../../agents/reconciler.md#directory-file)).
- Expected result: the next document reads the new `directory_version`. A file
  the loop refuses leaves the shards `Unobserved` with source `Succession` (a
  succession refusal) or `Directory` (a failed check), and the journal names the
  check; restore the previous content at a version above both and stop.

## Production reach on this tree

The zone reconciler service (`crates/kestrike-reconciler`) observes and
plans. It writes no store record and makes no mutating provider call, as
[the reconciler guide](../../agents/reconciler.md) states. The reconciler's
mutating steps take gates (`StandbyGate`, `OperatorRelease`) whose constructors
are test-only, so every step here that drives one of them reads
`TBD - BLOCKS EXECUTION` until the change that opens the production gate adds
its command. [RB-activation](RB-activation.md) lists the conditions that
change must meet.
