# RB-unknown-write: an ownership write of unknown outcome

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 60 |
| Status | DRAFT |
| Outcome | The operator knows which tenure the shard record names, and the writer reaches the step that record decides: its same-host restart when its next incarnation reads its volume active and itself owner at `E > 0`, or its standby wait on that volume when it still reads the predecessor owner and itself standby after a takeover write; after a transfer write the target that reads itself owner on the active volume reaches its restart on rerun, or the withdrawn owner's transfer calls for one rerun if a view issued after the unknown outcome still names its tenure (the next incarnation reads its role again); a fresh acquisition's unknown bump on a shard record of shared reach is handed to [RB-retirement](RB-retirement.md) while its request covers the record's tenure; on a shard record of single reach (`Reach::Instance` or `Reach::Attached`) it opens no retirement, and the writer reaches its fresh acquisition again on a rerun as owner of the active volume at `E = 0`, continues a fresh acquisition on its own acknowledged bump to `E = 1` while that incarnation runs, or reaches its same-host restart on a new incarnation as owner of the active volume at `E > 0`; where step 3 cannot compare the held bump, the recorded owner's entry passes step 4's serving check; or step 3 records its later-tenure deviation and stops, or the procedure stops at the indicated handoff or escalation, including the [recovery blocker procedure](RB-blocker.md). The operator retries no write. |
| Applies to / excludes | A restart's attempt bump or closing write, a takeover's compare-and-swap, a fresh first acquisition's writes or a planned transfer write that the store client returned as unknown: its reply was lost or timed out, the store throttled it, or a later request of the same write was refused or not sent behind one that was throttled or had no answer. Also the one record read for a denied call that RB-blocker refers here: its writer and the write's outcome stay unknown. Excludes a write that the store client returned as refused (see [RB-hold-store](RB-blocker.md#a-restart-held-on-a-store-error)); a refusal of one request behind an earlier one of the same write is no such return. |
| Entry conditions | Alarm `unknown-recovery-write`, the blocker `RestartHeld` on a shard's row, a planned exit that reads `restarting-transfer-unknown`, or the referral of [RB-zone-return step 2](RB-zone-return.md#step-2-confirm-nothing-was-replaced) for a held restart's entry that the owner's report holds behind another blocker of the shard's row, or the referral of [RB-blocker's section on a restart held on a store error](RB-blocker.md#a-restart-held-on-a-store-error), for a hold with no entry whose denied bump or closing write can have an earlier request; the denied call's key names the shard. |
| Global abort | A step would retry the write, issue a device command, or act on a record read issued before the unknown reply. Stop and escalate. |
| Required access | Read access to the host reports (`{report_viewer}`) and to the store table `{store_table}` (`{store_read_role}`). The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` decides every step; every step is READ-ONLY. |
| Highest effect and overlays | READ-ONLY |
| Execution ownership | `{oncall}` executes; a second engineer may observe. |
| Verification | A shard-record read issued after the unknown reply, and a later host report that shows the end the record decides: the restart's outcome; where step 3 or step 4's watch read the writer's former standby as owner at a later `E`, behind a restart's unknown bump, a restart that step 4's first branch watched or a fresh acquisition's unknown confirm, the record naming that host owner, which passes [the serving check](README.md#the-serving-check); after a takeover write that did not commit, the writer in its standby wait; for a fresh acquisition's unknown first bump on a shard record of shared reach, the handoff to [RB-retirement](RB-retirement.md), with a record read that still holds the read `E`, beside the entry still parked on its request where a report carries one (the park of a fresh acquisition offers the entry of its request ahead of each of its waits, [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request)), or with a record read that names this host owner at `E + 1`, which shows the bump and not the park's end: the park ends at a role read of its own, and the restart's retained refusal is then RB-retirement's to rule; for a `retention` refusal whose bump committed, the restart of step 4's first branch or its `local` refusal, or, where no report shows either by the end of step 4's wait, that step's Deviation for a restart that reports nothing; for a fresh acquisition's unknown first bump on a shard record of single reach, a record read that holds `E = 0` beside the outcome of the fresh acquisition the host runs again, or a record read that names this host owner at `E = 1` or above beside the outcome of its same-host restart, which bumps again, with no retirement request in either case; for a fresh acquisition's unknown enrollment write, the outcome of the fresh acquisition the host runs again; for a later tenure (step 3's deviation), the record read that names a third host or a later generation, and the writer's entry in its standby wait (`entries.phase` `standby`) under a third host, reading `entries.ended` `retired` under a later generation, still parked where a fresh acquisition parked on its request and a report carries its entry, or reading `entries.ended` `deposed` where one of its sequences was already running or its tenure had withdrawn for a transfer of unknown outcome. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the record read stands as evidence, the entry reads as step 1 read it, and the handoff to [RB-blocker](RB-blocker.md) or the escalation is recorded. For the denied call: the saved item and the escalation; no report entry was read. |
| Escalation | `{escalation_store}`; `{escalation_owner}` for a first start whose record reads `attempts: 0` and names no spare. |
| Entry points | `unknown-recovery-write` (page); the blocker `RestartHeld` in `status.json`, a held restart's diagnostic entry; `entries.ended_exit.status` `restarting-transfer-unknown` in an entry of the volume's next process (seen through `exit-restarting`, the deploy route's row), or `entries.exit.status` with that label in the ended process's own entry, which no row reads; RB-zone-return step 2's Deviation, with the owner's report entry it read; the referral of [RB-blocker's section on a restart held on a store error](RB-blocker.md#a-restart-held-on-a-store-error), for a hold with no entry whose denied bump or closing write can have an earlier request; the denied call's key names the shard. |
| Evidence | What opened the procedure, as it was read (the alarm record, the blocker's row or the report entry that was seen); the shard record's raw item with its `ver` and its read time, for each read of it, or the reply as it came with its read time and any `ver` where it held no usable item; and the host report entry where it was read, all kept with step 1's operator times and order of observations, request issues and replies in `{evidence_store}`. |

The recorded-holder exit in [step 4](#step-4-follow-the-record-to-its-host) rests on the restart's lineage arm
(`failover/restart.rs`, `Check::Lineage`). The index entry anchors `pub enum Lineage`: `check` refuses the index
when the symbol is renamed or removed, and once a rehearsal records the action digests, a change of
`failover/restart.rs` reads the entry STALE.

## What the code does

The store client adopts a value only from its own acknowledged write, and a request whose outcome is unknown may
still commit after the client issues the next request (SERIAL-ISSUE in `storage/store/client.rs`). Each sequence
acts on that rule without an operator:

- A restart whose attempt bump returns unknown holds (`Check::Bump`, `next = hold`). The driver start, the ready
  wait, the host ID set and Report #1 run before the bump; the refusal issues no later device command, so the
  attempt sends no preempt, Register or Report #2, and the reservation stays as Report #1 showed it. No later read of the shard record licenses the bump's session (NoEpochReuse in `failover/restart.rs`): the
  next incarnation's restart takes a session only from its own acknowledged bump.
- A takeover whose compare-and-swap returns unknown ends the attempt with no device command
  (CAS-BEFORE-DEVICE in `failover/takeover.rs`). `Takeover::next` returns the same-host restart, so the host
  ends the incarnation `Rerun::Takeover`. The next incarnation reads its role from the record: while the record
  names the predecessor it enters the standby wait, and while the record names this host it runs the same-host
  restart (`host/exit.rs`).
- A planned transfer write that returns unknown leaves the outgoing owner withdrawn. It reads the shard record
  from a view issued after the outcome: a record at its own tenure restarts once (`restarting-transfer-unknown`),
  a record at a later tenure ends it `Deposed` (TRANSFER-OFF-POLL in `host/duties_roll.rs`).

The owner process starts these sequences: `recover` in `host/recover.rs` runs the restart or the fresh acquisition
by the role it read, and `stand_by` runs a waiting host's takeover. Outside test code one program calls the two,
through `incarnate`: a lab build of `kestrike-owner`, by its word `run`. It runs the restart
and the fresh acquisition. It runs no takeover: on a host that the records name standby, its run ends with status 7
ahead of the wait's first role read. NOT KEPT where that end leaves a device in reach of memory on a host that its configuration lists as one that may run with no IOMMU and whose start read no IOMMU that contains its devices: such a run ends with status 13, or with status 8 where a line of the run was not written whole, by the row `the undo behind a standby's run` of the case `an_end_with_an_unproven_stop_leaves_its_files_and_the_mark_on_a_listed_host` in `crates/kestrike-aws/src/bin/kestrike-owner/run/tests.rs` and by `written` in `crates/kestrike-aws/src/bin/kestrike-owner/run/lines.rs`; on a host whose IOMMU contains its devices the process does not end behind such an end, and the status is kept where the release proved each stop and each line was written whole; [the first row of RB-hold-device's table](RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of) holds the account. A lab run that ends on a store reply of unknown outcome ends with status 9, and
the next start waits for a person's `reset` ([RB-activation](RB-activation.md)). The `reset` empties the store's
records, so no start behind it reads the record of the unknown write. NOT KEPT, of the status 9 and of the wait for a `reset` above, where a stop of a device stays unproven ahead of the incarnation's return, or where the process ends at the teardown's deadline or behind an unwind: the run then ends with status 13, which does not stop the supervisor's restarts, and a line that names the reset can be missing, by the serving turn and the stop behind it in `tenure` of `crates/kestrike-aws/src/bin/kestrike-owner/run/tenure.rs`, by `Unproven::hold` of `crates/kestrike-aws/src/bin/kestrike-owner/run/hold.rs` and by the reader of the cycle flag, `Composed::raised` of `crates/kestrike-aws/src/bin/kestrike-owner/run/ranges.rs`; it is kept where the bring-up returned its report. Behind status 13, with a line that names the reset or with none, the act is the one of [the page on known failures](../../known-failures.md#when-a-clean-stop-is-not-shown).

A deployed owner is kept from both by the host gate. Each of the two takes a `HostGate`, and a default build
compiles no constructor of one (HOST-GATE), so its `kestrike-owner` refuses every invocation with
exit status 2 and opens no device, table or store. The takeover takes a `StandbyGate` as well. No
production binary runs an owner process ([reading a host report](README.md#reading-a-host-report)): outside the
report file of a lab host, no entry this runbook reads exists before the change that ships one
([RB-activation](RB-activation.md)).

**A restart held on an attempt bump with an unknown reply does not clear by itself.** The owner's restart refuses
with check `bump`, next `hold`, store class `unknown`, and holds. Nothing in the host or the reconciler runs the
restart again: the rerun is the supervisor's, and no supervisor ships on this tree
([RB-activation](RB-activation.md)). The host agent latches the held incarnation's final status
(HELD-RESTART-LATCH in `host/agent.rs`), through the next incarnation's `Starting` status for at most the restart grace: each host report, but for one that [leaves it out](README.md#an-entry-that-a-report-leaves-out), seals one diagnostic entry for it, with `entries.phase`
held, `entries.ended` `held` and the refused recovery part, so `unknown-recovery-write` pages once for a fault that stands across reruns shorter than that grace
where the agent takes each rerun's final status and every accepted report of that time carries the entry. A missing entry shows nothing: step 1 looks the entry up once for each selection. Where it is missing, keep the alarm or the referral and the deciding record, and take no writer from the owner that the record names now. The grace counts from the first `Starting` status labelled held
that the agent takes behind the latched status, or from the notice that the supervisor of a lab build gives its
agent of a later incarnation's first status it refuses for its link version, where the agent takes that notice
first (no default build gives one), and a rerun whose final status the agent does not take leaves
that count running through the rerun behind it, so the entry can end and the row page again though each rerun
ended inside the grace. A sync that supports the latch no longer ends the entry as well (step 4). While the
owner reads live the reconciler shows the blocker `RestartHeld` on the shard's row (HELD-RESTART in
`failover/zone_loop/plan.rs`), except on a row that carries a blocker the plan names ahead of the owner's hold.
`StandbySilent` is one, on the row of a shard whose named standby the loop reads silent. For a standby with no
wait entry the loop makes that
reading only beside an owner whose report does not read `health` `unhealthy`, which a held owner's host seals
(HOST-HEALTH in `host/agent.rs`), so the blocker stands beside a held restart only in a report whose health
reading has yet to follow its entry. For a standby whose host reads `health` `unhealthy` on its
last three accepted reports the loop makes the reading whatever the owner's report reads, except while
that standby's own takeover of the shard is due or running, for the fence's bound and one silent window at most
(`takes_over` in `failover/zone_loop/plan.rs`). Past that wait the blocker stands beside a held restart for as long
as that count stands. The owner's entry and the page show the hold in both. The entry's tenure is the `(g, 2E)` of the record the restart read and
names no session. Where the shard record names a standby on another host, the host-health rule reads the latched
process held, the host's health bit reads false, and that standby's waiting process takes the shard over once
([RB-blocker](RB-blocker.md#a-held-owner-on-a-live-host);
`a_restart_held_after_an_unanswered_bump_is_taken_over_by_its_named_standby` in `host/agent_composed_tests.rs`).
The record then names the writer's former standby owner at a later `E` with no standby, and step 3 routes it to
step 4's branch for that successor. The agent keeps the latch in memory only. After restart the latch is empty.
The new agent can report the held incarnation again if it receives its final held status, has accepted no newer
incarnation for the volume, and either has not yet synced or its last sync supports that status.
Treat service as unverified until the recorded owner's entry passes the serving check
of step 4, and read the absence of this alarm as no evidence that no restart is held.

So the operator's job is to read, confirm that the record decides, and not to write.

### Capturing a shard-record read

Every read of the shard record in this runbook is one capture: step 1's two reads, a read that step 2 repeats
and each read of step 4's watch. A capture makes one strongly consistent request and saves its whole typed reply
once, with the times of its issue and of its reply. The commands of
[reading a store record](README.md#reading-a-store-record) keep no reply, and a second request is another
observation, so this runbook reads by the two forms below, in bash. Run both in one directory kept for this
procedure's evidence. Neither form makes that directory: make it once, as
`mkdir -m 700 -- <directory>` with `<directory>` an absolute path, and enter it with `cd -- <directory>` in each
shell that runs a form. Enter a form whole, then type or paste its one line where it waits. Each form exports
`LC_ALL=C` behind its unsets, as the store read does, so its own checks and each program it starts, `date`, `sed`,
`jq` and `base64` among them, run under the C locale.

The capture takes the key `shard#<shard>`:

```bash
(
  shopt -u nocasematch; umask 077; set -C
  unset -n LC_ALL pk probe refusal expected issued replied base &&
  unset -v LC_ALL pk probe refusal expected issued replied base &&
    export LC_ALL=C && IFS= read -r pk || { echo 'key refused'; exit 2; }
  probe=0; refusal=$(printf x | kestrike-record "$pk" 2>&1) || probe=$?
  expected="kestrike-record: the 1 bytes do not decode as the record of $pk"
  case $probe in
    1) [ "$refusal" = "$expected: Length" ] || probe='no decoder';;
    0|2) probe='key refused';; *) probe='no decoder';;
  esac
  [ "$probe" = 1 ] || { refusal=${refusal%%$'\n'*}
    printf '%s\n' "$refusal" >&2; echo "$probe"; exit 2; }
  [[ $pk == shard#* ]] || { echo 'key refused'; exit 2; }
  issued=$(date -u +%Y%m%dT%H%M%S.%NZ) && base=shard-${pk#shard#}.$issued &&
    : > "$base.reply" || { echo 'read failed'; exit 2; }
  echo "pk: $pk"; echo "issued: $issued"; echo "saved: $base"
  AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb \
      get-item --profile {store_read_profile} --region {region} --table-name {store_table} \
      --consistent-read --key "{\"pk\":{\"S\":\"$pk\"}}" \
      --return-consumed-capacity TOTAL --output json >> "$base.reply" ||
    { echo 'read failed'; exit 2; }
  replied=$(date -u +%Y%m%dT%H%M%S.%NZ) &&
    printf 'pk: %s\nissued: %s\nreplied: %s\n' "$pk" "$issued" "$replied" \
      > "$base.read" || { echo 'read failed'; exit 2; }
  echo "replied: $replied"
)
```

The capture makes the decoder's key check as the store read does and prints `pk:` with the key it read,
`issued:` and `saved:` with the name it saves under. It then makes the one request and prints `replied:`. The
reply's bytes stand in `<name>.reply` as they came, and the key with the two times in `<name>.read`. The capture
creates both files new, writes each once and refuses a name that exists. `key refused` and `no decoder` end it
ahead of the request, as in the store read, and where the key check ended it, the check's first line stands
ahead of the word on standard error; a key of another kind than a shard record's prints `key refused` with no
such line, since the decoder takes it.
`read failed` leaves the record unread: the request failed, or a
file could not be created or written, which the message on standard error names; what the request printed stays
in `<name>.reply`. The request asks for the consumed capacity and for JSON output, so a reply that holds no item
is still a JSON object, and an empty output is no reply.

The check takes the name the capture printed and makes no request:

```bash
(
  shopt -u nocasematch
  unset -n LC_ALL base pk ver val fields s &&
  unset -v LC_ALL base pk ver val fields s &&
    export LC_ALL=C && IFS= read -r base || { echo 'no capture'; exit 2; }
  pk=$(sed -n '1s/^pk: //p' "$base.read") && [ -n "$pk" ] ||
    { echo 'no capture'; exit 2; }
  jq -e -s 'length == 1 and (.[0] | type == "object"
      and (.ConsumedCapacity | type == "object"))' "$base.reply" > /dev/null ||
    { echo 'item unreadable'; exit 2; }
  jq -e 'has("Item")' "$base.reply" > /dev/null ||
    { echo "no item: $pk"; exit 2; }
  jq -e --arg pk "$pk" '.Item | type == "object"
      and (.pk | type == "object" and keys == ["S"] and .S == $pk)
      and (.ver | type == "object" and keys == ["N"] and (.N | type == "string"
        and test("\\A[1-9][0-9]{0,19}\\z")
        and (length < 20 or . <= "18446744073709551615")))
      and (.val | type == "object" and keys == ["B"] and (.B | type == "string"
        and test("\\A(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/][AQgw]==|[A-Za-z0-9+/]{2}[AEIMQUYcgkosw048]=)?\\z")
        and length > 0 and (length / 4 * 3
          - (if endswith("==") then 2 elif endswith("=") then 1 else 0 end)) <= 409600))
      and (.wid | type == "object" and keys == ["B"] and (.B | type == "string"
        and test("\\A[A-Za-z0-9+/]{21}[AQgw]==\\z")))' "$base.reply" > /dev/null ||
    { echo 'item unreadable'; exit 2; }
  ver=$(jq -r '.Item.ver.N' "$base.reply") &&
    val=$(jq -r '.Item.val.B' "$base.reply") &&
    printf '%s' "$val" | base64 -d > /dev/null ||
    { echo 'item unreadable'; exit 2; }
  cat "$base.read"; echo "ver: $ver"; set -o pipefail
  fields=$(printf '%s' "$val" | base64 -d | kestrike-record "$pk") ||
    { s=$?; echo "val: $val"; exit "$s"; }
  printf '%s\n' "$fields"
)
```

The check reads the key from `<name>.read` and the reply from `<name>.reply`. `no capture` means the name holds
no saved key, or the shell holds one of the check's names, `LC_ALL` among them, read-only: make the check again
in a new shell. `item unreadable` means the saved reply is not one JSON object with its consumed capacity, or its
item fails step 2's envelope check. `no item:` and the key is a reading: the reply holds its consumed capacity
and no item. Each of the three ends with exit 2 and decodes nothing. Behind the envelope check the commands
print the saved key and times and `ver:`, then the decoder's lines for the saved `val`. Where the decoder
refuses the value they print the `val:` line and end with the decoder's status, as the store read does. Compare
the decoder's `key:` line with the key of the capture. Versions compare as numbers by the `ver:` lines, and
values at equal versions as bytes by the `Item.val.B` strings of the two saved replies.

### Step 1: Identify the write

- **Effect:** READ-ONLY
- **Precondition:** an `unknown-recovery-write` alarm, a shard row whose blocker reads `RestartHeld`, a report
  entry whose `entries.exit.status` or `entries.ended_exit.status` reads `restarting-transfer-unknown`, an
  `exit-restarting` ticket whose label reads `restarting-transfer-unknown`, RB-zone-return step 2's referral
  with the held restart's entry it read in the owner's report, or the referral of RB-blocker's section on a restart
  held on a store error, for a hold with no entry whose denied bump or closing write can have an earlier request; the denied call's key
  names the shard.
- **Target proof:** the series of the alarm, or of the ticket `exit-restarting`, names the writer host, the shard and the volume; for the blocker, the
  shard's row names the shard, and the host and volume are the owner and active volume its shard record names;
  for the entry of RB-zone-return step 2's referral, the shard and the volume are the entry's and the host is
  its report's writer; for the denied call of RB-blocker's referral, the key names the shard, and nothing names the writer: the owner that
  the record names now is no evidence of it;
  for a planned transfer seen in a report entry, the entry names the shard (`entries.shard`) and
  the volume (`entries.volume`), and its report names the writer host.
- **Action:** this step reads the record, then the report entry, then the record again. First read the record
  of the shard that the series of the alarm or of the ticket names (for the blocker, the shard its row names; for a planned transfer
  seen in a report entry, `entries.shard` of that entry), strongly consistent, by
  [the capture](#capturing-a-shard-record-read) with the key `shard#<shard>`. It saves the whole typed reply once,
  with the times of its issue and of its reply, before any other read or act; step 2 checks and decodes the saved reply. The denied call of
  RB-blocker's referral takes this one read, with the key that the call names, and looks up no report: check and decode
  the reply as step 2 states, record the item as an observation at its time with the writer and the outcome of the write
  as unknown, take no later step, and stop at the header's Escalation, `{escalation_store}`. Every other write goes on. Then read the host
  report entry of that series ([reading a host report](README.md#reading-a-host-report)). For the blocker the
  series is the owner's host and the active volume that the decoded record names: read that entry after step
  2's decode.
  For the alarm `unknown-recovery-write`: `entries.recovery.kind` (`restart`, `lineage`, `takeover` or `fresh`), `entries.recovery.check`,
  `entries.recovery.store` and `entries.recovery.next`, with the report's `writer.boot` and `sequence`. The firing
  names the report that raised the page by those two (`Fired` of the reference evaluator in
  `failover/report/alarm_tests/mod.rs`), and only that report's entry gives the kind and the check of the write that
  paged. An entry of a later report that reads `unknown` can be a second write's: a fresh acquisition whose confirm
  has no known outcome starts again, and the bump of that start can end the same way. Keep such an entry under its
  own boot and sequence and record the kind and the check of the write that paged as unread, as where no readable
  report holds an entry of the volume. Step 3's comparison then holds for the write that an entry names and says
  nothing of the one that paged. For a planned transfer: `entries.exit.status` and the
  exit's operation, or, in an entry of the volume's next process, `entries.ended_exit.status` with
  `entries.ended_exit.operation` and `entries.ended_exit.tenure`, where the ticket `exit-restarting` reads it; a
  planned transfer's unknown outcome lives in the exit, and the ended process's own entry sets no
  `entries.recovery.store`. An entry that carries `entries.ended_exit` is a later process's: its recovery fields
  report that process's own recovery, and an `unknown` store class there is a write of its own with its own path
  through this procedure, no evidence about the transfer. Where the transfer was seen in a report entry, keep that entry and
  its `entries.exit.operation`, or its `entries.ended_exit.operation`, as they were seen: an entry read behind the
  record whose exit and ended exit name another operation, or that holds neither, is another observation. Record it apart; it is no evidence of the write
  that was seen, and the step goes on with the entry as first seen and the record. On this direct-transfer
  path keep the opening report's `writer.host`, `writer.boot` and `sequence` with the first-seen entry.
  Where the ticket `exit-restarting` opened the procedure, the first-seen entry is the one of the report that
  fired, as [RB-route-deploy step G1](RB-route-deploy.md#step-g1-read-the-alarms-series) read it. Where that step
  recorded the operation and the tenure as unread, keep the ticket's record with its label and the firing's
  writer host, writer boot and sequence, record that the carrying entry was not read, and go on with the record
  reads: the transfer's operation and tenure stay unread, and no later entry stands in for the one that fired.
  It is the transfer entry in the Expected invariant. A later entry can corroborate that exit only for the same
  host, shard, volume, tenure and operation with status `restarting-transfer-unknown`; for an ended exit the
  tenure is `entries.ended_exit.tenure`, the ended process's, and the entry's own tenure is the next process's. Keep a different tenure
  or status under the same operation apart as well. If the readable report omits the entry, record its absence
  and keep the opening entry. For the order of record reads on this path, the completed lookup then counts as
  the initial entry read. Behind the entry's read,
  read the record again, strongly consistent, by a capture of its own, which saves that
  reply as well, whatever time the report states: that time is the later of its writer's best-effort
  wall-clock reading and its previous stamp in this boot and does not
  order against the time of the operator's read. The reread follows the entry read; where the opening evidence
  or the entry showed this write's unknown reply, it follows that observation. A record read issued before the unknown reply is no
  evidence. Step 2 decodes each saved item. Apply its envelope check before using an item,
  its shard, namespace and table-instance conditions before using decoded fields to choose an entry or tenure,
  and its checkpoint comparison before using a later item to decide tenure or reselect an entry. The item saved last
  decides only as step 2 states.
  Where a later item's `ver` is below an earlier saved item's `ver`, or equals it over other bytes of `val`, or
  where step 2's decode of a later item names a lower generation, or a lower attempt count at the same generation,
  than an earlier item's decode, the reads conflict: keep every item, decide no tenure from them, and take step 2's
  Deviation for conflicting reads. For the
  blocker, where an item read again, in this step or in a repeat of step 2, names another owner or another
  active volume than the item that chose the entry, or a tenure that the entry cannot stand at (a held
  restart's entry matches at the record's `(g, 2E)` or one attempt below it), keep what that entry read showed
  as evidence and read the entry of the owner's host and active volume that the later item names. Judge
  this step's Deviation ahead of step 3 on the deciding item, the lookup result and the saved evidence of the
  held attempt, even if already judged. For each blocker lookup use the named owner's entry for the item's
  shard and active volume at `(g, 2E)`. The diagnostic of a restart held on an unknown bump may instead match
  at `(g, 2E - 2)` for the hold, not for takeover or service. Keep a mismatch or the absence of an entry as
  a separate observation; do not count either as a match to that item. Keep a different unknown write separate
  even at a matching tenure. Reselect once for an item that meets the change above, including on a step 2
  repeat; it is a new selection, not a retry. A match does not establish present service. The former-standby
  branch requires evidence that the record names the held writer's former standby owner at a later `E`.
  Selecting the entry asks no further record read for the original attempt; the saved read is not thereby
  known to follow a different unknown reply first seen in that entry.
  Neither the record's read nor the entry's read leads to a write by hand or to a retry of the write: the
  record decides (step 3), and the operator writes nothing.
- **Expected invariant:** the record read, issued after the unknown reply, returns one item with its `ver`;
  the entry of an `unknown-recovery-write` alarm reads `entries.recovery.store` `unknown`, and its kind names the
  sequence whose write is unknown; the transfer's entry, or the ticket's firing where that entry was not read, reads `restarting-transfer-unknown`.
- **Timeout:** the record read: step 2's Timeout, its one repeat after a store error included. The report
  entry's read: none.
- **Deviation:** the record read fails: step 2's Deviation applies, and this step starts again at that read.
  A record read answers with no item, or with an item that fails step 2's envelope check: the reply names no
  tenure. Save the reply as it came, decide nothing from it, and take step 2's Deviation for that reply.
  For `unknown-recovery-write`, the entry now reads another class in `entries.recovery.store`, as where a later entry of the writer superseded
  the one that fired the alarm: keep the alarm record as the evidence of the unknown write, and route the later
  entry by its own labels through [step 3 of RB-blocker](RB-blocker.md#step-3-open-the-section-of-the-check),
  whose table reads the shard record's reach and the entry's `entries.recovery.next` beside its check and its kind
  and takes the first row that matches. An entry of kind `fresh` and check `confirm` takes one of three rows there.
  Beside a shard record of single reach, with `next` `stop` or `restart`, it is that sequence's failed reread or
  Confirm and goes to [a single-reach sequence that refused](RB-blocker.md#a-single-reach-sequence-that-refused).
  With `next` `flip` it asks for a retirement and goes to [RB-retirement](RB-retirement.md). On a shard of shared
  reach with `next` `stop` or `restart` it goes to
  [a fresh acquisition that refused with no retirement request](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request),
  whose `log` branch escalates. Every other entry takes the row of that table that its labels match: the
  [store hold](RB-blocker.md#a-restart-held-on-a-store-error) is the row of a store class other than `unknown`
  with `next` `hold`. For the blocker: where the deciding item and the
  saved evidence of the held attempt establish a third host or a later generation, take step 3's Deviation.
  For the former-standby branch the saved evidence must tie the deciding item to a direct takeover from the
  held writer by its named standby on that shard and active volume, at the same generation and a later `E`.
  For example, the writer's held entry and another owner's matching completed takeover one attempt above it
  in that generation show direct succession. A matching `takeover` entry by itself does not identify its
  predecessor; a later `restart` or `lineage` does not undo a succession already shown for the deciding item.
  With that direct succession established:
  Record the row as it was read and the record's `(g, owner, E)`, and take step 3's branch for
  the former standby. Where the lookup finds no matching held entry for the original attempt and reads no takeover,
  or returns a takeover not linked to the held attempt, use the fallback below unless the evidence proves one
  of the preceding routes. Keep an unlinked entry apart and the supplied row as read. The lookup does not
  establish that the published blocker cleared. A later row could differ for several reasons:
  the agent's latch cleared (an agent restart, a sync that supports the latch no longer, a status of the next
  incarnation other than a `Starting` status labelled held, or the restart grace behind that incarnation's
  `Starting` status or behind the notice that a lab build's supervisor gives of that incarnation's refused
  status, or, on a lab host, a `reset` or another cut that leaves the supervisor's record file shorter than its supervisor's own appends left it ([RB-blocker](RB-blocker.md#a-restart-held-on-a-store-error))),
  the record names another owner, the owner no longer reads live,
  or a blocker the plan prints first hides this one. Record the current owner from the shard record.
  Name the writer only from evidence of that held attempt: the held restart's entry or the alarm's series.
  Where that evidence names the writer, take a writer-relative branch of step 3 only if its required roles are identified;
  otherwise record the tenure without attributing a change to the write. If the writer is unidentified, record
  the writer as unknown and attribute the write to no host: steps 3 and 4 each state the branch for an
  unknown writer, which compares the record with no write and watches the host the record names owner.
- **Retry or reconcile:** the record read repeats as step 2's Retry or reconcile states. The report entry's
  read is not retried. On the blocker path make one new lookup for each replacement that changes the selection
  as stated in the Action.
- **Rollback or roll-forward:** none; nothing changed.
- **Evidence:** the shard record's raw item with its `ver` and the time of its read, for each read of it, as its capture saved them in `<name>.reply` and `<name>.read`, then,
  where the entry was read, the report entry's fields, its report's sequence number and the time its report states.
  Keep the operator's time and event order for the opening observation, each entry read and each store request's
  issue and any reply received, including repeats. Link each saved reply to its request. Identify which observation,
  if any, showed this write's unknown reply and which store reply, if any, decided the tenure. This order does not
  date the commit.
  Where the procedure stops before the follow-up entry is read, as at step 2's decode for the blocker, what opened the
  procedure as it was read (the alarm record, the blocker's row or the report entry that was seen) and a note
  that no follow-up entry was read. A reply with no usable item is kept as it came, with its read time and with its
  `ver` where it holds one.

### Step 2: Read the shard record

- **Effect:** READ-ONLY
- **Precondition:** step 1 named the shard and saved the item of each read of its record.
- **Target proof:** the item key is `shard#<shard>` (`storage/store/dynamo.rs`, `fn text`), the shard of
  step 1.
- **Action:** check and decode each reply that step 1 saved, by [the check of a capture](#capturing-a-shard-record-read),
  which runs on the saved reply and makes no request. It makes the envelope check below and decodes the saved `val` with `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record) states the decoder's lines and its build), which prints the record's `(g, owner, E)` in its `generation:`,
  `owner:` and `attempts:` lines and its standby in its `standby:` line.
  Step 1 made the first read of the record, so this step makes no first read. It decodes each saved item, not the last alone: step 1's comparison of
  generation and attempt count needs the decode of the earlier item and of the later one.
  On every shard-record read, including step 4's watch, check the item before using a version or decoding a value: each such read is a capture, and the check of the capture makes this check on the saved reply.
  Each of these attributes must have its one indicated tag with a string value: `pk` (S) equal to the requested key,
  `ver` (N) a positive u64 in canonical decimal, and `val` and `wid` (B) in canonical standard base64, decoding to at most
  400 KiB and exactly 16 bytes respectively. Compare versions as numbers and values at equal versions as bytes.
  A value used to select an entry must decode as the requested shard; so must every saved value before deciding
  tenure. If a decode fails or names another shard, including on a repeat, take this step's Deviation. Compare
  decoded namespaces before comparing counters. Even for the first blocker lookup, the evidence must tie each read
  used to this write's table instance and its decoded namespace must match that instance. The tie is the
  `Table.TableId` that `describe-table` returns under the capture's own profile, Region and table, equal to the one
  the running reconciler printed ([reading a store record](README.md#reading-a-store-record)). If the namespaces differ
  or either check fails or cannot be made, keep the replies and take this step's Deviation without choosing an
  entry or tenure. A name and matching namespaces do not establish the instance: a restored copy can keep the same
  bytes. For the read behind the entry and each repeat with a prior item, also compare consecutive decoded items
  in read order by the client's last-observed checkpoint rule (`check_presence`). For example, at a higher version
  in the same generation with nondecreasing attempts, a named checkpoint below the preceding named checkpoint in
  `(session, capture)` order conflicts. If the comparison fails or cannot be made, take this step's Deviation
  before using the read to decide tenure or to reselect an entry.
  The final record read behind step 1's initial entry read decides the tenure if it was issued after this write's
  unknown reply, its item is usable and decodes, and the comparisons pass. An earlier item decides none; for the
  blocker, the decode of the first item chooses the entry that step 1 reads. A read this step repeats (Retry or
  reconcile) is the same strongly consistent read, made by a capture of its own. The capture saves a usable item raw with its read time and `ver`. If the reply
  holds no usable item, the capture saves it as it came with the read time and any `ver`: take this step's Deviation. A usable
  item, once decoded, decides in place of the previous item if the read follows step 1's initial entry read, was
  issued after this write's unknown reply, and the comparisons pass. For a transfer first seen in a report or through the ticket `exit-restarting`, and for a page
  `unknown-recovery-write` with no entry of the volume in a readable report, both entry-read
  conditions above use completion of the initial lookup in the writer's readable report if it omitted the entry.
  Where that lookup ended with no readable report, they use the time of that end: record it with the cause, and
  issue the second record read behind it.
  For the blocker, step 1's Action reads the entry again where the repeat's item names another owner, another
  active volume or a tenure that the entry cannot stand at. Match the result against the repeat's item as in
  step 1. Apply its missing- or unmatched-entry rule where needed and judge step 1's Deviation again.
- **Expected invariant:** the record names one `(g, owner, E)` and at most one standby.
- **Timeout:** the read's own deadline; repeat once after a store error.
- **Deviation:** the commands print `read failed`, and the message on standard error names the store or the read's
  deadline and refuses no right: the store is unavailable; follow [RB-store-degraded](RB-store-degraded.md) and
  return here when reads succeed. They print `read failed` with any other message: the fault is of the
  operator's side, a file the capture could not create or write, a profile that does not resolve, credentials
  that have expired or a role that may not read the table among them, and the record is unread; correct the fault, and read again. They print `key refused`
  or `no decoder`: the record is unread; correct the key or the decoder's build, and read again. On any
  shard-record read, distinguish an absent item from a malformed one: the commands print `no item` where no shard
  record stands under the key, and they print `item unreadable`, or end behind the `ver:` line with another status than 0, the decoder's or the conversion's,
  where the record is not decoded. For either, keep every reply, decide no tenure and stop at the header's
  Escalation, `{escalation_store}`, with the printed lines, the decoder's message among them and the `ver:` and
  `val:` lines where the commands printed them, as
  [the store guide](RB-route-store.md#a-record-that-does-not-decode) does. The reply replaces no saved
  item, and no earlier item decides a tenure behind it. If a value fails to decode or names another shard, record
  which happened, keep the raw item with its read time and `ver`, and choose no entry from it. If a decode, target
  check or comparison fails, or the comparison cannot be made, keep every reply, decide no tenure and stop at the
  same escalation. These reads alone do not establish a restore. Follow the restore section of
  [RB-store-degraded](RB-store-degraded.md) if a restore is planned independently or its step 1 found a withdrawal
  that it routes there.
- **Retry or reconcile:** a later read is allowed and preferred; a read issued before the unknown reply is no
  evidence. A read made again after `key refused`, `no decoder` or a `read failed` of the operator's side is made twice at most; where the
  third read leaves the record unread, whatever it prints, escalate to `{escalation_store}` with the printed lines.
- **Rollback or roll-forward:** none.
- **Evidence:** the read time of each saved item or reply with no usable item, its `ver` where present and, for each item
  that was decoded, its `(g, owner, E)` and standby. Record any failed decode beside its item. Link each reply to its
  request in step 1's operator event order, including on a repeat.

### Step 3: Decide what the write did

- **Effect:** READ-ONLY
- **Precondition:** step 2's record.
- **Target proof:** the record's shard is the shard of step 1.
- **Action:** a coverage fence brings no unknown write to this step. The fencing loop takes a coverage-page
  write of unknown outcome into its next round, which reads the page and writes it again under that read, up
  to its bound of rounds; only an acknowledged write fences a page. A page that stays unfenced behind the last
  round reads `check` `coverage` of a restart, a takeover or a single-reach sequence, which
  [RB-blocker](RB-blocker.md#a-coverage-fencing-refusal) rules, or `check` `unresolved-page` of a shared-reach
  fresh acquisition, which
  [RB-blocker](RB-blocker.md#a-fresh-acquisition-that-refused-with-no-retirement-request) carries; neither has
  a store class. An entry that reads `check` `coverage` or
  `fence` with a store class reads another class than `unknown`, and step 1's Deviation sends it to the store
  hold. For a fresh acquisition's confirm and for a restart's closing write (`check` `confirm`, of kind `fresh` with
  `next` `restart` and of kind `restart` with `next` `hold`), compare nothing with the write: the unknown
  request followed the sequence's acknowledged bump and leaves the shard record's `(g, owner, E)` as that bump
  left it. The closing write stands behind the last page fence (`close` in `failover/fresh.rs`), a first acquisition
  makes it as well, and its start took no tenure whether the write committed or not. The next start is the same-host
  restart, which goes on by itself while this host's pair still holds the reservation. Each such try takes one attempt
  of the generation, of at most 2,147,483,646 (`ATTEMPTS_MAX`), and a write that stays throttled past the client's own
  repeats reads `unknown` too, so a try can be lost with no other writer, and where the registration goes between two
  tries the start parks `unheld` and a person
  takes [that section of RB-blocker](RB-blocker.md#a-restart-that-finds-nobody-holding). Read whom step 2's record names
  owner:
  - the writer, on the same generation and active volume, at the attempt that bump acknowledged or a later
    one: record it and go to step 4's first branch. A later attempt shows that a later write raised `E` and left
    the writer owner: a restart's bump, or a takeover by the writer or a transfer to it behind another owner. It
    does not show which, and it is no proof of a restart and shows nothing of the confirm. A rerun that reaches its bump takes the next `E` and fences the pages behind it (NoEpochReuse;
    [RB-blocker](RB-blocker.md#a-coverage-fencing-refusal));
  - the writer's former standby, at a later `E`: that host is the owner, by its takeover or by a planned
    transfer to it, and the record does not say which. Go to step 4's branch for the former standby;
  - a third host, or a later generation: this step's deviation.

  For every other check of a restart, a takeover or a planned transfer, compare the record with the tenure the
  write named. A fresh acquisition's other checks (`bump`, `retention` and `enroll-write`) and the checks of a
  single-reach sequence take the paragraphs below, which name this comparison where they use it. The record
  shows which tenure
  exists now, not which request wrote it: a takeover, a planned transfer over the same read, or a rerun's bump
  can each write the same successor. Record the current `(g, owner, E)`, standby and `ver`, and go to step 4 by
  the role the record names:
  - the record still names the write's starting tenure: the write has not taken effect yet and may still commit;
  - the record names the write's target tenure, or the same owner at a later attempt: a successor exists; do not
    record which request wrote it;
  - after a restart's bump, the record names the writer's former standby owner at a later `E`, with no standby
    right after the takeover or with the standby the loop designated since: that standby took the held restart's
    shard over; go to step 4's branch for the former standby.

  Exception to the comparison above for a held restart: the opening `RestartHeld` row identifies the `bump`
  check but not the tenure the writer read. Keep any such shard row as supplied: the restart held on a bump
  whose reply was unknown. Use the comparison above when the evidence identifies the writer, starting tenure
  and roles it requires. Otherwise compare the record with no write. Record the current `(g, owner, E)`, standby
  and `ver`; keep the writer as identified or, if unknown, the write as unattributed. Where the comparison lacks
  its basis, go to step 4's owner watch without attributing a change in the record to the bump.

  Exception for a transfer whose tenure step 1 recorded as unread, a ticket `exit-restarting` whose carrying
  entry was not read, and for a page `unknown-recovery-write` whose kind and check step 1 recorded as unread: compare the record with no write. Record the current `(g, owner, E)`, standby and `ver`,
  and go to step 4's last branch, the watch of the owner the record names. The ticket's writer host can own the
  shard again at a later tenure, so its name in the record does not show the withdrawn owner's restart.

  A first start whose first bump got no reply, on a shard record of shared reach, in short. No client was served
  from this volume in this generation, so no stored object is at stake. The start asks again by itself first, for
  at most 10 rounds and about 20 seconds, and pages nobody where that succeeds: it goes on and serves, or it finds
  attempt 1 of its own tenure in the record and ends, and the host's next start finishes the acquisition. The page
  `unknown-recovery-write` with kind `fresh`, check `bump` and `next` `flip` says that it did not succeed. The
  process is parked by then, and its marker makes every later start of that attachment refuse. Read the shard
  record as step 2 states, and act by its `attempts:` line:

  | The shard record reads | What it means | What you do |
  | --- | --- | --- |
  | this host, `attempts: 0` | no bump has landed, and one can still land | keep the volume and the marker; read `spare` in the record. With none, as on a new shard, escalate to `{escalation_owner}`; with one, open [RB-retirement step 3](RB-retirement.md#step-3-choose-the-exit) |
  | this host, `attempts: 1` | a bump landed, this start's or that of another process of its host. The record shows that bump and not the end of the park, which the parked process reaches at a role read of its own; the start behind it refuses `local` with `next` `flip` | the same; record the park's end only where it was observed, and refer that refusal only on evidence of its run. Ahead of an exit B, RB-retirement asks for its proof that no owner of this tenure serves |
  | another host, or a later generation | the shard has moved on | this step's Deviation |

  A new shard has no spare, and no command of this tree ends its first two rows
  ([RB-activation step 5](RB-activation.md#step-5-operator-commands-exist-for-the-gated-steps)): it has no owner
  until that road exists. Do not remove the marker, which is the host's one record of this refusal, and do not
  make the shard's records again: a write that is still out could match them. The paragraph that follows states
  the same case in full, with `check` `retention` beside it.

  For a fresh acquisition on a shard record of shared reach: the start settles a lost reply of its first bump by
  itself before it reports a refusal (`Fresh::settle` in `failover/fresh.rs`). In each round it reads the volume
  record, the shard record and the volume's listing, and while they pass the checks of a first acquisition and the
  shard record holds its own tenure at `E = 0`, it sends the bump again at the version it read. A read that gave no
  record, a listing that gave no answer or lists no instance, and a bump that did not commit or got no reply end that
  round alone, and the next round reads again. It makes at most 10 rounds. A store with a clock also has 20 seconds:
  the start reads the clock ahead of each round behind the first and ahead of each bump, and begins neither once they
  have passed. They bound no whole start: a call under way ends behind them, and the bump it sent can still be
  acknowledged and carry the start on. The work ahead of the settlement and the last pass of the coverage fence stand
  outside them too, so a start that settled its bump can show no serving status for longer than the restart grace of
  60 seconds. A store with no clock has the count of rounds alone. So an unknown first bump (`check` `bump`, `next`
  `flip`) shows one of four ends: a read found another tenure than attempt 1 of the start's own; a read found a volume
  record or a listing that a first acquisition refuses, as behind a second host's attach; the rounds or the 20 seconds
  ran out with no acknowledged bump; or the host's store client withdrew. Where a round's record reads, ahead of its
  listing, find attempt 1 of the start's own generation, host and volume with no checkpoint and no suffix, a bump
  committed, and the start cannot tell its own from the bump of a paused incarnation of its host, so it takes no
  session. It then leaves no request and no marker:
  its entry reads `check` `restart` with `next` `restart`, no alarm row reads that entry, and the host's next start is
  the restart, which finishes the acquisition where nobody holds
  ([RB-blocker](RB-blocker.md#what-the-start-tries-by-itself)). Take no step for it. An unknown bump with `next` `stop`
  on a shard record of shared reach is the bump of such a finishing start, at an `E` above 0. It leaves no request and
  no marker either, and the next start reads the record again and bumps from the `E` that it finds. The entry with
  `next` `flip` keeps its refusal and parks with a
  retirement request that holds whether or not a bump committed; open [RB-retirement](RB-retirement.md). Where the
  store client withdrew, the first role read that the park attempts ends it and the request with it, unless a stop
  request ends it ahead of that read, and RB-retirement step 3 names that road beside the `confirm` of the same kind.
  Once the record names this host owner at `E + 1`, a bump committed: this start's, or that of another incarnation of
  its host. The record does not say whose, and the marker in one state directory is no proof that another incarnation
  stopped, so RB-retirement asks for its proof on the owner before an exit B on this refusal. The park ends at a
  role read of its own, also where the marker was written: on the restart role the parked process ends as a rerun
  ([RB-retirement step 3](RB-retirement.md#step-3-choose-the-exit) names the code), and a read that fails on a usable
  store client or returns the retired role keeps the park. So this record shows a bump alone: record the park's end
  only where it was observed. The restart that follows reads the marker and refuses `local` with `next` `flip`, a
  retained refusal that RB-retirement rules, so wait for no tenure from it, and refer that refusal only on evidence of
  that run. Where the write of the local retention marker failed too (`check`
  `retention`, `next` `flip`), the request names the tenure the bump read and no later one
  (`Refused::retirement` in `failover/fresh.rs`), so the record of step 2 decides: while it still holds that `E`,
  open RB-retirement; once it names this host owner at `E + 1` a bump committed and the request is stale, so go
  to step 4's first branch, whose restart can refuse `local`
  ([RB-blocker](RB-blocker.md#a-record-read-failed-or-a-host-local-refusal)). A `retention` refusal always
  reads `next` `flip`: the fresh acquisition writes its marker only for a refusal that requests a retirement
  (RetainedRefusal in `failover/fresh.rs`). A confirm that followed the acknowledged bump and
  returned unknown refuses under its own check, retains nothing, carries no retirement request and ends the
  incarnation `Rerun::Unactivated` (`host/exit.rs`), so do not open RB-retirement on it:
  read the record's owner as the opening of this Action states, and where it names this host at the bumped `E`
  or a later one go to
  step 4's first branch. An unknown enrollment write
  (`check` `enroll-write`) leaves the shard record at `E = 0`; read the volume record (`volume#<volume id>`) for
  this host's enrollment, and the host runs its fresh acquisition again. Its confirm and fence follow the bump
  and end in a same-host restart: step 4 applies.

  For a shard whose record states single reach (`Reach::Instance` or `Reach::Attached`): no sequence of such a
  shard requests a flip (`single_exit` in `host/recover.rs`), so open RB-retirement on none of its refusals. An
  unknown bump of its restart (`check` `bump`, `next` `hold`) holds as a restart's bump does: compare the record
  as above. An unknown first bump of its fresh acquisition (`check` `bump`, `next` `stop`) ends the incarnation
  `Rerun::Unactivated` (`host/exit.rs`) with no request, and the record of step 2 decides. While it holds
  `E = 0`, the next incarnation runs the fresh acquisition again, and its bump commits only at the version it
  read. Once it names this host owner at `E = 1`, a bump committed, and the read shows the tenure that exists
  now, not which request committed: the record's binding names the incarnation whose bump committed. A read of
  `E = 1` is no proof that a restart follows. Where the bump is a fresh rerun's own and that incarnation still
  runs, it goes on to its connect and its confirm and serves as the fresh acquisition: watch its entry for kind
  `fresh` and `serving`. Where the incarnation whose bump committed has ended, the next incarnation finds
  `E = 1` and runs the same-host restart, which bumps again: go to step 4's first branch. An unknown
  enrollment write (`check` `enroll-write`, `next` `stop`) leaves the shard record at `E = 0`, as above. An
  unknown confirm of the fresh acquisition (`check` `confirm`, `next` `restart`) followed its acknowledged
  bump: read the record's owner as the opening of this Action states. An unknown coverage write reaches this step as
  no entry of its own: the fencing loop reads it as an unresolved page (`check` `coverage` with no store
  class), so `unknown-recovery-write` does not fire for it, as the opening of this Action states for the
  shared sequences. A `confirm` that parks
  (`entries.ended` `refused`, `next` `stop`) is another case: the acquisition's read of the shard record behind
  that write failed, or read a record of its own tenure that breaks a successor rule, and
  [RB-blocker](RB-blocker.md#a-single-reach-sequence-that-refused) carries it.
- **Expected invariant:** whatever the record shows, no session exists from the unknown write; a session comes
  only from an acknowledged bump of the host's next restart or, for a shard record of single reach at `E = 0`,
  of its next fresh acquisition.
- **Timeout:** none.
- **Deviation:** the record names a third host or a later generation: a later tenure exists. Where the unknown
  end ended the writer's incarnation, the next one reads its role from the records (`classify` in
  `host/recover.rs`): a third host owner on the same active volume leaves the writer unnamed, in the standby wait
  (`entries.phase` `standby`), and a later generation, whose record names another active volume, parks it with
  `entries.ended` `retired`. A fresh acquisition that parked on its request rereads its role each view period:
  under a third host it leaves the park for that standby wait, and under a later generation it stays parked on
  the request. Only a sequence that was already running refuses `Deposed`, and a tenure withdrawn for a transfer
  whose write returned unknown ends `Deposed` if its own first deciding view issued after that outcome
  shows a later tenure of this shard (step 4). If step 1 kept `restarting-transfer-unknown` for that writer's
  tenure and operation, keep that exit: it chose a rerun, not `Deposed`. Record the current tenure; leave the
  withdrawn writer's end unverified where its evidence is missing. Stop.
- **Retry or reconcile:** do not ask the writer to repeat the write. Never write the record by hand.
- **Rollback or roll-forward:** none.
- **Evidence:** the decision and the fields that support it.

### Step 4: Follow the record to its host

- **Effect:** READ-ONLY
- **Precondition:** step 3's decision.
- **Target proof:** the roles the record of step 2 names: its owner, and the writer's place in it where
  step 3 established that role. In the last branch the recorded owner alone is the watch target.
- **Action:** watch the next host reports for the shard, by what the record names; the operator issues nothing.
  Every shard-record reread in this step, including at timeout, uses step 2's strongly consistent read and its
  tests for a deciding item. Keep the evidence identifying the original write as step 1 read it. Save the item or
  the reply without a usable item as step 2 states. Keep a failed request's error and time.
  Apply step 2's decode and step 1's comparison with earlier items of this shard in read order. On a failed
  read use step 2's bounded retry and Deviation; on a reply missing the item, `ver` or `val`, or a table that
  went back, take step 1's corresponding route. An earlier item cannot decide the current target behind a
  rejected read. A conflict does not establish a restore.
  When watching the former standby or observing the owner in the last branch, keep the original `{restart_wait}`
  deadline. For either watch take [the serving check](README.md#the-serving-check) of the owner the deciding
  record names, with this step's record rule for each read of the record. It does not show a completed GET,
  verified payloads or continuing service. This is the
  check for the former standby's service in the Verification row.
  - The record names the writer owner at `E > 0`: watch the writer's entry. The code runs the same-host restart
    for the host the record names owner (`Restart::run`; on a shard record of single reach the single-reach
    restart). Read `entries.recovery.kind`, `entries.recovery.outcome` and `entries.ended` when a report carries the
    writer's entry. A restart whose own sequence parks on a flip request supplies no entry for that request. Reread
    the record on each report read as below. If the watch reaches `{restart_wait}` and nothing read identifies the
    outcome of the watched run, take this step's Deviation: an entry that an earlier run left is that run's. Where the
    writer is the target of a
    planned handoff whose action the
    deploy gate still holds and the record shows that its bump committed, the rerun completes its recovery one
    `E` above the count the gate reads. Unless a tick of the gate made the reading of condition 6 before that
    bump, this leaves the gate no release of the action: after this procedure go
    to [RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4, condition 6.
    A warm load refused with a cause the cold fallback covers can be followed by a cold bootstrap
    ([RB-blocker](RB-blocker.md#the-cold-fallback-behind-an-unloadable-warm-load)): where the refusing tenure's clear of
    the named checkpoint commits, a bootstrap that an incarnation reaches over the cleared record is cold.
  - The record names the writer owner at `E = 0`, which a fresh acquisition's unknown bump or enrollment write
    leaves: no restart follows. On a shard record of single reach the next incarnation runs the single-reach
    fresh acquisition again, with no retirement request: watch the
    writer's entry for kind `fresh`, and read the shard record again on each report read, since the unknown bump
    may still commit and the record then reads `E = 1` (the branch above). On a shard record of shared reach an
    unknown first bump parked the acquisition with its retirement request
    ([RB-retirement](RB-retirement.md), step 3), and an unknown enrollment write is followed by the fresh
    acquisition the host runs again.
  - After a takeover write, the record still names the predecessor owner and the writer standby: the write did
    not commit, or has not yet. Watch the writer's entry: its next incarnation reads `Role::Standby` and enters
    the standby wait (`entries.phase` `standby`), and a repeated nomination starts the takeover again
    (`host/recover.rs`). No restart of the writer follows. The predecessor is the host the nomination declared
    failed; read its entry as the alarm that named it left it.
  - After a transfer write, the record names the target: watch the target's entry for its own restart. The
    withdrawn tenure ends `Deposed` when its first view issued after the unknown outcome shows that later tenure
    (TRANSFER-OFF-POLL, `perform` in `host/duties_roll.rs`); the withdrawn owner's next incarnation reads
    `Role::Unnamed` and waits (`entries.phase` `standby`), and a restart of it that was already running refuses
    `Deposed`. The record still names the withdrawn owner: watch its one restart (`restarting-transfer-unknown`).
  - The record names the writer's former standby owner at a later `E`, as step 3 or the first branch's watch
    established: behind a restart's unknown bump, behind a restart that the first branch watched, or behind a
    fresh acquisition's unknown confirm. The record shows the owner and not the write that named it: where
    that restart held, at its bump or at its coverage fence, the standby's takeover ended the hold, and a
    planned transfer from a tenure that restart began writes the same record. On each report read, reread
    the shard record by the rule above.
    While it still names that successor owner on the same active volume and generation, watch its entry at the
    tenure now read until it passes the serving check. For a third host or later generation take step 3's Deviation;
    for a different role follow step 3 on the new record. Keep any earlier takeover evidence as read.
    Where the writer's restart ended held and handed its host a final status, as at a bump of unknown
    outcome or at its coverage fence behind its bump, the writer's latched entry can stand beside it
    until its agent's sync lists the moved record (HELD-RESTART-LATCH in `host/agent.rs`). The writer's next
    incarnation, which the record no longer names owner, takes no tenure.
  - While watching the writer's restart in the first branch, read the shard record again on each report read: once
    it names the writer's former standby owner at a later `E`, leave the first branch for the branch above.
  - Step 3 lacked the evidence for the held-bump comparison, or compared the record with no write for a transfer
    whose tenure was unread: watch the entry for the shard and active volume
    on the host the record names owner. Read the shard record again on each report read by this step's record
    rule, and watch the owner it names then. Keep service unverified until that owner's entry passes the
    serving check above at the record's tenure.
- **Expected invariant:** one read is a snapshot: an unknown write may still commit after it, so read again before
  acting on a role. Only the host the record names owner starts a tenure. A host the record names standby
  enters its standby wait; a former owner the record no longer names reads `Role::Unnamed` and runs no restart,
  a restart already running refuses `Deposed`, and a tenure withdrawn for a transfer of unknown outcome ends
  `Deposed` once its view shows the later tenure. When the
  predecessor's recorded registration still holds the reservation, and the volume record pins its pair to the
  predecessor's live attach or to the ended entry the takeover fence marked, the record-named owner's restart
  takes the lineage arm: it bumps, registers its own pair when Report #1 did not list it, preempts the holder's
  key and confirms with Report #2, with no operator step. Where the record pins that pair to the predecessor's
  latest entry, ended with no mark, the restart refuses `unfenced` at Report #1 and holds. Where the record
  pins that pair to any other entry, the
  restart refuses `recorded-holder` at Report #1 and holds
  ([RB-blocker](RB-blocker.md#a-recorded-holder-hold)). At a full registrant table with its own pair unlisted the arm
  refuses before its bump (`Lineage::Full`, REGISTER-ROOM in `failover/restart.rs`).
- **Timeout:** `{restart_wait}`, a parameter of the operator file: `TBD - BLOCKS EXECUTION` until the owner sets the
  supervisor's rerun period (no supervisor ships on this tree; see [RB-activation](RB-activation.md)).
- **Deviation:** the successor of the branch for the former standby, or the owner of the last branch,
  shows no owner entry for the shard and active volume passing the serving check at the record's tenure
  past the timeout: read the shard record again by this step's record rule. A rejected read supplies no
  handoff target. If the deciding item still names that host, volume and tenure, judge the report for it;
  otherwise follow the record as it reads now. A third host or later generation in the former-standby
  branch takes step 3's Deviation. For a changed target still in either watch, check its owner's report at
  the same deadline. If no entry passes for the target then confirmed, including on a withhold or refusal,
  open [RB-blocker](RB-blocker.md) at step 1 for the shard. A watch of another branch stands at the end of
  `{restart_wait}` short of what it waits for: a restart or a fresh acquisition whose entry shows no outcome and
  no refusal, a writer that does not read its standby wait behind a takeover write, or no entry of the watched host
  for the shard in any report but one that an earlier run left. Read the shard record once more by
  this step's record rule, and take the
  first of these that holds. The record names another active volume or a later generation: take step 3's Deviation. It
  names another owner on the same volume and generation: follow step 3 on the record as it reads now, which
  sends a third host to its Deviation. The step opens no second wait, so the role that step 3 gives is judged
  on the reports read by this deadline: the writer's former standby by the Deviation of its branch above, and
  any other role that shows no end goes to [RB-blocker](RB-blocker.md) at step 1 for the shard. It still names
  the owner that the watch was opened on, whatever attempt it names: record the entry as last read, or that no
  report held one, and open [RB-blocker](RB-blocker.md) at step 1 for the shard. Step 3 of RB-blocker sends an
  entry whose `entries.recovery.store` reads `unknown` to this runbook: where an exit of this step opened
  RB-blocker and that entry is the one this procedure was opened on, this procedure is not opened again for
  it, and the shard goes to `{escalation_store}` with the record reads, the entry and this step's record of
  the watch. The fresh
  acquisition of the `E = 0` branch refuses or parks: route its entry through
  [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check), whose single-reach row carries a
  record of single reach. The restart refuses: route any entry for that refusal through
  [RB-blocker step 3](RB-blocker.md#step-3-open-the-section-of-the-check) by its check and `next`. Unless an earlier
  row matches, that table sends a refusal that holds to its check's section, one with `next` `flip` (for example,
  `exhausted` at `ATTEMPTS_MAX`, a volume-record trigger or a retained refusal), which parks with a retirement
  request, to [RB-retirement](RB-retirement.md), and `records`, `fresh` or `local` with `next` `stop` to its
  record-read section. A restart whose own sequence parks on a retirement request supplies no entry for it: its
  incarnation hands the request to the caller of the driver, and no host report carries it. A failed Register, preempt
  or Report #2 of the lineage arm, or its refusal at a full
  table, pages `hold-recorded-holder`: open [RB-hold-device](RB-hold-device.md#the-lineage-arm-refused).
- **Retry or reconcile:** the supervisor reruns the host's incarnation; the operator does not.
- **Rollback or roll-forward:** none.
- **Evidence:** the report entries that show the restart's outcome, or the reports read, where none showed one.

### A reading that looks like a volume fault

A takeover that registered its own pair and then failed can leave one registrant over `owner.registrant_max` on
the device: the takeover's Register has no room check (`failover/takeover.rs`), while the restart's lineage arm
refuses before its Register at a full table. A later Report then reads
`Excess` (`entries.registrants` `excess`), and a serving owner asks for the volume's retirement on it.
That reading comes from the failed takeover's own registration, not from a fault of the volume. Treat a
retirement request with `entries.registrants` `excess` after a failed takeover as this case in
[RB-retirement](RB-retirement.md#step-2-read-the-cause), and do not declare the volume lost on it.

The failed takeover's own restart reads that table as its own Register beside the full table and completes. A
fresh host designated over that tenure holds on `Lineage::Full` with no retirement request and pages
`hold-recorded-holder`
([RB-hold-device](RB-hold-device.md#step-f0-tell-a-table-at-the-bound-from-one-above-it)). The predecessor
designated over that tenure while its own pair still holds refuses `unobserved` with no retirement request if its
checks admit every row. That refusal hands the host agent its final status, so `hold-device` pages on it
([RB-hold-device](RB-hold-device.md#a-full-registrant-table)).

A restart asks for retirement on `Excess` at two or more registrants over the bound. At one over the bound its
parse of Report #1 (`parse_above_bound`) refuses each of these tables, and the restart asks for retirement on
`Excess`:

- one row of its own host ID under another key, whether or not that row holds;
- more than one row of its own host ID, whether the second row carries its own key or another key;
- a Report whose rows the parse cannot read whole: a row that fails decoding, one key under two host IDs, a
  reservation type other than none and Exclusive Access, or fewer bytes than the rows the header counts.

One failed takeover's registration accounts for none of these tables: it adds one row, under that takeover's own
key, that holds nothing. A restart whose own sequence parks on the request supplies no entry for it: its incarnation
hands the request to the caller of the driver, and no host report carries it. The label `excess` stands on a serving
owner's entry alone, so no report entry says which table that restart's Report #1 showed.

A restart's request is a false sign of a volume fault, as the serving owner's above is, only beside a table whose
rows [RB-hold-device step F1](RB-hold-device.md#step-f1-find-the-registration-under-an-ended-key) classes as
recorded or ended, as [RB-hold-device](RB-hold-device.md#a-full-registrant-table) states. The registrations that
stopped takeovers left under recorded pairs are such rows. Beside such a table the volume shows no fault: do not
declare the volume lost on the request. The restart's parse does not make that reading: it refuses a count two or
more over the bound before it reads a row, and at one over the bound it refuses a row of its own host ID under
another key without reading the volume record, so an ended attach's key refuses there as an unknown one does.
Step F1's read of the device is `TBD - BLOCKS EXECUTION`. Until that read exists the request stands, and the
operator escalates it as [RB-retirement](RB-retirement.md#step-2-read-the-cause) step 2 states.

## Tabletop

The facilitator reports a lost acknowledgment and a reread that shows the old record. The expected decision is no
retry of the write and a same-host restart only if the record names the host. Any other decision is a finding.
Game day `GD-11` walks this runbook.
