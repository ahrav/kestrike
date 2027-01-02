# RB-control-plane: control-plane outage or a stopped reconciler

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 122 |
| Status | DRAFT |
| Outcome | The operator confirms that ownership kept its static behavior, the reconciler service runs and publishes again, and provider operations it left unknown are reconciled by the loop from its listings and receipts; or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the service as it was, except after step 3's stop of the unit (its Deviation): that path ends at its escalation with the unit stopped, also where step 3 found it restarting, and with `status.json` the last document a run published; and except over a known write of the watermark or a sign of one, where [the watermark rules](#watermark-rules) leave the unit as found: that path ends at its escalation with no stop, start, restart or signal by the operator behind that finding, while a run left active can publish on and a restart that was scheduled can come by itself. For a host report the loop refused for its tag: the directory's key for the host is corrected and the host's next report is accepted, or the procedure ends at such an act or at an escalation to `{escalation_security}`. |
| Applies to / excludes | An EC2 control plane that fails or denies its describe calls, an owner whose attachment listing fails, a reconciler service that stopped or stopped publishing, a running reconciler that the row `moved-unserved` sends here for a restart, and a host report the loop refused for its tag. Excludes a store outage ([RB-store-degraded](RB-store-degraded.md)). |
| Entry conditions | One of the entry points below. |
| Global abort | A step would run `init` on a state directory that ran before, edit the configuration or the directory file outside step 3's approved repair, step F2's approved key correction and, for [a zone taken out of service](#a-zone-taken-out-of-service), the edits of its hold and of its hosts between `active` and `draining`, change the owner or mode of the status key file or of `{state_dir}` outside step 3's approved repair, print, copy or edit that file's content, remove, replace or edit the entry `{state_dir}/watermark`, or send a mutating provider call by hand. |
| Required access | `{state_dir}` and control of the unit `kestrike-reconciler` on `{reconciler_host}`; for step 3's live restart bar, permission on that host to make the named runtime directory, create and remove its named drop-in and run `sudo systemctl daemon-reload`; for the journal, which every branch of step 3 reads, membership of a group that reads the system journal on that host (`systemd-journal`, or `adm` where the host grants it), under which each `journalctl` command of the steps runs as printed and reads every unit's journal; `{ec2_read_role}`; `{report_viewer}`; for step 1's read of `status.sealed`, a sudo rule on `{reconciler_host}` that allows exactly `/usr/local/bin/kestrike-reconciler sealed --config {config} --field zones.tick` as `{reconciler_user}`, which the read role's one sudo rule does not; for step 2's own read of the volume listing, a sudo rule on `{reconciler_host}` that allows exactly `/usr/local/bin/kestrike-reconciler verdict --config {config}` as `{reconciler_user}`, which the read role's one sudo rule does not, and, to route a run of it that exits 2 and to read whether `{config}` changed after the unit's start, the right to read the owner, group, mode and change time of `{config}` and the owner, group, mode, type and size of `{directory_file}` and of the files that `directory` and `status_key` of `{config}` name, with no read of the content of any of those three; for step 3's check of a kept copy of the configuration file behind an exit 2, a second sudo rule on `{reconciler_host}` that allows exactly `/usr/local/bin/kestrike-reconciler verdict --config {config}.kept` as `{reconciler_user}`, with the right to read `{config}` and that copy; for step 2's comparison of the listing counts with `pages` and for the paths that `directory` and `status_key` name, the right to read `{config}`, which holds no key, where a run loaded it: a `{config}` that a run refused is read by `stat` alone, since what stands at that path is then not known to be a configuration; for each repair and each start of step 3, write access to `{hold_file}`, the unit's lock and the record of its holds; for a repair in step 3, write access to `{config}`, or to `{directory_file}` under `{directory_lock}`, or the right to read and set the owner and mode of the status key file (the file `status_key` of `{config}` names), with no read of its content, or the right to read and set the owner and mode of `{state_dir}`, or the right to list the names of the file `{state_dir}/watermark` on its mount and to remove one other than the entry `{state_dir}/watermark`, inside `{state_dir}` or outside it; `{directory_file}`, the zone's directory lock `{directory_lock}` and `{key_custodian}` for steps F1 and F2; for the running-file record that step 3 takes behind a start, the access that the status reader entry of [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares) states for that record. Step 3's table check requires `{store_read_role}` for each outstanding R1 return identified in step 3's Action, including a documented return skipped for an unknown disposition that has since been resolved. The record reads ahead of a removal from the list `disks` (step 3) require it as well. `{host_change_record}`, with the right to read it, for each condition of steps 2 and 3 that rules out a mount, by the reading that [Parameters](README.md#parameters) states. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. On a host with no such install the read stops, as that section states. |
| Decision authority | `{oncall}`; `{oncall}` and `{approver}` for a repair of the configuration, of the directory file or of the owner and mode of the status key file or of the state directory in step 3, and for the removal of a second name of the watermark file there; `{oncall}` requests and `{approver}`, a different person, approves step F2; for [a zone taken out of service](#a-zone-taken-out-of-service), `{oncall}` for the edits of its hosts, and the two persons of [RB-zone-hold step 1](RB-zone-hold.md#step-1-set-or-clear-the-flag) for its hold. |
| Highest effect and overlays | REVERSIBLE (a restart of the reconciler service, while the service only reads, as on this tree; step 3 states the limit); REVERSIBLE (the edits of [a zone taken out of service](#a-zone-taken-out-of-service) that set its hosts `draining` and back to `active`); REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED (that zone's hold, by [RB-zone-hold step 1](RB-zone-hold.md#step-1-set-or-clear-the-flag)); REVERSIBLE, TWO-PERSON-REQUIRED (a repair of the configuration, of the directory file or of the owner and mode of the status key file or of the state directory in step 3, or the removal of a second name of the watermark file there); step F2 REVERSIBLE, TWO-PERSON-REQUIRED (a key change) |
| Execution ownership | `{oncall}` executes; `{approver}` observes step F2. |
| Verification | New `status.json` documents arrive at the tick period, `complete.instances` and `complete.volumes` read true, and `status-absent` and `enumeration-unlisted` stop. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation: the unit's state and `status.json` read as before, such as a fresh and complete `status.json` beside a status that does not reach the evaluator (step 1), and the escalation is acknowledged. Over a known write of the watermark or a sign of one (step 3), neither has to read as before: a run left active can publish on, and a restart that was scheduled can come with no act of the operator. There the record shows no stop, start, restart or signal by the operator behind that finding, and states the unit's state, its `InvocationID`, its effective `Restart`, its boot setting and the last `status.json` that was read, each with its time or as unread; and the escalation that rule A of [the watermark rules](#watermark-rules) names is acknowledged. After step 3's stop of the unit: the unit reads stopped, also where step 3 found it restarting after an exit 1, another exit outside 2 to 4 and 126 or a signal (the unit file's `Restart=always` beside `RestartPreventExitStatus=2 3 4 126`); `status.json` is the document step 1 read or a later one, and the record states which: a run this procedure started or waited for replaces the document only by the rename at the end of its publish, so a run that ended before that rename, whatever its status, leaves the document step 1 read, and a run that reached it leaves a later one, whether or not the journal holds the run's status line for the tick (the run prints that line only behind a publish that returned, and a failed write of the line stops nothing); and the escalation to `{escalation_owner}` is acknowledged. A refused report (steps F1 and F2): the host's reports are accepted, which `status.json` shows on a tick at the new `directory_version` whose `complete.instances` reads true: `live` under `verdicts` equals the number of this zone's hosts that `{directory_file}` lists short of `retired`. Where another host of the zone does not read live the counts name no host, and the record states the acceptance as not read. At its second accepted report the loop also takes the host out of the count `zones.hosts.silent`, and `zones.events.refused.tag` stands still. `status.json` prints those two fields as `part.hosts.silent` and `part.events.refused.tag` ([reading the reconciler status](README.md#reading-the-reconciler-status)); or, where a step ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, the directory file reads as before the step and the escalation to `{escalation_security}` is acknowledged. After the repair of a key file found readable by its group or others (step 3), the running service does not end the exposure: it stands until `{key_custodian}` confirms the keys replaced. |
| Escalation | `{escalation_provider}` for EC2; `{escalation_owner}` for the service; `{escalation_store}` for a `TableId` that step 3's table check reads and that is not the one the run recorded, and for an overrun whose store reads took the tick's time ([a late status](#a-late-status)); `{escalation_network}` for a fault of the name service or the network path of `{reconciler_host}` (step 2, a listing's `failed at Connect` beside a passing CLI listing; step 3, exit 1); `{escalation_security}` for a refused report tag and for a `{config}` that step 3 refuses for its owner or its write permission, and with `{key_custodian}` for the status key file, for a directory file that step 3 refuses so, whose path fails step 3's path rule or that fails on a key, and for a directory file found readable by its group or others; `{escalation_owner}` and `{escalation_security}` for a `{config}` whose path fails that rule and for a `{state_dir}` that step 3's repair refuses. |
| Entry points | `enumeration-unlisted`, `status-absent`, `status-late`, `surveys-late` (ticket, this slug); the control-plane guide's rows `sources-unread`, `instances-unread` and `volumes-unread` (`RB-route-control-plane`); `report-forged` (page, through the telemetry guide `RB-route-telemetry`); `moved-unserved` (page, through the standby-capacity guide `RB-route-standby-capacity`), to step 3. |
| Evidence | The journal, the unit's exit status, `status.json` before and after, in `{evidence_store}`. For a refused report: the directory versions and the alarm record of step F1, and both persons of step F2 with both version numbers, a SHA-256 of each key, never the key, and the `verdicts` readings of that step. |

## Watermark rules

**A: A known write of the watermark.** Apply this rule before every other instruction in this runbook and the reconciler guide, including a pasted block, a linked procedure, a retry and a rollback. If an outside write of the watermark is known, or a reading in [step 3](#step-3-restart-a-stopped-service) shows a sign of one under any name or by replacement, then until the settling party's record in `{evidence_store}` settles this file for the act, leave the unit, its running process and every holder of its state directory's lock as found. Do not stop, restart, signal, enable or start any of them. But for step 3's bar of the live restart and its disable, change no executable, service input, unit setting, drop-in or boot link. Do not begin or continue a repair, takeover, zone removal, zone return or planned restore. Leave a running process running. Every instruction to act yields to this rule. Record only the permitted readings for this case. Send them to `{escalation_owner}`, the party that settles the file and the party that deploys; include the table and Region if the table is in doubt. Use the escalation of step W1 for a known write. Do not stop a holder to meet W1's precondition.

**B: A start needs a positive reading.** Before a start, restart or enable with a start, match the actual last run and its ending by step 3's unit, manager journal and history reads. For a used directory require evidence read after that ending that this watermark holds every raise through the final tick: the bytes the service last wrote, with successful writeback on the stated storage and outside writers excluded, or step W1's record proving every raise for this run and file. With rule A not in force and the file's other writers held as step 3 states, an ending that step 3 reads as its row 7 permits the start without that evidence, and it proves no byte of the file: a run whose raise failed and that reached its own end ends by exit 3, and the ending says no more than that. Trace every run back to the last start that this rule cleared. Where no such start is on record, trace back to the service's recorded first use, or as far as a ruling that step 3 records covers the history. Each of those runs has to have ended by row 7, or by exit 2 or 126, which made no raise and whose own branches still govern; another ending, or a gap in the history, withholds this permission. Where the service manager still holds the result of a run that ended by row 7, it has to read `ExecMainCode=1` with an `ExecMainStatus` of 0 or 1; where the journal alone holds the end, step 3's reading of it as row 7 stands. Two things no reading of this rule shows, and the start goes on over both: a write by another writer ahead of the hold that left no sign, and a signal inside the last tick of a stop. Apply the existing table, mount, writer and hold checks as well. For the zone's first run require the first-deployment record and the recorded first watermark; a new host is not a new zone. A missing diagnostic, exit status or line of history clears nothing. Do not issue a combined restart or an enable with a start on a running unit; do not stop it to get the reading. If the final tick was interrupted, history does not reach the run's start, a reply was not read or the proof is missing, change nothing but by step 3's disable. Record the permitted readings and the unknowns and escalate to `{escalation_owner}`. Wait for a ruling in `{evidence_store}` covering this run, file and act. A ruling does not turn silence into proof or override rule A.

## What the code does

- An owner whose attach entry on its shard's active volume is live serves without the reconciler, and its restart
  on its own host reads the store and its own device. A takeover needs the zone loop. The named standby refuses
  `unfenced`, ahead of its first write, until the volume's record holds the loop's mark of the lost owner and each
  other host of the record but the standby reads marked or gone (TAKEOVER-FENCE in `failover/takeover.rs`). The
  loop alone writes a mark, behind its own detach of that host. While the unit is stopped, a standby takes over
  only where those marks already stand. Every other shard of a lost host stays unserved, and its clients read the
  origin, until its owner serves again on its own host or a later run of the loop has fenced that owner, which
  takes that run at least the time that the item on a restart of the loop below states. The shard of an owner
  whose attach entry the loop ended ahead of the stop waits for the same mark, also while that owner's host is up.
  A stopped unit raises two tickets, `status-late` and then `status-absent`. Each fires once for the silence and
  names the zone and no shard. `fence-overdue` and `shard-unserved` count in a running loop and stay quiet. On
  this tree the reconciler takes no step of the fence, so no standby takes a shard over whether the unit runs or
  not, and a stopped reconciler changes no ownership. A person who stops the unit to take its zone out goes by
  [a zone taken out of service](#a-zone-taken-out-of-service).
- A failed listing is no evidence: it neither vetoes nor moves state (NO-OBSERVATION in `failover/poll.rs`). The
  owner's report reads `entries.enumeration` `unlisted`.
- The loop reads a listing whole or not at all. A host that the tick has no instance evidence for reads `Unknown`,
  and a loss resting on a dwell or an absence count stays unknown while listings fail or arrive outside the
  listing gap: more than `LISTING_GAP_TICKS` (2) tick periods behind the listing before or, behind a tick that ran
  over, more than one tick period behind that tick's end (`gap_origin` in `zone_loop/evidence.rs`). A tick's own
  length voids no listing ([a late status](#a-late-status)).
- The service exits 0 on a stop, 1 on an open or clock failure, 2 on a refused configuration, 3 on a withdrawn
  store client and 4 on a refused state directory. The unit restarts it after 75 s on every exit but 2, 3, 4 and 126
  (`crates/kestrike-reconciler/kestrike-reconciler.service`, [the reconciler guide](../../agents/reconciler.md#exit-codes)).
  The unit is `Type=exec`: the service manager counts a start as made, writes its `Started` record and reads the
  unit `active` only once the program was executed, and it reads the unit `activating` until then. A start that
  it did not count, of a file that could not be executed or of a program that ended with a failing status before
  the service manager had read its `execve`, ends the start command above 0 and leaves a `Failed to start`
  record and no `Started` one; the unit starts again 75 s behind such a start by the same rule.
- A restart of the loop delays a takeover and loses none: in 576 runs of the fleet, one lost host was taken over
  behind every restart of the loop. A run keeps each takeover's fence in its own memory, and the fence marks
  the lost owner's entry two settle periods and two ticks behind its detach, 620 s at the default `detach_settle_us` of 300 s and `tick_us` of
  10 s; over a listing that already omits the owner's instance it requests none, and the mark stands behind two settled listings. A restart starts every fence in flight again, at 620 s
  from the new run's first survey, so one restart makes a takeover up to 695 s later: those 620 s and the
  unit's `RestartSec` of 75 s. A run can mark an owner 620 s behind the survey that reads the owner's detach,
  the sample that has to stand ahead of the fence, so a service whose every run ends inside about 620 s marks no
  owner, and neither `fence-overdue` nor `shard-unserved` fires for it: each counts on the clock of one run,
  to `fence_us`, 900 s, and to `unserved_us`, 1,083 s. Ahead of a planned restart, read `zones.owners_ended` and
  `zones.flags.store` in the last `status.json` (`part.owners_ended` and `part.flags.store`,
  [reading the reconciler status](README.md#reading-the-reconciler-status)), and wait where the count is above 0.
  A document whose flag reads `false` left a shard unread, and its count takes no owner of that shard: its 0
  admits no restart, so read the count in a document whose flag reads `true`. A start while the store does not
  answer publishes nothing and exits 1 until it does, where the run that stands publishes on. On this tree the
  reconciler takes no step of the fence (the item on a stopped unit above), so a restart of its unit makes no
  takeover later: a count that stands there goes by its ticket `owner-attach-ended`
  ([RB-route-recovery](RB-route-recovery.md)), and the restart goes on once that ticket's record holds the count
  with its `tick`. Read `part.volumes.lost` in the same document: where it is above 0, `volume-lost` pages again
  for the same volume about one tick behind the start, so tell the holder of that page ahead of the restart. A restart
  beside a loss of half the hosts of a zone leaves the rest reading `SelfSuspect` until a person acts.
  Ahead of the same restart, read `status.sealed` with the word `sealed`, as step 1 gives it. An exit 1 with
  `does not verify as a status of this run's writer (Tag)`, behind a document that counts, says that the status
  key file changed since the unit's start: the next start seals under the file's key as it stands, and a
  verifier that holds the former key refuses every status from that start on. Wait, and take the file's change
  to `{key_custodian}`.
- A restart of the loop ends its deploy gate. The gate of a deploy wave stands in the memory of the process whose loop opened the deploy phase (`ZoneLoop::open_deploy`), and the loop stores nothing of it: the loop of a new process holds no open phase and no queued command, its clock starts anew, and `gate` in its `status.json` reads `null` until a deploy phase is opened ([reading the reconciler status](README.md#reading-the-reconciler-status)).
  A request that the ended gate sent stays in transit to its owner, and a restart recalls none.
  On this tree the service opens no deploy phase and passes the gate no command, so `gate` reads `null` in every document and a restart ends no wave.
  Under a deploy controller, which this tree does not ship ([the deploy controller](../../agents/deploy-controller.md)), the controller opens the new process's phase by the start order of [RB-wave](RB-wave.md) step 3: a gate opened with the gate before it named unread reads `Halted` with `halted`, `wave-halted` pages, RB-wave step 5 reads that halt. While the gate's record has no stored form, a controller in a new process holds no `ZoneLoop::handover` reading, so that step's stop stands and no `Resume` goes out ahead of the escalation's answer. The new gate then holds no wave, and a restart that the lost gate had not sent waits for a `Start` of its release (RB-wave step 2).
  The hold of a pair of a restarted host ([RB-wave](RB-wave.md#the-code-at-step-4)) stands in the rows of the gate that holds the wave, so it ends with that gate. The new gate reads `owner-not-serving`, `stale` or `enrolling` for such a pair only once it holds the release and its restarts again, by the controller's record at its rebuild and a `Start` of the release; a gate that holds the release with none of its earlier restarts holds for none of their pairs. The new gate counts the time that a side reads short from its own first tick, and holds for that side once the count passes `{wave_window_us}` ([RB-wave](RB-wave.md#what-the-code-does)); a side that reads `stale` holds at once.
- The executable holds the native layer, whose CPU check runs ahead of the service's own first instruction
  ([the reconciler guide](../../agents/reconciler.md#exit-codes) names its source). On a host whose CPU lacks a feature that the check
  compares for the executable's native install, the check prints one line on standard error and the process exits 126:
  `kestrike-reconciler: refused: this host's CPU lacks <features>, which the native install in this process is compiled for (<core>); start it on a host whose CPU has them, or start a build made for this host's CPU`.
  The line opens with the name the file was started under: `kestrike-reconciler` for the unit's file, and the
  file's own name for a staged or a kept file that is started by its path.
  The features stand under the kernel's names for them in the `Features` line of `/proc/cpuinfo`, and the
  core is the one the executable was built for. The same file on the same host is refused at every start,
  so the unit leaves a run that exits 126 to an operator. The tree holds AArch64 install records for the
  cores `neoverse-v1` (Graviton3) and `neoverse-v2` (Graviton4) alone; a build for another core that the
  check has a rule for, `neoverse-n1` (Graviton2), first writes its own record
  (`crates/spdk-sys/regenerate.sh`).
- The service manager names an ended run's exit in the journal:
  `Main process exited, code=exited, status=2/INVALIDARGUMENT`, `status=3/NOTIMPLEMENTED`,
  `status=4/NOPERMISSION` or `status=126/n/a`. The words are its names for the numbers 2, 3 and 4, it has none
  for 126, and none carries a cause of its own; the
  cause is the program's own line ahead of it, `kestrike-reconciler: ...`. `systemctl status` and
  `systemctl show` hold an ended run's exit status and `InvocationID` while the service manager keeps the unit
  loaded: on a unit that ended `failed`, as exit 2, 3, 4 or 126 leaves it and as a stop that outlasted
  `TimeoutStopSec` does, and on a stopped unit that another
  loaded unit refers to, as `multi-user.target` does to an enabled unit. Behind such a stop the service
  manager kills the run, the journal reads `Main process exited, code=killed, status=9/KILL` and
  `Failed with result 'timeout'.`, and step 3 takes its branch for a death by a signal. A stopped unit that no loaded unit
  refers to reads `inactive (dead)` with neither, and its last run's end stands in the journal alone. The
  reply of `systemctl show` tells the two apart, by an `InvocationID` that it prints or leaves empty, and the
  unit's enablement does not: a unit that is not enabled keeps its last run while another unit wants it.
- A running service names on standard error, one line a source and tick, the first store read or zone listing
  that failed in the tick: `tick <n>: store: GetItem of <key> returned <fault>`, `tick <n>: instances: <failure>`
  or `tick <n>: volumes: <failure>` ([the reconciler guide](../../agents/reconciler.md#failed-reads)). No decision
  of the loop reads the cause but the second send of a lost read
  ([Store reads](../../agents/reconciler.md#store-reads)).
- Inside the last ten minutes of its credentials each of the service's three clients asks the metadata
  service for new ones at most once in 5 s of the host's wall clock while it holds unexpired ones. A call
  whose refresh finds that service silent waits up to 500 ms for it and then signs with the credentials it
  holds, where they still read unexpired, with no line
  ([the reconciler guide](../../agents/reconciler.md#credential-read)).
- The command `verdict` is no service and the unit never starts it. It reads the zone's volume listing once, writes
  nothing, and exits 0 on a complete volume read, 5 on an incomplete one, 2 on a refused command line or
  configuration and 1 on a boot clock that fails to read, or on a complete read whose lines standard output
  refused; the CPU check ends it at 126 ahead of any read, as
  it ends the service; a run that exits 2 or 126, or 1 on a failed clock, prints no line on standard
  output and names its cause on standard error, and a run that exits 5 names there the first failure of a
  listing that failed
  ([the reconciler guide](../../agents/reconciler.md#exit-codes)).
- The command `format-set` is no service and the unit never starts it. It reads no configuration, opens neither
  the state directory nor the store table and sends no request: it prints on standard output the format set its
  build declares, under the SHA-256 of the file the kernel started, which is the program's executable where it is started by its path, and in the form
  `kestrike-inspect format-set` prints its own, and, once the program's startup is done, exits 0, or 2 where it could not read its executable, with no
  set, where it could not write its set, and for a word behind `format-set`, with no set, except `--version` and
  `-V`, which answer the version; where the startup's step for the core limit or for the file size signal's action fails, the program first writes that step's line to standard error, exits 1 once that write returns and prints no set, for this word as for every command. No step
  of this runbook runs it
  ([the reconciler guide](../../agents/reconciler.md#commands)).
- A restarted service forgets its process memory: exposure clocks, dwells, the warm-up hold and the directory
  succession chain start again, and tick numbers count from 1. A directory file that the run before it refused by
  succession stays refused while its bytes are the same, with `directory_held`, `part.volumes.lost` and `part.stale_serving` as that run left them. That holds where the new run's build has the rule and reads
  the format of the last `status.json`. A build from before the rule, which no line of `--version` tells apart,
  admits the refused file at its first tick and prints
  `admitted version N as this run's first directory, compared with no earlier directory`: the refused edit is in
  force from then on. A build whose `family=status.json reads=` leaves out the `writes=` of the build before it does
  the same, and one that has the rule prints `the status document <path> ...; this run keeps no refusal of the directory file from the run before it`
  with the cause behind the table's `opened` line, as it does for each document that it could not read. That line is no
  refusal of a start. So ahead of a planned restart that changes the executable, forward or back, read `directory_read` of the
  last `status.json`. Where it reads `refused` with a `succession`, make
  [the repair of the refused edit](README.md#the-repair-of-a-refused-edit) with the unit running, and restart
  behind a document that reads `admitted`. A run killed inside the publish of the first tick that refused a file
  leaves the document of the tick before, which reads `admitted`, and printed no line of the refusal: the next run
  admits the file, as behind a kill ahead of that tick. Each shard's count of owner changes, its marks and
  the latch of `moved-unserved` start again too
  ([RB-route-standby-capacity](RB-route-standby-capacity.md)): where step 1's Action allows a read of the last
  `status.json`, record its shard rows whose `moved` is an object ahead of a start. A volume's run of `error` observations starts
  again with them: `part.volumes.lost` reads 0 until the new run's `loss_ticks`-th complete volume listing in a
  row, the second by default. That count is the run's own and no sign that the volume came back, and one volume
  that stays lost can page `volume-lost` once for each start
  ([the device guide](RB-route-device.md) holds the whole reading).
- Each shard's unserved count starts again at a start as well, where the loop reads host reports: the new run
  holds no count for a shard until a survey behind its warm-up reads the shard down. For a shard that was down at
  the stop, the page `shard-unserved` comes no sooner than one bound (`ZoneBounds::unserved_us`, 1083 s at the
  default configuration) behind that survey, whatever the ended run had counted, and a service whose every run
  ends inside one bound pages for no shard. The unit's restart of a run that published a status raises
  `status-absent` under the conditions of [the status-absent window](#the-status-absent-window), and that row
  names no shard. Behind every start of a service that reads host reports, read the first document whose
  `holds.warm_up` reads false and take each shard row whose `class` does not read `Served`, or whose `unserved_us`
  is a number, through [RB-shard-unserved step 2](RB-shard-unserved.md#step-2-open-the-runbook-of-the-cause),
  without a wait for its page. The reconciler service of this tree installs no source of host reports and holds no
  such count ([RB-shard-unserved](RB-shard-unserved.md#what-the-code-does)).

### Step 1: Tell an outage from a stopped service

- **Effect:** READ-ONLY
- **Precondition:** an entry point of this runbook fired, or [RB-blocker step 1](RB-blocker.md#step-1-find-the-blocked-shard)
  referred `shard-blocked` here at its timeout beside an empty list, with the document's `format`, `zone`, `tick`
  and `observed_at_us` and the record that no document that differs from it was read inside the window. For the
  comparisons that steps 1 and 2 make with the unit's start, the `systemctl` of `{reconciler_host}` takes
  `--timestamp=unix`, as that of systemd 252 does. A `systemctl` that refuses the option prints no reply: that
  is a reading that failed, and steps 1 and 2 go by their Deviations for one, with no document counted and no
  comparison made.
- **Target proof:** the unit on `{reconciler_host}` whose configuration names `{zone_name}`.
- **Action:** `systemctl status kestrike-reconciler` and
  `journalctl -u kestrike-reconciler --since '{since}'`, both ahead of any read of `status.json`. `{since}` is
  the time from which the journal is read: a time ahead of the first firing of the entry point, written in UTC
  as `journalctl` takes it ([parameters](README.md#parameters)). A document
  counts, and is read, only where the run that is read has published:
  [reading the reconciler status](README.md#reading-the-reconciler-status) states that condition, its proof
  from the journal of the invocation and the read that follows no link. Where that proof prints no status
  line, make no read
  of `status.json` or of any other name in `{state_dir}`, in this step, in a later one or for the
  Verification row, whatever the program's line in the journal reads. For a run that ended, read the line
  ahead of its exit and go to step 3's
  branch for the exit and the line; where no line was read, start and repair nothing and escalate to
  `{escalation_owner}` with the unit's state. The reads of `{state_dir}` that a branch of step 3 names for the exit stand:
  each prints an owner, a mode, a link count, a name, a mount or the holder of a lock, and none the content of a
  file. In
  every other case read the last status line and the last `status.json`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)), the document between two replies
  of the unit, in this order:

  - First
    `systemctl show -p ActiveState -p InvocationID -p ExecMainStartTimestamp --timestamp=unix kestrike-reconciler`.
    The reply counts where it prints all three values; a reply that lacks one is a reading that failed.
  - Then
    `sudo -u {reconciler_user} /usr/bin/dd if={state_dir}/status.json iflag=nofollow status=none | jq -r '.format, .tick, (.run | tojson), .directory_version, (.directory_read | tojson), (.complete | tojson), ([.shards[] | select(.state == "Unobserved") | .source] | unique | join(" ")), (.observed_at_us / 1000000 | floor, todate)'`.
    It prints the document's `format` and `tick`, the `run` member whole, with the invocation and the directory
    path that its writer states, the admitted version, what became of the tick's read of the directory file,
    the `complete` flags, the sources of the rows that read `Unobserved`, and the tick's whole seconds and its time in
    UTC ([the recipe](README.md#reading-the-reconciler-status)), a line each. Take every value that a branch uses from this one read, since a second read can meet a
    later tick's document.
  - Last the first command once more.

  The document counts as the running unit's only where both replies read `ActiveState=active` and print one
  `InvocationID`, and the document's `run.invocation` equals that ID. A `run.invocation` that reads `null` or
  another value counts for nothing, and a document below format 8 prints `null` in that place. Equal values
  show that the environment of the process that wrote the document held the ID of the running invocation, as
  the unit's main process and each child of it do
  ([the reconciler guide](../../agents/reconciler.md#status-output)).
- **Expected invariant:** one of: the unit runs, prints a line every tick and admits its directory file (a
  control-plane outage, step 2); the unit is inactive or failed with an exit status, reads `inactive (dead)`
  with none, waits for its restart as `activating (auto-restart)`, or is not found (a stopped service, step 3,
  whose read has a row for each of these);
  the unit runs again after a run ended: the journal since `{since}` holds the exit of an earlier run of the
  unit ahead of the start of the running one, and `status-absent` fired on the gap between the two runs'
  statuses (a restarted service, step 3, by the exit status of the run that ended).
- **Timeout:** two tick periods (`tick_us`, default 10 s) for the unit's next document that counts, where the
  Deviation asks for one; none otherwise.
- **Deviation:** one case to an item, each by what the operator sees.
  - The unit runs but prints no line: a reader stopped draining its output, a tick is still running its reads,
    or the unit's stream refuses its lines; read
    the journal's last overrun line, then take step 3's branch for a running unit that prints no line. The overrun line
    reads `tick <n> took <d> us, longer than tick_us (<t> us)`, and [a late status](#a-late-status) tells it from the
    gap line and both from the `status_schema=<n>` line.
  - `status-late` fired beside a unit that is active: [a late status](#a-late-status) routes it.
  - `surveys-late` fired: [a late status](#a-late-status) reads the run of late surveys.
  - A document that counts reads `refused` or `unread` under `directory_read.outcome`, beside a null
    `directory_version` and, where it lists a shard, rows that read `Unobserved` with source `Directory` or
    `Succession`: the loop refused, or could not read, the directory file it rereads at each tick (`fn read_directory` in
    `crates/kestrike-reconciler/src/run.rs`). `refused` holds the check or the succession rule, and `unread` the kind of
    the failed read. The journal names the cause in the line `tick <n>: directory file <path>: ...` whose `<n>` equals
    the document's `tick`, read under the replies' `InvocationID`; a line whose text behind the path begins with
    `admitted` is an admission and no refusal. The file is `{directory_file}` only where the document's `run.directory`
    reads `{directory_file}`, character for character; under another path record the path printed and attach no reading
    of `{directory_file}` to the document. Such a tick reads no source, so every `complete` flag reads false and
    `sources-unread`, `instances-unread` and `volumes-unread` fire with no provider fault. Step 2 does not apply: go to
    step 3's repair of the directory file.
  - No document counts: a reply lacks one of the three values, the unit reads another state than `active`, the two
    replies print different `InvocationID`s, or the document's `run.invocation` reads `null` or another value than the
    replies'. In steps 1 and 2 take `ActiveState`, `InvocationID` and `ExecMainStartTimestamp` together in one
    `systemctl show` reply at each boundary; count no document or comparison on an incomplete reading, a non-active unit
    or a changed ID, and apply the start-time, publication and clock checks only for the same identified active
    invocation. The reply is that of
    `systemctl show -p ActiveState -p InvocationID -p ExecMainStartTimestamp --timestamp=unix kestrike-reconciler`; it
    identifies the unit at its read and no longer. This step's boundaries are ahead of the document's read and behind
    it. A document whose `run.invocation` differs from the replies' is another process's: an earlier run's, where the
    unit has started again since, or one that a process outside the unit's invocation published. A document whose
    `run.invocation` reads `null` names no invocation. A unit whose build writes a format below 8 publishes no other
    document, and the closing reading below stands for it. This step holds a document to the unit by those two words alone
    and compares no time of a document with the unit's start. A date that this step's Action prints for a time, from
    `systemctl status` or from `journalctl`, stands in the time zone of the shell that asks: hold no such text against a
    document. An `InvocationID` that differs reads as a restart; a unit in any other state than `active` is starting, stopping,
    stopped or waiting for its restart, and a stopped unit keeps the `InvocationID` and the start of its last run only
    while the service manager keeps the unit loaded: where it ended `failed`, or where another loaded unit refers to it,
    as `multi-user.target` does to an enabled unit. In both cases no document counts and this branch is not taken: read the unit
    again by this step's Action and classify it by what it then shows (a stopped unit by its exit status, step 3) before
    any repair. A stopped unit is classed by what the reply still holds, and not by its enablement: a reply that prints
    both values empty beside `ActiveState=inactive` holds neither, which is a whole reading of a stopped unit, and its last run's end stands in the
    journal alone. Step 3 reads it behind the unit's last `Started` line: by the line
    `Main process exited, code=exited, status=<n>/<NAME>` for a run that ended by an exit status above 0, and with no
    such line for a run that a stop ended, which exits 0. Where a reply fails at either boundary, escalate to
    `{escalation_owner}` with the journal and both replies, and this Deviation's first case and the journal's lines of
    the running invocation stand. Take the directory branch on no document that does not count: read the unit's next
    document in its place, between two replies as the Action has it, inside this step's timeout. Even if no document
    arrived or counted, take the closing unit reading at the two-tick deadline: use the journal of the original
    invocation as a running-unit fallback only if that invocation is still active; otherwise classify the unit anew by
    step 1's Action, taking a stopped unit by its exit status to step 3, and escalate without repair if its state cannot
    be established. The closing reading is one more reply of the same command. The fallback is this Deviation's first
    case with the journal's lines of the running process; the escalation goes to `{escalation_owner}` with the journal
    and the replies; and the reading classifies: it gives no leave to restart a unit held under
    [RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore).
  - The unit runs and prints a line every tick, `status.json` is fresh and `complete.instances` and `complete.volumes`
    read true, and `status-late` or `status-absent` still fires: the sealed status does not reach the evaluator, and step 2 does not
    apply. Read the journal for the tick's seal error (a tick whose seal fails names it on standard error and leaves no
    `status.sealed`) and for the line that ends `so this run's seals carry the wall clock's reading`, which a run
    prints behind its first tick's publish where its state directory gave it no seal stamp to stand above. Behind
    that line a clock that stepped back across the restart, or that ran ahead through the last four runs and was
    set right, makes a verifier refuse the run's statuses; a run that read the stamp seals above it, and a
    verifier that kept the directory's earlier runs accepts it where each of those runs sealed above the stamp
    of the run before it ([the reconciler guide](../../agents/reconciler.md#status-output)). Read the journal
    back to the time the clock was set right. The line of any run since then counts for each later run: a later
    run reads the low stamp that the refused run wrote and prints no line. A run of an earlier build prints
    none. The line states what the run read at its start and shows no refusal by itself: a zone's first run
    behind `init`, a host's first run behind a takeover that brought no `status.sealed` and the first run on a
    build of another sealed schema each print it under a clock that never moved, the last as
    `... does not verify as a status of this run's writer (Schema { found: <n> }), ...` with the schema of the
    file the earlier build left. Where the line reads
    `... does not verify as a status of this run's writer (Tag), ...`, the status that the run before left does
    not verify under the key file as it stands at this start: the file's key changed between the two starts, or
    the status file is damaged. Behind a changed key a verifier that holds the former key refuses each status of
    this run and of every run behind it as `Tag`, on any build and under a clock that never moved; those later
    runs print no line, and the word `sealed` below exits 0. Read the journal back to that line as to a clock's,
    and name it in the escalation, for `{key_custodian}`, with the key file's change time, which
    `sudo stat -c %y -- <the file that status_key of {config} names>` prints with no key.
    With such a line or without one, read the
    schema the service seals and the time of the unit's last start: the `status_schema=<n>` line of the unit's running
    invocation, which each run prints once, ahead of the status line of the first tick whose sealed status it published,
    and the start that `--timestamp=unix` prints as `ExecMainStartTimestamp=@<seconds>`, a count of seconds since the Unix
    epoch. Read the line behind a reply that shows the unit running: take `ActiveState`, `InvocationID` and the start in
    one reply,
    `systemctl show -p ActiveState -p InvocationID -p ExecMainStartTimestamp --timestamp=unix kestrike-reconciler`, and
    where it reads `ActiveState=active` make the match in Bash, whose `PIPESTATUS` the line's last command prints, on the
    `InvocationID` the reply prints, written in the place of `ID`:
    `timeout 10 journalctl -o cat '_SYSTEMD_INVOCATION_ID=ID' | grep -x 'status_schema=[0-9][0-9]*'; echo "${PIPESTATUS[*]}"`;
    `-o cat` prints each entry's message alone and `grep -x` takes a line that is the schema line whole, so a line that
    holds the words inside another text does not match. Then take the reply once
    more. The last line prints the exit statuses of `journalctl` and of `grep`: `0 0` beside the line, `0 1` where the
    journal read whole and holds no such line, and a first status above 0 where `journalctl` failed, `124` where
    `timeout` ended it at its ten seconds, which is no read of
    the journal. Where the first status reads `124`, make the match once more with `timeout 60` in the place of
    `timeout 10`: the match reads every entry of the invocation, and each published tick adds one. A first
    status of `124` on that second match is no read of the journal either, and no third match follows. Exactly one printed line is the read: a run prints the line once
    (`announced` in `crates/kestrike-reconciler/src/run.rs`). Where the match prints two lines or more, record the schema
    as unread with the lines: the journal takes each line of the unit's output as an entry of its own, so a text with a
    line break that a line of the run quotes can stand as a whole line of this form, and the match takes it as it takes
    the run's own. The line is the running service's, and the start is that run's, only where both replies read `active`
    and print one `InvocationID` and one start. Each start of the unit is one invocation, so the match leaves out a line
    that an earlier run printed, a run of another build among them. The replies keep the read to a running unit: a stopped unit
    that the service manager keeps loaded, one that ended `failed` and one that waits for its restart each keep the
    `InvocationID` of their last run, whose line the match alone would print. Where a reply reads another state than
    `active` or the two print different `InvocationID`s or starts, neither the line nor the start is a read of a running
    service: record the schema as unread and classify the unit anew by this step's Action. Where the match prints no
    line behind the statuses `0 1`, the run has published no sealed status, the running build prints none or the journal
    has dropped it: record the schema as unread. Where `journalctl` failed, record the schema as unread with both
    statuses. A service started on another build can seal another schema than the evaluator's reader accepts; that
    reader refuses each status by name, `Schema { found: <n> }`, while the unit, the line and `status.json` read as on
    any other day, and from that start, in a zone whose status the evaluator accepted before, `status-late` and `status-absent` are the
    two rows of the status that fire, 20 s and
    60 s behind the last status that reader accepted
    ([the sealed status's schema](../../agents/reconciler.md#the-sealed-statuss-schema)). A reader of the running schema
    refuses a status as well, as `Flag`, where the status carries a label that the reader's own contract lacks, such as
    a gate reason appended at an unchanged schema: the same two rows then fire behind the tick that first sealed the
    label, inside a run and with no start ahead of them. An evaluator that holds both
    readers raises the same two rows from the earlier reader's catalog behind every change of the schema, a return among
    them, while the reader of the running schema accepts each status: the ticket alone tells no missing reader from a
    kept earlier one. From schema 13 on a label joins a table of the status under a new schema alone. The record of the status reader entry that covers the running file
    ([RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares))
    states whether the reader of the schema this run seals was shown ahead of the install: name that record, or that
    none covers the file, in the escalation. Record the line, the start's
    count with its time in UTC ([the recipe](README.md#reading-the-reconciler-status)), and whether the start followed a change of the
    binary, with the time of that change held to the start as a count of the same epoch; the start followed the
    change only where its count reads two or more above the change's, the room that step 2 gives a change that
    the kernel stamps from a coarser clock; a smaller difference, a change time that cannot be read, a change
    that a file server stamped and a step of the wall clock that cannot be ruled out are recorded as not shown. The service runs as built, so
    leave the unit running. Read `status.sealed` with the word `sealed` of the binary at the path the shipped unit's
    `ExecStart` names ([reading the reconciler status](README.md#reading-the-reconciler-status)), behind a document
    that counts:
    `sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler sealed --config {config} --field zones.tick 2> <capture>`,
    where `<capture>` is a fresh file that only the operator can read, made ahead of the run as step 2 makes the
    capture of a `verdict` run, so that no line of standard error reaches the terminal; record the exit status. The word
    hands the file to its own build's status reader, which keeps nothing, under the `writer` of `{config}` and the
    key of the status key file as both stand at the read. Exit 0 prints the sealed status's `tick`: where that is
    the document's `tick` or above, this build's reader takes the seal under the key file as it stands now. That
    shows nothing of the evaluator's reader, which keeps the stamps it took and can refuse a repeat. Use what
    standard output holds behind an exit 0 alone, and discard it behind every other exit. Read the capture of a run
    that ends otherwise by its label, with step 2's reads and one more:
    `grep -a -m 1 '^kestrike-reconciler: ' <capture> | grep -q '^kestrike-reconciler: the state directory'; echo $?`
    tells by a 0 a line of this word on the file, which holds no word of a key and none of `{config}` but the zone's
    number, and is read whole. An exit 1 is one of three ends. Behind that line the word refused its input and
    printed no `tick`:
    `the state directory holds no status.sealed` behind a tick whose seal failed, which the journal names;
    `could not be read` for a file that is not the private file the service writes;
    `does not verify as a status of this run's writer` with the reader's refusal in parentheses; or
    `holds no part of zone` under a `{config}` that names another zone than the run that sealed. A refusal `Tag` is
    bytes that do not verify under the key file as it stands now: the running service read its key file once, at
    its start, so a key file changed since that start refuses the seal as changed bytes do. `Writer` is a file
    whose header names another writer than `{config}` does, and `Schema { found: <n> }` a file whose header names
    another schema than the binary at the path reads. A refusal describes the file that was refused and is no
    answer of the word: the reader takes that writer and that number from the file ahead of its tag's check, so
    neither says what the running service seals. Take the service's schema from the `status_schema=` line that this
    step read in the journal of the running invocation and its writer from the `writer=<n>` of that invocation's
    first line, and the schema that the installed file seals from its `--version`
    ([RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)),
    never from a refused file. Behind the line that step 2's read of `standard output: ` names, standard output
    refused the answer: it can hold the first bytes of the `tick`, and the run shows nothing of the seal. Every
    other exit 1 is a failure ahead of the word, a first line of `sudo`'s own, which step 2's fourth read tells, or
    a start that could not set the core limit or the file size signal's action; an exit 126 is the CPU check, whose
    line step 2's read names. Exit 2 is a refused command line or a refused
    `{config}`: read its capture by its label, as step 2 reads a `verdict` run's. Of a refused `{config}`, a
    first line under one of the labels `configuration file:`, `configuration field` and
    `zone configuration refused:`, pass on the exit status and that label alone, the class of the refusal, and
    not its line, which stays in the capture and goes where step 2 sends a capture; a line under `directory file:`
    or `status key file:` is read whole, as in step 2. The reads of the status's
    collection and of the evaluator's acceptance are
    `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with the journal, the word's exit status with its
    `tick` behind an exit 0, with its line where this step reads that line whole and with its label alone
    otherwise, and, where read, the `status_schema=`
    line and the start's time in UTC, for the evaluator's reader to take the schema the service seals.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the unit status and journal; for the directory branch, the reply of `systemctl show` at each
  boundary (`ActiveState`, `InvocationID` and `ExecMainStartTimestamp`) and the closing reading where one was
  taken, each as read, and the document the branch was taken on, with its `run` and `directory_read` members
  as printed and its whole seconds with their time in UTC, or that no document counted; for the read of
  the schema, both replies, the two exit statuses and the line, or the words that the schema is unread.

### Step 2: Confirm static behavior during a control-plane outage

- **Effect:** READ-ONLY
- **Precondition:** the unit runs.
- **Target proof:** the zone's `status.json`.
- **Action:** read `complete.instances`, `complete.volumes`, `verdicts` and the shard rows' `blocker`
  (`ControlPlaneUnavailable`). Check each of the three describe calls the loop sends, since one can fail alone,
  and list every page, as the loop does: a page that fails, or a reply it cannot use, leaves the whole listing
  `Unlisted` (`ZoneListing` in `crates/kestrike-aws/src/ec2/pages.rs`):
  `aws ec2 describe-instance-status --profile {ec2_read_profile} --region {region} --include-all-instances --filters Name=availability-zone,Values={zone_name}`,
  `aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name} --page-size 100` and
  `aws ec2 describe-volume-status --profile {ec2_read_profile} --region {region} --filters Name=availability-zone,Values={zone_name}`.
  The loop also stops at `pages` pages of each describe action and at the listing's deadline
  ([the reconciler guide](../../agents/reconciler.md)): compare the number of volumes and instances listed with
  what `pages` of `{config}` covers for each action (the loop asks for 100 volumes a page of `DescribeVolumes`,
  1000 statuses a page of `DescribeVolumeStatus` and 1000 instances a page of `DescribeInstanceStatus`). That
  comparison reads `pages` of `{config}` as the file
  stands at the read; the unit lists with the `pages` it loaded at its start. So the value read is the unit's
  only where `{config}` is shown unchanged since that start, by the readings of the Deviation's comparison
  with the start, taken on both sides of the read, in this order: the unit's state, `InvocationID` and start
  in one reply first; the two change times and then the resolution of the path; the read of `pages`; the two
  change times and then the resolution of the path once more; and the same reply again last. The readings
  ahead of the read decide whether the file is opened: where they do not show `{config}` unchanged since that
  start, where a step of the wall clock between them cannot be ruled out, or where a run of `verdict`
  refused `{config}`, read no content of it, since what stands at that path is
  then not known to be the configuration the unit loaded. The readings behind the read decide whether the
  value counts, and no reading ahead of it stands in for them: a change of `{config}` between a reading of
  the times and the read of the value passes that reading, and a change with a restart of the unit between
  the read of the value and a first reading of the start passes a start that is read behind the value alone.
  Read the resolution of the path behind the two change times each time: a parent directory put back between
  the two readings shows in the changes of the directories alone. Where the two replies do not read `active` with one
  `InvocationID` and one start, where the readings on either side of the read do not show `{config}`
  unchanged since that start, where a step of the wall clock between the readings cannot be ruled out, as
  that comparison has it, or where a run of `verdict` refused `{config}`, hold `pages` as not read: compare
  no count with it, name no page
  bound as a cause from the counts alone and record that `pages` was not read. A first-item probe shows less: it
  can pass while a later page fails. The
  instance listing needs `--include-all-instances`: the loop lists stopped instances too
  (`crates/kestrike-aws/src/ec2/instances.rs`), and the CLI leaves them out by default.
  These run under the read profile, on the host that holds `{ec2_read_profile}` and not on `{reconciler_host}`:
  they show the provider's side as that host and that role reach it, and neither the reconciler role's access,
  an owner's, nor the reconciler host's road to EC2. The unit's own failed listing stands in its journal: a tick
  whose instance or volume listing failed prints one line, `kestrike-reconciler: tick <n>: instances: <failure>`
  or `kestrike-reconciler: tick <n>: volumes: <failure>`, with the first failure that listing met (`Refusal` in
  `crates/kestrike-aws/src/ec2/pages.rs`; [the reconciler guide](../../agents/reconciler.md#failed-reads)).
  `status.json` shows such a listing as `instances` or `volumes` false under `complete` and keeps no cause. For
  `enumeration-unlisted` read the owner's
  `entries.enumeration` ([reading a host report](README.md#reading-a-host-report)), which names no cause.
  A journal line explains a document only where the line's `tick <n>` equals the document's `tick` and both
  are the running invocation's; otherwise record the cause of that document as unread.
  The read of an owner's failed or denied calls is `TBD - BLOCKS EXECUTION`.
  For the volume listing alone, the service's read can be made once by hand, by a process of its own, with the
  binary at the path the shipped unit's `ExecStart` names:
  `sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler verdict --config {config}` on
  `{reconciler_host}`. Make that run only behind a document that counts, as the Deviation's comparison has
  it; with none inside this step's timeout, make no run. That process reads the instance role's credentials from the instance's metadata service
  at the run, and nothing it prints attributes its read to an authenticated principal. The read role cannot
  make this run: its one sudo rule allows the read of `status.json`
  alone ([reading the reconciler status](README.md#reading-the-reconciler-status)), and the command reads the
  directory file and the status key file as `{reconciler_user}`, neither of which it prints. It needs the sudo
  rule the Required access row names for it; where that rule is not at hand, leave the run out, and the step's
  other reads stand without it. Before every `verdict` run, including the first and the one permitted retry,
  capture standard error separately from standard output in a fresh file readable only by the operator or omit
  that run if private capture is unavailable; for a configuration refusal, an unclassified diagnostic or an
  abnormal termination, record the status and, for standard error, only a fixed input-free label (or
  "diagnostic withheld") and its disposition, and send the whole stream, unread beyond classification, only to
  `{escalation_security}` by a protected channel or withhold it if none is available. The capture is the
  operator's own shell's and changes no `sudo` rule: make the file first (`mktemp` gives its owner alone
  access) and name it behind `2>` at the end of the command line, so that no run's standard error reaches the
  terminal. Read the capture of a run that exits 2 or 1 by its label, with commands that show no part of a
  line behind a label of `{config}`; in them `<capture>` stands for that file. They count only where the
  path `{config}`, as the run's command line gives it, holds no colon and no control character: the program
  prints that path as it was given, so a path that holds a label's words behind a colon, or a line's end,
  has the reads name a label or a line that the program did not print. For such a path make none of them:
  the capture is an unclassified diagnostic and stays unread. The first,
  `grep -a -m 1 '^kestrike-reconciler: ' <capture> | grep -a -o -E '^kestrike-reconciler: [^:]+: (configuration file:|configuration field|zone configuration refused:|directory file:|status key file:)'`,
  prints the opening words of the program's first line in the capture where that line opens so, the program's
  name, the path it was given and one of the five labels, and no other part of the file; a line of `sudo`
  ahead of the program's changes nothing of it. One of the first three labels is a
  refused `{config}`: read the file with no further command. `directory file:` or `status key file:` is a
  line this step reads whole. Where that command prints nothing, three reads that print their exit status and
  nothing else tell three other lines this step reads whole, each by a 0:
  `grep -a -m 1 '^kestrike-reconciler: ' <capture> | grep -q '^kestrike-reconciler: the boot clock: '; echo $?`,
  a failed clock, by the program's first line as the first read takes it, so that a line of `sudo` ahead of
  it hides no failed clock;
  `grep -a -m 1 '^kestrike-reconciler: ' <capture> | grep -q '^kestrike-reconciler: standard output: '; echo $?`,
  a standard output that refused the run's lines, by the program's first line as well; and
  `grep -q -x -F 'usage: kestrike-reconciler init --config <file>' <capture>; echo $?`, a refused command
  line, by the first line of the usage under it. Behind an exit 1 alone, and where none of the three names
  its line, a fourth,
  `head -n 1 <capture> | grep -q -v '^kestrike-reconciler: '; echo $?`, tells by a 0 a first line that is not
  the program's, which is `sudo`'s own. Behind an exit 2 that read names nothing: a line of `sudo` can stand
  ahead of the program's own, which may be a refused `{config}`. Behind an exit 126,
  `grep -q -x -E "kestrike-reconciler: refused: this host's CPU lacks [a-z0-9, ]+, which the native install in this process is compiled for \([a-z0-9-]+\); start it on a host whose CPU has them, or start a build made for this host's CPU" <capture>; echo $?`
  tells by a 0 the CPU check's line, a line this step reads whole: it holds the name `kestrike-reconciler`,
  under which this step's command starts the file, the kernel's names of CPU
  features and a core's name, and no word of `{config}`. Show the file (`cat <capture>`)
  only where one of these reads names a line this step reads whole; a capture that none of them names is an
  unclassified diagnostic and stays unread. Ahead of every run, the one permitted retry included, read
  `date -u +%s` on `{reconciler_host}`
  and record the count it prints: the Deviation's test of whether `{config}` changed after a run holds the
  change times of `{config}` to that reading. The command builds the volume listing with the service's
  constructor, from
  `{config}` as the file stands at the run: at most `pages` pages of each describe action and the listing's one
  deadline for both. It calls the listing once and prints the result on standard output, the first line and
  the volume lines this step reads (`fn report` in `crates/kestrike-reconciler/src/verdict.rs`; `fn verdict`
  in `crates/kestrike-reconciler/src/process.rs` hands it a buffer, writes that buffer to standard output
  once and prints the line of a failed
  clock on standard error). The run is not the
  unit's own read. The unit keeps the `pages`, the zone name and the `loss_ticks` it loaded at its start, and it
  may sign with credentials it holds; a run holds none at its start and reads them from the instance's metadata
  service inside its one read. The wait of at most 500 ms bounds each credential refresh and not that read,
  which the listing's deadline bounds. Where `time` stands ahead of the command, a run shorter
  than the listing's deadline (10 s) did not end there only where the host's clock did not step inside the run:
  `time` reads the wall clock, and the deadline runs on the monotonic one. A longer run rules nothing out. The
  command writes
  nothing: it opens neither `{state_dir}` nor the store table and takes no lock, so it runs beside the running
  unit, and it sends `DescribeVolumes` and `DescribeVolumeStatus` alone (the reconciler guide's
  [commands](../../agents/reconciler.md#commands) and [deployment](../../agents/reconciler.md#deployment)). Its
  first line reads `volumes=complete` with `listed=<n>`, and the command exits 0, where both actions answered
  whole and the merged listing named each volume in one form, which is the loop's own test of a volume read: each
  row the listing holds for one volume states the same state, status, attachment entries in any order, capacity
  and layout. A listed volume needs no row of the status listing (the second limit below). The first line reads
  `volumes=incomplete` with no volume line, and the command exits 5, where the listing failed or two rows of one
  volume differed, which names it in two forms. A run whose listing failed prints one line on standard error,
  `kestrike-reconciler: the volume listing: <failure>`, the first failure of its own listing, in the forms of
  the unit's `volumes:` line ([the reconciler guide](../../agents/reconciler.md#verdict-output) lists them and
  the command's limits); a listing that returned its rows and that the loop's read refused prints none.
  A run that exits 2, or 1 on a failed clock, prints no line on standard output; on standard error it prints
  one line, and for a
  refused command line that line and the usage. A run whose standard output refuses its lines can print nothing
  there as well: it exits 1 behind a complete read and 5 behind an incomplete one, and names standard output on
  standard error. The read of the capture names that line, and behind its exit 1 the Deviation gives one
  further run with standard output sent to another file. So a missing
  first line alone shows
  no exit 2 and no failed clock. An exit 2 is a
  refused command line or configuration: the line names the file and the failed check as the journal's line of
  a refused start does, and step 3's branch for exit 2 lists those lines. A refusal that the run alone shows
  authorizes no repair: this step repairs nothing and leaves the unit running, and its Deviation says where
  the line goes. Where the unit's own journal or documents show that its loop refuses the directory file,
  step 1's directory branch and step 3's repair for a running unit apply, with their approval and target proof
  as they stand, beside the routing of the run's line. An exit 1 whose line reads
  `kestrike-reconciler: the boot clock: ...` is a boot clock that failed to read. An exit 126 whose line the
  read above names is the CPU check's refusal of the file at that path on this host, ahead of any read of
  `{config}` and of the provider: it shows nothing of the control plane, and the unit's next start of that
  file ends at the same line. Record the line, leave a running unit as it is and escalate to
  `{escalation_owner}` with step 3's branch for exit 126. `sudo` exits 1 as well where it
  refuses the command or cannot start it, with a line of its own: that run did not start. Behind a complete
  first line each listed volume has a line
  `volume=<id> state=<state> status=<status> verdict=<verdict>`, the verdict being the loop's for that volume at
  one observation: `Available`, `Impaired` or `none`
  ([the reconciler guide](../../agents/reconciler.md#verdict-output)). The lines name every volume
  `DescribeVolumes` lists for the account in the zone, the cache's and any other; a status row for a volume that
  listing does not hold adds no line. The command has two limits. First, one run is one observation: the loop
  reads a volume lost only behind at least two consecutive complete observations of state `error`, whatever
  its status reads (`loss_run` of the first line, from the `loss_ticks` of `{config}` at the run, `zone_loop/evidence.rs`)
  and the command keeps no count between runs, so a volume in state `error` prints `Impaired` under every
  status, and no run prints `Lost`. Whether the loop judged a volume lost stands in no run of this
  command. The shard's row of the unit's `status.json` shows the plan the loop made, which can stand ahead of
  a loss: read it as [RB-route-device](RB-route-device.md#decision-table) reads it, beside that guide's joined
  volume listings and the shard's record.
  Second, `InsufficientData` covers two cases, a status the provider reports so and a listed volume its status
  listing left out, and the verdict is the same for both: `none` in every state but `Error`. The command reads no instance, no host report and no
  store record: it shows nothing of the instance listing and judges no shard.
- **Expected invariant:** no shard row changes `target` on control-plane evidence; a shard whose plan needs that
  evidence reads `StandbyUnknown` or `OwnerUnknown`, or carries the blocker `ControlPlaneUnavailable`; a shard
  whose plan needs none keeps its state, such as `Protected` for a live owner with a named standby
  (`zone_loop/plan.rs`); no volume reads lost from an incomplete listing.
- **Timeout:** `{control_plane_wait}`.
- **Deviation:** a describe call fails with an access denial: the principal lost an action; escalate to
  `{escalation_owner}` with the error and the principal. The three full listings pass under the read profile
  while the reconciler, an owner or a run of `verdict` still cannot list: a passing CLI listing shows the
  provider's side for the read profile and nothing of that principal's own read. That read can have met a
  denial, a failed credential read or connection, the `pages` stop, the listing's deadline, a reply the loop
  cannot use, or two rows of one volume or of one instance that differ, which for a volume names it in two
  forms. The unit and the run list through one adapter, which refuses the last two with every call allowed,
  and a CLI listing that passes can hold them as well. The unit's journal line of the tick and the run's line
  of standard error name which of them a listing met, by its first failure. Route a failed listing by its
  line, one entry for each outcome:
  - `failed at Credentials`: the read of the instance role's credentials failed ahead of any request to EC2,
    and the kind names the metadata service's answer
    ([the reconciler guide](../../agents/reconciler.md#credential-read)). Escalate to `{escalation_owner}` with
    the line and, where its kind reads `invalid data`, with the time `date -u` prints on `{reconciler_host}`
    beside a reference clock's: a host clock that runs ahead of the credentials' `Expiration` reads a sound
    answer so. A line that ends `operation would block` is the exception: no refresh thread of the listing's
    client could take the read, by the unit's task limit or by two reads still in flight, and the line names
    no answer of the metadata service; escalate it to `{escalation_owner}` with the line.
  - `answered HTTP 403 with the code UnauthorizedOperation`: a denial for the role the listing signed as; the
    principal lost an action. Escalate to `{escalation_owner}` with the line and the principal.
  - `with the code RequestLimitExceeded`: a throttle of that role's calls. `AuthFailure` or `RequestExpired`:
    credentials EC2 could not validate, or a request time outside the window EC2 accepts. Escalate to
    `{escalation_owner}` with the line.
  - `failed at Connect` or `failed at Exchange`: the name lookup, the connection or the listing's deadline
    (`timed out`) on the reconciler host's road to EC2. Where the CLI listing of the same action fails as
    well, with a server fault, a timeout or a connection failure and no denial or throttle of the read
    profile, escalate to `{escalation_provider}` with the line. Where the CLI listing passes and the line
    reads `failed at Connect`, the call ended on `{reconciler_host}` ahead of its first request byte, and the
    line's `(step: <step>)` names the part where it holds one: make the two reads of
    [RB-store-degraded step 1](RB-store-degraded.md#step-1-confirm-the-outage) on `{reconciler_host}`, a few
    times each, with EC2's endpoint `ec2.{region}.amazonaws.com` in the place of the store's, escalate to
    `{escalation_network}` with the line and both readings, and tell `{escalation_owner}`. A line of that
    branch that reads `failed at Connect after <time>: timed out` with no `(step: <step>)` is the exception:
    the listing's deadline ran out on `{reconciler_host}` ahead of that request's send, as behind a slow
    credential read, and no connection was tried for it
    (`Client::signed` and `Https::send` of the listing's client). Make the two reads and escalate to `{escalation_owner}` with the line
    and both readings, to check the listing's deadline; the line goes to `{escalation_network}` only where a
    reading shows a failed connection. A `(step: lookup)` of another kind than `WouldBlock` and each cause of the TLS handshake, `(step: expired)` and `(step: not-valid-yet)` among them, go through [RB-store-degraded step H1](RB-store-degraded.md#step-h1-read-the-hosts-resolver-clock-and-peer) with EC2's endpoint and keep the escalation that step selects, `{escalation_owner}` for a host clock that reads wrong. A line that reads
    `(step: lookup) after <time>: operation would block` is the exception: the unit's task limit or its
    lookup helpers, held by lookups that have not returned, refused the lookup
    ([the reconciler guide](../../agents/reconciler.md#name-service-and-network-path)), so escalate it to
    `{escalation_owner}` alone, with the line. A line that reads
    `(step: lookup) after <time>: too many open files` shows a lookup that met the unit's descriptor limit:
    beside the two readings and their escalation, read the limit by the command of step 3's branch for exit 4
    with `Too many open files (os error 24)`, and give `{escalation_owner}` the line and the reply. Clean
    readings beside a line that reads
    `(step: lookup) after <time>: uncategorized error` can be the configuration's: the run asks for the
    endpoint that the `region` it loaded builds, the readings ask for `{region}`'s, and a loaded `region`
    that names no region gives that line at once. Say so to `{escalation_owner}`. Change no resolver
    file and no trust store under this runbook. In every other case escalate to `{escalation_owner}` with the
    line. A status of 500 or above, with or without a code and other than `RequestLimitExceeded`, is a
    server fault of EC2 and goes to `{escalation_provider}` or to `{escalation_owner}` by the CLI listing, as
    above.
  - `holds a further page behind the page bound of <pages>`: the `pages` stop. Compare the counts with what
    `pages` covers, as below.
  - `item <n> of <action> is a row the listing cannot read ...`,
    `answered HTTP 200 with a reply the listing cannot use` and every other status or code: the provider's rows
    or reply. `<n>` counts the action's rows in the order EC2 returned them. Escalate to `{escalation_owner}`
    with the line.
  - No line beside a false `complete.instances` or `complete.volumes`: take step 1's directory branch only
    where the document reads `directory_version` null or its rows read `Unobserved` with source `Directory`
    or `Succession`. Otherwise the listing returned its rows and the loop's read refused them, as for a
    volume in two forms, or the line was not read: record the cause as unread and escalate to
    `{escalation_owner}`. A run of `verdict` that exits 5 with no line it names goes the same way, whatever
    the unit's documents read.

  `status.json` and the run's first line tell no cause from another, except that the tick's duration can rule
  the deadline out for the
  reconciler's own listings: `status.json` reads it as `ended_us - observed_us`
  ([the reconciler guide](../../agents/reconciler.md#tick-timing)), a difference in microseconds of two
  readings of the loop's clock, which counts from the run's start and gives no time of day, and
  `jq '(.ended_us - .observed_us) / 1000000'` on the document prints that difference in seconds; a listing
  that ended at its deadline ran for the whole of it (10 s, 10000000 in the difference) inside its tick, and
  so a tick shorter than that deadline did not end a listing
  there. A longer tick rules nothing out. Name a denial only where a call's error shows one: it means the
  principal lost an action. A listing that ran past
  `pages` in one of its describe actions, or past its deadline, rests on the setting or the provider's pace: EC2
  may return fewer items a page than it is asked for, and slow pages spend the listing's one deadline, so the
  loop can fail where the CLI's listing and its counts pass. Compare the counts with what `pages` covers and name
  no cause they do not show. While `complete.volumes` reads false the loop judges no volume,
  and no alarm row tells of one that fails, whatever ended the listing: make
  [the joined volume listings](README.md#joining-the-zones-two-volume-listings) under `{ec2_read_profile}`
  first. Then escalate to `{escalation_owner}` with the counts, the status lines and each row of those listings
  that reads state `error`, or status `impaired` or `warning`, with its volume ID. A `pages`
  stop ends with a higher `pages` in `{config}` and a new start of the unit, and no step of this runbook makes
  either: name the stop in the escalation. The owner of the unit's configuration raises `pages` by the copy, the
  proposed file, the locks and the rename of [RB-census step 3](RB-census.md#step-3-raise-the-cap), and starts
  the unit again: the service reads `{config}` at its
  next start ([the reconciler guide](../../agents/reconciler.md#configuration-file)). A run of
  `verdict` that exits 5 shows one read of the volume listing that was incomplete, and its line of standard
  error names the first failure that read met. The line is the run's: it shows what a process of
  `{reconciler_user}` met on this host at the run, and the unit's own listing can have failed for another
  cause, which the unit's journal line names. It does not show that the run signed as the unit's
  role, or that a signed request was sent: a credential read that fails ends the read ahead of its first
  request. Route it by the entries above and escalate with its
  first line and that line; where the unit's
  documents read `complete.volumes` true beside it, say so, since the run's failure is then the run's own and not
  the unit's listing. A run that exits 0 while `complete.volumes` of the document read before the run reads false
  shows one volume read that completed after that tick's, and nothing of the unit's own listing. In each
  document this comparison uses, the one read before the run and the next one, read the directory's admission
  first: where `directory_version` reads null, or the shard rows read `Unobserved` with source `Directory` or
  `Succession`, that tick refused its directory file and made no listing, so its false `complete.volumes` shows
  no failed volume listing, and step 1's directory branch applies. The wait and the escalation that follow are
  for a tick that admitted its directory. Where that
  incomplete volume listing is this step's only finding, read the next document the unit publishes, inside this
  step's timeout, before escalating it: where it reads `complete.volumes` true, the unit's listing completed
  again; where it still reads false, or the unit publishes none inside the timeout, escalate as above with the
  documents and the run's first line. A denial, a failed instance listing and an owner's failed listing are
  escalated as above without that wait. Whether `{config}` changed after the unit's start is read behind the
  run, from three readings: `sudo stat -c '%F %Z' -- {config}` and `sudo stat -L -c '%Z' -- {config}`, the
  last change of the name and of the file it resolves to (its content, owner or mode), of which the later
  counts, and the start of the unit's process, which loads `{config}` once, at that start. The two changes
  show nothing of the path above the name: a symbolic link in a parent component, a middle link of a chain
  at the name, or a parent directory that a rename or a mount replaced leads the same path to another file
  whose two changes read ahead of the start. So the comparison counts only where the resolution of the
  whole path is shown unchanged since the start: `sudo namei -l -- {config}` lists no symbolic link in a
  component, the name included, and `sudo stat -c '%Z' --` on each directory above the one that holds the
  name prints a change below the start's seconds less 1. The directory that holds the name is left out of
  those readings: its change moves with every entry made or removed in it, as each edit of a directory file
  that stands beside `{config}` makes and removes them, and the readings hold without it what it would
  show. Another file at the name shows in the two changes of the name, since a create, a link and a rename
  each stamp the change of the file they name on xfs and ext4; on a file system of another type, which
  `sudo findmnt -n -o FSTYPE -T {config}` prints, read that directory's change as well. Another directory in
  its
  place shows in the change of the directory above it. Read the resolution behind the two changes, and each
  of those directories from the nearest outward: a directory's change shows what was done to its entries,
  so each is read behind the entry it holds. Such a change moves with every entry made or removed in its
  directory, so this rule stops on an unrelated change there as well. Neither reading shows a mount made over a component, or taken
  off one, since the
  start: where `{host_change_record}` does not rule one out, or a reading fails, `{config}` is not shown
  unchanged, and each place that takes a value of `{config}` by this comparison takes its stop. Take the start
  once ahead of the document read before the run, once behind that document and ahead of the run, and once
  behind the last document this comparison uses,
  each time together with the unit's state and `InvocationID` in one reply, as step 1's rule for both steps
  has it. The document read before the run counts by the two replies around it, both taken ahead of the
  run, and the last reply shows that one invocation ran across the whole comparison:
  `systemctl show -p ActiveState -p InvocationID -p ExecMainStartTimestamp --timestamp=unix kestrike-reconciler`.
  Each of the three readings is a count of whole seconds since the Unix epoch, which reads the same in every
  time zone: `%Z` prints a change so, and `--timestamp=unix` prints the start as
  `ExecMainStartTimestamp=@<seconds>`. The
  run can have read another configuration than
  the unit's, or the documents can be of two runs of the unit, in each of seven cases: the later change is at
  or after the start, which prints in whole seconds, so that a change inside the start's second counts as
  after it, and so does a change inside the second before it, since the kernel stamps a file's change from
  a coarser clock than the start is read from and a change just behind the start can print the second
  before it: on counts that is a later change that reads at or above the start's seconds less 1; two
  readings of the start differ; a reading fails; a step of the wall clock between the
  times cannot be ruled out, since each of these times is that clock's; a document this comparison uses
  names another invocation than the replies', or none; at a reading the unit does not read `active`, or its `InvocationID` at a
  later reading differs from the first reading's; or the resolution of the path of `{config}` is not shown
  unchanged since the start, by the rule above. Equal readings of the start, with one `InvocationID` and the
  state `active` at each reading, show that one invocation of the unit ran from the first reading to the
  last,
  and not that the running process published the first document: a document counts as that process's only
  where its `run.invocation` equals the `InvocationID` of the reply ahead of it and of the reply behind it,
  as step 1's Action compares them.
  Every other document, one whose `run.invocation` reads `null` among them, is held as another process's,
  the fifth case. The changes and the start are readings
  of one clock, the wall clock of `{reconciler_host}`, where `{config}` stands on a file system of that host:
  a change that a file server stamped is no such reading and shows no order. Record
  each count, a change's and the start's, with its time in UTC
  ([the recipe](README.md#reading-the-reconciler-status)). In
  each of the first four cases escalate on the unit's documents and record the run apart. The seventh takes
  the same route. In the
  fifth, for the closing document, wait inside this step's timeout for the unit's next document and compare
  with that one, or escalate
  on the unit's documents and record the run apart; take step 1's directory branch on no document that
  does not count. The document read before the run has no such wait behind the run, since a document that
  is published behind the run can be of a tick that began on either side of it and so cannot stand for the
  reading ahead of the run: count that document ahead of the run and, where it does not count, make no run
  yet and read the unit's next document in its place. Where no document counts inside this step's timeout,
  make no run and escalate to `{escalation_owner}` with the replies and the documents read. Where a finished run has no document read before it that counts, record the run with no
  comparison. In the sixth this step's Precondition no longer holds: the comparison counts for nothing,
  record the run apart, and take step 1 again to classify the unit before any repair. A run whose capture the
  read of `standard output:` names made its read and lost its lines: behind its exit 1 the read was complete,
  the line quotes no file, and the one further run sends standard output to another file of the operator's
  own and is read by its own status. A run that prints no
  first line and exits 2, or 1 on a failed clock, made no volume read: keep what it printed on standard error, which is one line
  or, for a refused command line, that line and the usage under it, and which for a refused `{config}`, or an
  exit 2 that may be one, is kept whole and unread for `{escalation_security}` alone, change nothing and
  leave the unit running.
  The command keeps its exit status where standard error refuses its line (`fn report` of
  `crates/kestrike-reconciler/src/cli.rs`), so an exit 2 or 1 whose standard error is empty, cut short or
  none of the lines this step names shows no file, no clock and no `sudo`: it is an unclassified diagnostic,
  and the rule ahead of every run holds its standard error, for an exit 1 as for an exit 2, which may be a
  refused `{config}`. Read no more of it than its classification takes, by the Action's reads of the
  capture, keep the status and standard output,
  and run the command once more, captured as every run is and never on the terminal, since the command only
  reads. Classify the further run by its own status and by the file and the failed check its line names,
  where the label stands as the program prints it, directly behind `kestrike-reconciler:` and the path of
  `{config}`, and not as words found elsewhere in the line: a run so classified takes its own branch, with
  every report, read of metadata and party that branch owes. A `directory file: the path is not absolute` or
  `status key file: the path is not absolute` line is no failed check of a key file: it names a value of
  `{config}` and asks no `stat`, as below. A further run that is a refused `{config}` or may be
  one, is cut short, is none of the lines this step names or ends with a status other than 0, 5, 2 and 1
  stays under the rule and is passed on as no diagnostic of a key file. Where both runs classify nothing,
  escalate to `{escalation_owner}` with the status of each run, standard output and where each stream went,
  and send both runs' standard error whole and unread to `{escalation_security}` alone by a protected
  channel, or withhold it where none is at hand. The further run never releases the first run's stream:
  that run stays under the rule, and `{escalation_owner}` gets its status, standard output and where its
  stream went. No third run is made, and no run of `verdict` gives leave for a repair.
  A failed clock goes to `{escalation_owner}` with the line. A `sudo` that refuses the command or cannot start
  it started no run: its line is `sudo`'s own, where what the command prints on standard error opens with
  `kestrike-reconciler:`. Record it as no run of `verdict` and leave the run out, as the Action says of a
  rule that is not at hand; the step's other reads stand without it. An exit status other than 0, 5, 2 and 1
  is none that `verdict` returns (the exit codes of `crates/kestrike-reconciler/src/cli.rs`): the process
  ended another way, such as a panic, a signal or a start that failed ahead of the command's first statement.
  Read no line of such a run as a first line or a verdict; keep the
  status and standard output, hold its standard error under the rule ahead of every run as an abnormal
  termination's, change nothing, leave the unit running and escalate to
  `{escalation_owner}` with the status, standard output and where standard error went. An exit 2 goes by the
  file and the check its line names, in every case and whatever
  the unit shows of its directory file, and the run's refusal alone authorizes none of step 3's repairs. A
  run checks `{config}`, then the directory file, then the zone's values, then the status key file, then
  that the zone's name extends the region's name, and names the first check that fails and no other
  (`fn load` in `crates/kestrike-reconciler/src/config.rs`).
  The unit's loop also holds each reread of the directory file to the directory it last admitted
  (`fn admit` in `failover/zone_loop/observe.rs`), and a run holds it to none; the unit rereads the path it
  loaded at its start, and a run reads the path that `{config}` names at the run. The unit's path is
  `run.directory` of a document that counts: where it differs from `{directory_file}`, the unit rereads
  another file, and no reading of `{directory_file}` is attached to the unit's documents. So the unit can refuse by
  succession a directory file that a run accepts, a run can refuse a status key file or a `{config}` that
  changed after the unit read it at its start, and where both refuse a directory file, neither line shows
  that the file and the failed check are the same. Where the unit refuses its directory file as well (a document
  that counts reads `refused` or `unread` under `directory_read.outcome`), step 1's directory
  branch applies, with step 3's repair for a running unit, its approval and its target proof, on the unit's
  own document. It applies beside the routing of the run's line and not in its place, for a
  `directory file: ...` line as for a `status key file: ...` line and a line on `{config}`. A refused
  command line and a refused `{config}`
  (`configuration file: ...`,
  `configuration field ...` or `zone configuration refused: ...`) go to `{escalation_owner}` with the line,
  which for a refused `{config}` is the exit status and the line's opening words alone,
  and a refused command line with the usage under it; a
  `{config}` that another user owns or that its group or others may write goes to `{escalation_security}` as
  well, with its owner, group and mode (`sudo stat -L -c '%U %G %a %F %s' -- {config}`, which follows a final
  link as the loader does and shows the file at the path at this read, which can be another than the one refused). For a refused
  `{config}`, or an exit 2 that may be one, route and record by the exit status and the line's opening words
  alone (`configuration file:`, `configuration field` or `zone configuration refused:`): the rest of that
  line and of the stream can quote the file. Copy none of it into the ticket, a journal excerpt or
  `{evidence_store}`; send what the run printed on standard error, whole and unread, a further run's with it,
  to `{escalation_security}` alone by a protected channel, and where none is at hand withhold it and
  escalate by the status and the opening words. A
  `directory file: the path is not absolute` or `status key file: the path is not absolute` line names a
  value of `{config}` and no file: the loader refuses such a path ahead of any open, so read no file's
  metadata for it and route it as a refused `{config}`. For every other
  `directory file: ...` or `status key file: ...` line, the file the run refused is the one `{config}` named
  at the run: its directory file is the file that `directory` of `{config}` names, and its status key file
  the one that `status_key` names (`fn load` in `crates/kestrike-reconciler/src/config.rs`). Read the
  value that names the line's file from `{config}` ahead of the `stat`, and read the owner, group, mode, type
  and size of the file at that path with `sudo stat -L -c '%U %G %a %F %s'` on that path, which shows no
  content; read, print or copy no part
  of the file. The `-L` reads the file that the run opened: the loader opens the file through a final link,
  and a `stat` that does not follow one reads the link's own mode, 777, as a key file that others can read.
  Where that reading fails, record the metadata as not read. Where the line holds a path that differs from
  that value, record both paths, attach no reading to the run's line and route by the line alone. Where the path that `directory` names differs
  from `{directory_file}`, say so in the evidence
  and attach no reading of `{directory_file}` to the run's line. Read the two change times of `{config}`
  last, behind the value and the file's metadata, with the two `stat` commands of the comparison with the
  start, and take no earlier reading of them for this check: a change of `{config}` between an earlier
  reading and the value would pass it. Where `{config}` changed after the run, by
  those change times, or the value or the `stat` is not to be had, record the file's metadata as
  not read and route by the line alone; every report the line itself owes stays owed. `{config}` is held to
  have changed after the run where the later of those changes reads at or above the second before a reading
  of `date -u +%s`
  taken on `{reconciler_host}` ahead of that run, that is at or above the reading less 1, where no such
  reading was taken, and where a step of the
  wall clock between that reading and the `stat` cannot be ruled out. The second of room covers the kernel,
  which stamps a file's change from a coarser clock than `date` reads: a change just behind the reading can
  print the second before it. The two change times show nothing of the path above the name, as in the
  comparison with the start: a parent directory that was replaced behind the run, or a link put into a
  component, leads the same path to another file whose two changes read old. So read the resolution of the
  path as well, behind the two change times, by that comparison's two commands and in its order,
  `sudo namei -l -- {config}`
  and `sudo stat -c '%Z' --` on each directory above the one that holds the name: read behind the change
  times, those directories' changes also show a directory that was put back between the two readings. Hold
  `{config}` to have changed after the
  run as well where a component is a symbolic link, the name included, where one of those directories'
  changes reads at or above that reading less 1, where one of these readings fails, where a change is one that a
  file server stamped and so no reading of the host's clock, and where `{host_change_record}` does
  not rule out a mount made over a component, or taken off one, since that reading. A file that its group
  or others could read was open to them: the report that step 3's case of a readable key file owes goes to
  `{escalation_security}` and `{key_custodian}`, with the owner and mode as found. The `stat` shows the file
  as it stands at that read, and the run's line keeps no mode. Where the line reads
  `a key file must belong to this process's user and grant no group or other permission`, the run's checks
  refused the file ahead of any read of its bytes: the loader checks the file's type, its owner, its write
  bits and the private rule on a descriptor that reads no data, and opens the file for its bytes only
  behind them (`file::read` of the reconciler crate). The line shows that at the run root owned the file, or
  the file granted its group or others a permission to read or execute it; it does not show that the run, or
  any other process, read the file. Where the line reads
  `it belongs to a user other than root and this process's user` or
  `its group or others may write it`, the run ended at that check, ahead of the one that reads the other
  permissions: an account that is neither root nor `{reconciler_user}` owned the key file at the run, or its
  mode granted its group or others a permission to write it, and the line shows nothing of who could read
  it. The report to
  `{escalation_security}` and `{key_custodian}` is owed for every such line, each of the three, on the
  directory file and on the status key file, as a file
  that may have been readable, whatever owner and mode the reading shows now; it goes beside the routing of
  the failed check, with the reading as evidence. By that routing, every line of those two files other than
  the first of the three goes to the parties step 3 names for it, or to
  `{escalation_owner}` where step 3 names a repair
  and no party, with the line and that reading. Where step 3 names the party by the list that holds an entry
  or a line, which neither the run's line nor this step's reading shows, as for a `host 0` or a missing or
  repeated `host`, or by its rule on the components of the file's path, which the `stat` of the last file
  does not show, as for a `Permission denied` or the first of those three lines, the line
  goes to `{escalation_owner}`, `{escalation_security}` and `{key_custodian}`.
- **Retry or reconcile:** one further run of `verdict` for a run that exits 2 or 1 with no line this step
  names, and for an exit 1 whose line names standard output, that one with standard output sent to another
  file, each captured as every run is and never with standard error on the terminal, a further run that
  classifies itself taking its own branch, as the Deviation has it, and no run behind that one; none for
  every other branch.
- **Rollback or roll-forward:** none.
- **Evidence:** the documents, the status lines and the CLI call's error; the number of volumes and of
  instances each CLI listing returned, with the `pages` of `{config}` they were compared with, or that `pages`
  was not read; for a describe call that failed with an access denial, the action, the error whole and, where
  the error names one, the principal; for a run of
  `verdict`, the document read before it, its exit status, its duration where taken, for a run that exits 5 its
  line of standard error, for a tick whose listing failed the unit's journal line of that tick, and its first
  line or, where it printed none, what it printed on standard error where that line is one this step names and no
  refusal of `{config}` (one line, or for a refused command line that line and the usage); for a
  configuration refusal, an unclassified diagnostic or an abnormal termination, the status, standard output
  with no line of it read as a first line or a verdict, and for standard error only its fixed label, or
  "diagnostic withheld", and its disposition, a further run that classifies itself being recorded as its own
  branch records it; with these, the reading of `date -u +%s` ahead of each run, or that none was taken, the
  readings of the change times of `{config}` and of the resolution of its path, and the reply of
  `systemctl show` at each boundary (`ActiveState`, `InvocationID` and `ExecMainStartTimestamp`),
  each as read, each count with its time in UTC, and for each document its `tick`, its `run` member and its
  whole seconds with their time in UTC; for a
  `sudo` that started no run, its line; for a run that exits 2 over `{config}`, the directory file or the
  status key file,
  the path read, which for those two files is the value of `directory` or of `status_key` in `{config}`,
  and, where the directory file's differs from `{directory_file}`, that it does; the file's owner, group,
  mode, type and size as found, or that the line named a path that is not absolute
  and no file was read, or that the metadata was not read and why; and for a key file found readable by its
  group or others, or refused by one of the three lines
  `a key file must belong to this process's user and grant no group or other permission`,
  `it belongs to a user other than root and this process's user` and `its group or others may write it`,
  whatever owner and
  mode the reading shows, the report to `{escalation_security}` and `{key_custodian}` with that reading. No
  part of a key file's content reaches
  `{evidence_store}`.

### Step 3: Restart a stopped service

Read [the watermark rules](#watermark-rules) before taking any branch of this step.

- **Effect:** REVERSIBLE while the service only reads, as on this tree: it writes no store record and sends no
  mutating provider call ([the reconciler guide](../../agents/reconciler.md)). A service that actuates continues
  pending creates, attaches, detaches, flips and retirements at its start, and no stop returns those: for such a
  service this step's effect class and approvals read `TBD - BLOCKS EXECUTION` until the change that opens the
  production gate names them ([RB-activation](RB-activation.md)).
- **Precondition:** the unit is inactive, failed, or restarting after an exit 1 or any other exit outside 2 to 4 and 126
  (`Restart=always`, `RestartSec=75`); or step 1 found a running unit whose loop refuses the directory file, or
  one that prints no line; or the `moved-unserved` row of
  [RB-route-standby-capacity](RB-route-standby-capacity.md) sent a running unit here for the restart that
  releases a standby the loop withholds; or
  step 1 found a unit that runs again after a run ended. For that unit the Action reads the ended run's exit
  status and journal lines and issues no start, since the unit runs, and its rule for two runs in a row counts
  the ended run as the first.
- **Target proof:** for a unit whose run ended, the one reply of the Action's read, which holds the run's
  `InvocationID` with its `ExecMainCode` and `ExecMainStatus`; for a stopped unit whose reply prints no
  `InvocationID`, the service manager's records from the unit's last `Started` line on, as the Action's
  journal read prints them; for a unit that runs, one whose loop refuses the directory file and one that prints no
  line, the reply of `systemctl show` that step 1 took, which reads `active` under one `InvocationID`: such a
  unit has no exit to show. For a running unit that the `moved-unserved` row sent here, that reply is one that this
  step takes now, by step 1's command.
- **Action:** first read whether a hold of
  [RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) stands for
  this unit, under the unit's lock and by the rule in that step's Action, which states the lock, when a hold
  stands, when it has ended and what a file that cannot be read shows:
  `exec 8<{hold_file} && flock --nonblock 8 && [ /dev/fd/8 -ef {hold_file} ] && echo locked`, then `cat /dev/fd/8 && [ "$(tail -c 1 /dev/fd/8 | wc -l)" -eq 1 ] && echo whole`, then `exec 8<&-`. A read
  without `whole` is no read of the holds, and the file stands as a hold: this step appends no line and
  cuts no torn tail. A repair
  of the directory file takes `{directory_lock}` first, by part 1 of
  [the directory-file edit rules](README.md#editing-the-directory-file), and the unit's lock second, and then
  runs the edit as a caller that holds the directory lock. The
  unit's own fields show neither a hold nor its end: a clean stop exits 0 and leaves a `status.json` whose
  `client` reads `Admitted`. For a unit R1 left disabled on refusal, keep its prior enablement deferred through every
  check, including a table refusal that ends this Action early. Record `disabled` only if read; if it reads `enabled`
  or cannot be read, record that result and escalate to `{escalation_owner}`. Make no change under a standing hold or
  without the unit's lock. Before each intended start, find in `{hold_file}`, in step R1's evidence and in this step's
  evidence each run of step R1 with an outstanding return for this unit on this host. Read each `end` line
  marked `left` with R1's evidence of what was not returned. Count a return left under another run's hold, a
  documented return skipped for an unknown disposition once the records identify the acting run and resolve that
  disposition, and a refused return, including a boot setting recorded as withheld. Each stays outstanding until a
  later checked start of this unit on this host is recorded for that run. A refusal does not establish a written
  `end`; a standing hold still blocks the start. A run shown to have written no `hold` made no act on the unit. An
  unread file stands as a hold. If the records cannot resolve a skipped return, including the prior state needed for
  it, leave the unit stopped, record what is unknown and escalate to `{escalation_owner}`; do not treat it as a
  cleared return. If the records show no such run, a unit under no hold takes this step by exit status without the
  table check. Keep each such line unchanged. A checked start has, in this step's evidence or the R1 Rollback's
  evidence, the matching table reply for that skipped run and this unit on this host, the subsequent start time and
  that start's `status_schema=` or first status line. A matching reply without the corresponding start does not
  discharge the skip. If the records cannot show whether a start followed such a line or, if it did, whether it was
  checked for that run, or any such run or its recorded `TableId` cannot be identified, leave the unit stopped, record
  what
  could not be identified and escalate to `{escalation_owner}`. Otherwise, before the locked read for that start, read
  `Table.TableId` once per such run for that run's table. `{store_table}` and `{region}` name the `table` and `region`
  fields of this zone's `{config}` for the intended start, as [Parameters](README.md#parameters) defines them. A check
  for a different table or region does not count; if the correspondence is unread, leave the unit stopped and escalate
  to `{escalation_owner}`. Make the read with
  `AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true command aws dynamodb describe-table --profile {store_read_profile} --region {region} --table-name {store_table} --output json`,
  the command of step R1, which reads the table at the provider's own endpoint whatever endpoint the profile
  or the environment configures. A reply is read only where it is one JSON object with a `Table` object. A matching
  `TableId` identifies the table at the time of that read. The unit's lock does not hold the provider's name binding:
  a change between the reply and the service's own open at start is not seen by this check.
  If a usable reply names a different `TableId`, do not start; record the run, the recorded and returned IDs and the
  attempt's time and escalate to `{escalation_store}`. If the read fails or yields no usable ID, do not start the
  unit; record the run, its recorded `TableId`, the attempt's time and the returned `Table.TableId` or why none was
  read, and escalate to `{escalation_owner}`. If the locked read for that start shows a further outstanding return not
  checked for this start, or a different or missing recorded `TableId`, do not start. At that read consult R1's
  evidence and step 3's checked-start records again and compare both with the locked file; if they do not account for
  every required run and reply, record the reason and escalate to `{escalation_owner}`. Do the same for a new line or
  a changed or missing recorded ID. For each required table check, reread `table` and `region` from `{config}` under
  the final lock. If either is unreadable or differs from the value used in that request, withhold enable and start,
  record the difference or failed read, and escalate to `{escalation_owner}`.
  Do not add a check and start on the earlier reading: a later attempt checks the
  newly identified run from the beginning of the Action and repeats the locked read. Take the lock and read the file
  again immediately ahead of each repair, among
  which this rule counts each removal of a second name of the watermark file, and of each start
  that a responder
  issues in this step, by whatever road the responder reached the step: each repair that this step gives, the
  start for exit 1 or a stop, each start behind a repair, the start of a retry and the `Log` start of exit 3 are
  among them. Make that one repair or that one start under the lock and release the lock behind it. Where a
  hold stands at that read, or the lock is not taken, start
  nothing and repair nothing, whatever the exit status reads: a repair that this step made earlier stays as it
  was made, and no start follows it. Where the lock is not taken, find its holder by the listing of
  [step R1's Action](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore), record the
  listing and escalate to `{escalation_owner}` with it. A hold that stands shows that this unit starts nothing. It can be a
  takeover's: the `<run>` word of its `hold` line then opens with `to:<host>:` and names the host the zone
  was going to. It does not show that the zone's reconciler runs there, since the takeover writes the line
  ahead of that host's first start, and a takeover that was cut leaves it standing as a completed one
  does. No step of this runbook ends that hold, and
  [the reconciler guide](../../agents/reconciler.md#deployment) gives it no `end` line. For each hold that stands in a
  file that was read, record its lines and the unit's `systemctl is-enabled kestrike-reconciler` and
  `systemctl is-active kestrike-reconciler` words, and escalate to `{escalation_owner}`, who reads whether
  the host of a takeover's line runs the zone's reconciler, and for any other line reaches the restore's
  run through the contact of that step. A unit that reads `enabled` or runs under the hold is named in that escalation and
  changed by nothing here, as that step's Retry or reconcile states: under a takeover's hold a second loop
  can be running on the zone. Where the file stands as a hold because it cannot be read, also record
  that step R1's disposition of the unit is
  unknown, and never that none was recorded, with the unit's exit status and what was
  read, and escalate to `{escalation_owner}`. Ahead of
  each start that a responder issues in this step, with the locked read for that start still required, read whether
  another reconciler of `{zone_name}` runs. One reconciler runs in a zone at a time
  ([RB-activation](RB-activation.md) step 2), and nothing that is built refuses a second one: the state
  directory's lock refuses a second run on the same directory alone. Read the deployment's record of the
  zone's reconciler units, which names each unit by its host and its unit name, and for each unit it names
  other than this one, a second unit of this host among them, read that unit on its host by the name the
  record gives: `systemctl show -p LoadState -p ActiveState <unit>` prints `LoadState=loaded` and
  `ActiveState=inactive` or `ActiveState=failed` for a unit that does not run. Where another reconciler of
  the zone runs, by an `ActiveState` of `active`, `activating`, `reloading` or `deactivating`, start nothing:
  this unit stays as it is, and which of the two serves the zone is `{escalation_owner}`'s to rule, with the
  record and each unit's state. Where the read shows no answer, because the deployment's record cannot be
  read or does not name this unit among the zone's, because a host it names cannot be reached, because a unit
  reads another `LoadState` than `loaded`, as a unit its host does not know does, or because a unit reads an
  `ActiveState` outside those six, start nothing and escalate to
  `{escalation_owner}` with what was read: a read with no answer shows no absence of a second reconciler. A
  restart that the service manager makes by itself takes no such read, and this step issues none. Two
  reconcilers that run in one zone show today in what they seal and in no alarm: each seals one status a tick
  under the `writer` of its configuration and the boot nonce of its start, so under two writer numbers they
  show as two writer hosts that each seal the zone's part at every tick, and under one writer number as two
  boots of that writer whose sequences advance in turn. Under one writer number the two share one series,
  which hides a silenced one: `status-absent` does not fire while the other still seals. Ahead of the branches
  by exit status, read which file the next start runs: hold the SHA-256 of the file at
  the path that `systemctl show -p ExecStart kestrike-reconciler` prints as `path=`, which `sha256sum` prints
  for it, against the zone's latest running-file record
  ([RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)).
  Where the zone holds none, record the file's digest and that no record stands, and go on by exit status.
  Where the two differ, record both digests with the run's line: the reading names the file of the next
  start, the ended run's file stays unread, and a line that no run of the recorded file
  printed can be another file's own refusal, as of an input that stands in the state directory.
  `{escalation_owner}` rules whether the file that was kept ahead of that install goes back
  ([the reconciler guide](../../agents/reconciler.md#deployment)), and this step installs no executable. For every
  unit not under the hold, by exit status:
  - The read. One command prints the unit's state, the exit of its ended run and that run's identity, in
    one reply:
    `systemctl show -p LoadState -p ActiveState -p SubState -p InvocationID -p ExecMainCode -p ExecMainStatus -p Job kestrike-reconciler`.
    Record the reply whole, with its time: the branch and the run are both taken from it.
    `systemctl status` and the program's lines in the journal give a branch its cause and select
    no branch: a second command can meet a later run (the unit restarts by itself after 75 s). Take the
    first row that fits the reply:

    | Row | The reply | What it shows | Act |
    | --- | --- | --- | --- |
    | 1 | No reply, or a reply that does not print all seven names. A name with nothing behind its `=`, as `Job=`, is printed. | The read failed. | Start and repair nothing. Escalate to `{escalation_owner}` with what the command printed. |
    | 2 | A `LoadState` other than `loaded` | The service manager holds no unit that it can start: `not-found` shows that none is installed on this host, and every other word, as `masked` or `bad-setting`, a unit file that it refuses. | Start nothing. For `not-found`, confirm the host is `{reconciler_host}`; the unit is installed and enabled as [the reconciler guide](../../agents/reconciler.md#deployment) states before this procedure applies. Escalate to `{escalation_owner}` with the reply. |
    | 3 | `ActiveState=active` | The unit runs. | Issue no start. A unit that prints no line, a unit whose loop refuses the directory file and a unit that the `moved-unserved` row sent here take their branches below, and the last one's branch is subject to [the watermark rules](#watermark-rules). A run that ended ahead of the active one takes the branch of its ending by the journal read, with no start. |
    | 4 | A `Job` that is not empty, or an `ActiveState` other than `inactive`, `failed` and `activating` with the `SubState` `auto-restart` | The service manager has queued a job for the unit, as the start of a restart it scheduled, or the unit is between two states. | Issue no start. Take the wait below. |
    | 5 | An `InvocationID` with no value | The service manager kept nothing of the last run: a stopped unit that no loaded unit refers to reads so. The reply classes the unit, and its enablement does not. | The journal read below gives the ending, and rows 6 to 8 give the branch by it. |
    | 6 | `ExecMainCode=1` with an `ExecMainStatus` of 2, 3, 4 or 126 | The run ended by an exit that the unit does not restart (`RestartPreventExitStatus=2 3 4 126`). | Issue no start on this reply, whatever an earlier reply read. Take that exit's branch. |
    | 7 | `ExecMainCode=1` with an `ExecMainStatus` of 0 or 1 | The run ended by exit 1, or by exit 0: a stop, or a SIGTERM or SIGINT that the program caught. | The branch for 1, or a stop. |
    | 8 | `ExecMainCode=1` with another `ExecMainStatus`, or an `ExecMainCode` of 2 or 3 | The run ended by another exit status, or by a signal, whose number `ExecMainStatus` then holds. | The branch for any other exit status or a death by a signal. |
    | 9 | Every other reply, as an `ExecMainCode` of 0 | The service manager holds no ended run. | Start and repair nothing. Escalate to `{escalation_owner}` with the reply. |

    The journal read, for rows 3 and 5, and ahead of each start:
    `journalctl _PID=1 UNIT=kestrike-reconciler.service -n 20 --no-pager -o short-iso-precise; echo "journal=$?"`.
    It prints the service manager's own records of the unit, the last 20, each with its time to the
    microsecond, and no line of the program. The read counts only where it prints `journal=0` and a `Started`
    line with an ending of this list behind it: a reply with `-- No entries --`, with a `Hint:` line or with
    another number behind `journal=` is no read. The run it reads opens at the last `Started` line, or for
    row 3 at the one ahead of it, since the last opens the active run. Record that `Started` line whole,
    as the run's identity, and the run's ending, by the first item that fits the records up to the next
    `Started` line:
    - `Main process exited, code=exited, status=<n>/<NAME>`: exit `<n>`, by rows 6 to 8.
    - `Main process exited, code=killed` or `code=dumped`: a death by a signal, row 8.
    - `Stopping` and then `Deactivated successfully.`: a stop, row 7.
    - `Deactivated successfully.` with no `Stopping` line ahead of it: the run ended at exit 0 behind a SIGTERM
      or SIGINT that the program caught, which is row 7's end, or a signal that the service manager counts as a
      clean end (SIGHUP, SIGINT, SIGTERM or SIGPIPE) ended it. The journal holds no line of either at its
      default level and tells neither from the other. Take row 8 and record which of the two it was as unread.
    - Anything else, and a read that does not count: the exit is unread. Start and repair nothing, and
      escalate to `{escalation_owner}` with what the command printed.

    A `Dependency failed` or `Failed to start` record behind the ending shows a start that the service manager
    did not count as made: start nothing and escalate to `{escalation_owner}` with the records.

    The wait, for row 4. Make the read again every 15 s. Where the reply still fits row 4 at 300 s behind
    the first reply that did (the unit's `TimeoutStopSec`; a job that waits in the queue has no time limit
    of its own), start and repair nothing, record the first and the last reply with the reply of
    `systemctl list-jobs`, and escalate to `{escalation_owner}`.

    The unit's own restart, for rows 6 to 8. A reply of those rows that reads `activating` with
    `auto-restart` shows a unit that waits for its own restart (`RestartSec`, 75 s) behind the run that the
    reply holds. It gets no start: `sudo systemctl start` then waits for the scheduled restart, and its own
    exit shows of the run that then starts only whether the service manager counted its start as made. This step's Timeout runs from the read that prints
    `active` under another `InvocationID`. Where no read prints that 75 s and two tick periods behind this
    reply, make the read once more: a reply that still reads `auto-restart` under the same `InvocationID`
    is escalated to `{escalation_owner}` with both replies, and every other reply goes by the table.

    The start rule, for every start of this step. While a return of R1 that an exit refused is outstanding, a later
    exit does not clear that exit: start only where the branches of both permit it. If R1 recorded a boot setting
    withheld on refusal, include that run
    in the table check while its return for this unit on this host is outstanding. For that return, keep the setting
    deferred through the hold, table, other-reconciler and branch checks. If the saved setting is unknown, do not
    enable or start; record this and escalate to `{escalation_owner}`. A saved `disabled` stays disabled. Restore a
    saved `enabled` only for a start this Action permits, under the unit's lock, by R1's enable, sync and read-back of
    `enabled`. Then make the unit read below, with its required journal read, directly ahead of the start under that
    lock. If enable, sync or read-back fails, do not start. If enable was made but the start is refused or not shown
    made, use R1's disable, sync and read-back of `disabled` under the lock; this does not establish that the unit
    stopped. Record the saved setting, the result of each act and read, and the start, refusal or unconfirmed start.
    Escalate a failed setting change, sync or read-back to `{escalation_owner}`. Where a branch calls for a start,
    make the read again directly ahead of it, under the lock that the Action takes for a start. Start the unit
    (`sudo systemctl start kestrike-reconciler`) only where that reply reads `inactive` or `failed` with an
    empty `Job` and holds the `InvocationID`, the `ExecMainCode` and the `ExecMainStatus` of the recorded
    reply that selected the branch. A start behind a repair of row 6 takes the same read and goes only
    to the run whose line the repair answers. Where the `InvocationID` has no value, start only where the journal
    read, made again, also prints the recorded `Started` line as its last one. Every other reply gets no
    start: record it in place of the earlier one and take the table from its first row. A start is tried
    behind at most two such reads: where the second reply gets no start either, issue none in this step
    and escalate to `{escalation_owner}` with each reply. Issue no start either where the journal read
    shows the unit's last two runs in a row, by the rule below, and the Deviation counts both, or where
    this step's evidence holds a stop by the Deviation and no later start by `{escalation_owner}`: the
    Deviation stopped that unit, and its next start is `{escalation_owner}`'s. Ahead of a start, where
    step 1's Action allows a read of the last `status.json`, record its shard rows whose `moved` is an
    object, which the start clears. Where the start command exits above 0, or has not returned at
    300 s, no run is shown: start nothing further, record what it printed with the journal read, and
    escalate to `{escalation_owner}`. Behind an exit 2, 4 or 126 that such a reply
    first shows, step 1's rule on `status.json` and `{state_dir}` holds from that reply on.

    Other writers of the watermark, where a branch asks that the file is the one the service last wrote. From
    ahead of that check until the new run has printed its line `opened, TableId <id>` or its first status line,
    no other job may write the file, under any of its names, or put another file in its place. Have the owner of
    each such
    job hold it; this step stops none. A removed name leaves an open descriptor usable, and no link count, no
    checksum and no listing by `lsof` shows that a writer is gone. Where such a job is not held, remove no name,
    start nothing and escalate to `{escalation_owner}`.

    A known write of the watermark, for every start and restart of this step. Where another writer is known to
    have cut, lengthened, replaced or copied over `{state_dir}/watermark`, or written to it by another of its
    names, start and restart nothing until step
    W1 has settled it, whatever the exit status or the journal's line reads: an older whole copy can load with
    no line. A unit that reads `active` is left running, at this step's Rollback as well, by the Deviation of
    [step W1 of RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file). A stopped unit
    follows that step. On `auto-restart`, send no stop: the delay can end before the service manager acts on
    the unit name, and the run that it then starts can already hold marks of volume records, which stand in
    memory alone. Tell `{escalation_owner}`, the party that settles the file and the party that deploys that
    the scheduled start is unbarred. Use the wait of the unit's own restart and the unit and journal reads
    above, and issue no stop, start or restart over the known write, in the Deviation and the Rollback as well.
    List every run that could have loaded the changed file through the present reply. Begin with the run
    spanning the write even if its `Started` precedes the write. Exclude that run from the list of possible
    loads only if its `opened, TableId` or first status line is shown to precede the write. List every later
    `Started`, with its ending if it ended. Give both parties the records, including any run visible only in
    the unit reply; mark a gap or doubtful ordering as unknown. Leave an active run running. The bar and the
    disable below have checks of their own. Send a stopped unit to step W1 only on `inactive` or `failed` with
    an empty `Job` and with the history matched without a gap through its last ending, also where a stop was
    already sent. On a failed read, a gap, a doubtful match or a wait that ran out, leave the unit as found,
    say which runs are named and which loads stay unknown, and escalate to `{escalation_owner}` with the
    replies. A
    repair of another cause does not end this. Where a branch
    asked that the file is the one the service last wrote, that check is owed again ahead of each retry, until a
    run has printed `opened, TableId` or its first status line over the checked file. An ordinary stop does
    not dispense with [the watermark rules](#watermark-rules).

    An earlier withdrawal or watermark refusal, for every start of this step and ahead of each removal of a name
    of the watermark. A boot can hide an exit 3 or 4 behind a later exit. In Bash read
    `journalctl -u kestrike-reconciler --no-pager -o short-iso-precise | grep -E 'Started|opened, TableId|ClientWithdrawn|status did not publish|the watermark did not record|status=3/|status=4/|kestrike-reconciler: state directory '; echo "read=${PIPESTATUS[*]}"`.
    Follow `{escalation_owner}`'s ruling in `{evidence_store}` for the act and evidence it covers. For the rest:
    require `read=0 0`. For a used directory require an actual opening and continuous history checked with this
    filter back to recorded first use or to history covered by the recorded ruling. Save each passed history
    reply whole. Join replies at the same unambiguously identified journal entry. Match each withdrawal to its
    `Started`. For the current exit 3 record its alarm and passing checks before the act its branch permits. For
    each earlier withdrawal require that record and its checked start's opening or first status. For each
    earlier exit 4 or `state directory` line, match the same run's `Started`, `state directory <path>: <cause>`
    and `code=exited, status=4/NOPERMISSION` in that order. Where the row below for exit 4 with that cause gives
    no start, as for `invalid data` on a changed length, require in `{evidence_store}` the completed W1 record
    for that run and file with proof of every raise, or `{escalation_owner}`'s ruling on that refusal permitting
    the intended act. If the cause is unclear, a required record is missing, a check fails or a match is
    doubtful, remove nothing, start nothing and escalate with the reply to `{escalation_owner}`.

    The live restart, for a unit left active over a known write. Under the unit's lock, with no R1 hold,
    account for a bar left by an earlier try, or bar the restart where the name is absent. The unit's lock
    does not reserve the drop-in. Read
    `stat -- /run/systemd/system/kestrike-reconciler.service.d/zz-watermark-hold.conf`. To identify a file
    there as this step's own bar, require its recorded install and reload over this write on this boot and the
    deploying party's record in `{evidence_store}` of exclusion of every other write, replacement and removal
    of the name or its directory from before the first file read. Require that exclusion without a break
    through eventual removal, reload and read-back. A new promise covers no earlier gap. Require
    `cat -- /run/systemd/system/kestrike-reconciler.service.d/zz-watermark-hold.conf` to print the two lines
    `[Service]` and `Restart=no` alone. For this verified bar keep the `Restart` word recorded before its
    install and go directly to the effective-policy read: skip the absence test, the pre-install check of the
    original invocation, the install and the reload. Where the name is absent and that exclusion stands, make
    the bar's read, which has to print `active`, the recorded `InvocationID`, an empty `Job` and an empty
    `RestartForceExitStatus=`. Record its `Restart` word, then run
    `printf '%s\n' '[Service]' 'Restart=no' | sudo install -D -m 0644 /dev/stdin /run/systemd/system/kestrike-reconciler.service.d/zz-watermark-hold.conf`
    and `sudo systemctl daemon-reload`, each to exit 0; neither restarts the unit. Over a foreign file, an
    unread name or a break in the reservation lay, take over and remove nothing. In each case make the bar's
    read, which is the effective-policy read:
    `systemctl show kestrike-reconciler -p Restart -p ActiveState -p MainPID -p InvocationID -p Job -p RestartForceExitStatus`.
    Report the effective policy at the sample only. Require `Restart=no`, an empty `RestartForceExitStatus=`
    and an empty `Job`, with `active` and a `MainPID` above 0 or `inactive` or `failed` and `MainPID=0`, to
    report a policy against automatic restart at that reading. It neither cancels a scheduled start nor proves
    protection between readings or until boot. Another policy source can change without changing the reserved
    name, and the runtime file does not survive boot. For any other reply report the values actually read and
    protection unproved. Give both parties the reply and its time. Whatever the
    bar's read gave, make the service manager's journal read from the recorded `Started` line through the
    unit's reply. Tell both parties of each later run that can have loaded the changed file, also of one that
    has ended. For a later run that ended, match its `Started` to its ending. For the run still active, match
    its `Started` to the current invocation and record both the `InvocationID` and the `MainPID` from that
    reply; do not require an ending for that run. Keep the last matched `Started` with the reply for the boot
    record and any later removal. Report a later run shown only by the unit reply, mark the gap unknown and
    use no unmatched run to clear removal.
    Leave an active run running and a stopped unit stopped, and send no stop, start or restart. If the policy
    read prints `activating`, make the unit read with its `SubState` and `Job` and use its wait. Report an
    automatic retry pending only at a reply that shows `auto-restart` for the matched run. Otherwise report
    the cause of activation as unproved. Do not backdate the later sample. A reload does not cancel a restart
    already scheduled. Send no stop. Only when [the watermark rules](#watermark-rules) permit removal and the
    settling party's record in `{evidence_store}` settles this file for this run and removal, ahead of any
    enable, start or restart,
    take the lock and make the bar's read and the service manager's journal read. Require `Restart=no`,
    `RestartForceExitStatus=` with nothing behind it and an empty `Job`, and either the last matched run active
    with its `MainPID`, or `inactive` or `failed` with `MainPID=0` and that run's `Started` line with its
    ending, whether it ended ahead of the reload or behind it. The journal has to reach the `Started` line that
    the settling party's word covers and to account for the time up to this read. On a gap, a mismatch or a
    later start that the word does not cover, remove nothing, send the replies to both parties and make these
    checks again once the word covers them. Where this step did not lay
    the file on this boot, where the party that deploys cannot show that its exclusion has stood without a
    break since before that install and keep it through the removal, the reload and the read-back, or where
    `cat` of the file prints anything but those two lines, remove nothing and tell both parties that the bar
    may stand. Otherwise run
    `sudo rm -f -- /run/systemd/system/kestrike-reconciler.service.d/zz-watermark-hold.conf` and the reload,
    each to exit 0, and make the read again: `Restart` as recorded ahead of the install, `always` on the shipped
    unit, and all else unchanged. Where one of these fails,
    start nothing and tell both parties that the bar may stand.

    For a unit that this step keeps from a start over its watermark, or leaves active over a known write: for
    boot protection, make the hold across a boot of
    [step W1 of RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file), where its commands
    stand, with the checks of this paragraph. Save the unit reply and the matched `Started` with the hold's
    record, or say which was unread. Use
    [R1's start-path reads](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) to report
    other paths at that sample. For `enabled`, under the unit's lock with no R1 hold and the recorded run and
    state read again, require just the shipped wants link and no `Also=` in
    `systemctl cat kestrike-reconciler`, then the hold's disable to exit 0 naming just that link `Removed`, then
    the hold's sync. For a unit that read `disabled` at first, make the same sync under the same lock and the
    same reads. For either word require behind them that the hold's second read prints `disabled` (nonzero), that
    those start-path reads show no other unit that starts it, and that the unit read, with an empty `Job`, and
    the `Started` line are the recorded ones still. Where one of these fails, the escalation names the unit's
    boot protection as
    unproved, with the readings. This stops no running unit. Report `disabled`
    only as the word read; it does not exclude a manual start. Name unproved boot protection as such. Give the
    readings and any earlier disable record to the party that settles the file and the party that deploys.
    Neither a disable nor this report clears an enable, start or restart.

    The restart of a running unit, which the branch of the `moved-unserved` row alone gives, goes by a read of
    its own. Make the read again directly ahead of it, under the same lock and behind the reads that stand ahead
    of a start. Make the restart as a stop and then a start by the start rule above, under
    [the watermark rules](#watermark-rules), only where that reply fits row 3 with an empty `Job` and holds
    the
    `InvocationID` of the reply that selected the branch. Every other reply gets no restart: record it in place of
    the earlier one and take the table from its first row. The record of the rows whose `moved` is an object is
    made ahead of a restart as well. Where the restart command exits above 0, or has not returned at 600 s, the
    unit's `TimeoutStopSec` of 300 s and a start's 300 s, no run is shown, as behind a start command.

    A wave at work. Ahead of a start, and ahead of the restart of a running unit, read `gate` in the last `status.json` of the run that ended or is to end ([reading the reconciler status](README.md#reading-the-reconciler-status)), and where it is an object record it whole: its `state`, `reason`, `halt`, `unreleased`, `moves` and `release`. `null` shows no deploy phase at that document alone. Where no controller serves the zone, as on this tree's service, the start ends no wave. Where one does, ask the wave's owner, and make no restart of a running unit ahead of his answer: no answer is no consent. Ask him also where the unit restarted by itself: the new run's first document has then replaced the last one of the run that ended. An object shows the deploy gate of that run, which ends with the run ([What the code does](#what-the-code-does)): the new run's documents read `gate` `null` until a deploy controller opens its phase, and the gate of that phase holds no command that the earlier run had queued. Behind the start read `gate` in each document that counts, and take the wave up at [RB-wave](RB-wave.md) step 4 or step 5, by its state, at the page `wave-halted` or at the first document whose `gate` is an object. Where an object was recorded ahead of the start and the second document that counts behind it still reads `null`, escalate to `{escalation_owner}` with that object. With none recorded, as on this tree's service, `null` asks no act. This step sends the gate no command. Where the recorded `reason` reads `owner-not-serving` or `stale` beside `Held`, record as well each shard whose record names a restarted host `standby` and whose owner serves nothing, found as [RB-wave](RB-wave.md#step-5-a-halted-wave) step 5 finds the owner of a `withdrawal`: the hold ends with the run, and the wave's owner sends no `Start` of the release until each such owner serves.

    Two runs in a row, for the Deviation. Another `InvocationID`, or another last `Started` line, shows a
    later run and does not show the next one. Two runs that ended by exit 1, by another status outside 2
    to 4 and 126 or by a signal stand in a row only where the journal read prints the later run's `Started`
    line as the first one behind the earlier run's ending. Where the recorded reply holds an
    `InvocationID`, the journal read with `INVOCATION_ID=<InvocationID>` behind
    `UNIT=kestrike-reconciler.service` prints the records of that run alone, with its `Started` line where its start counted. A
    later run that stands in no row with the
    recorded one is a first run, by the row of its own reply.
  - 1, or a stop: where the ended run's line reads `store table ...: DescribeTable call failed` with
    `stage: Connect`, read the line's `step` with its `kind` ahead of any start and make the two reads of
    [RB-store-degraded step 1](RB-store-degraded.md#step-1-confirm-the-outage) on `{reconciler_host}`, a few
    times each and each under `timeout 10`: `time getent ahosts dynamodb.{region}.amazonaws.com` and the `openssl s_client` read of
    [the reconciler guide](../../agents/reconciler.md#name-service-and-network-path). Read the `step`, its
    `kind` and the two readings as that step's exit 1 branch does, and a `lookup` of another `kind` than
    `WouldBlock` or a cause of the TLS handshake by
    [its step H1](RB-store-degraded.md#step-h1-read-the-hosts-resolver-clock-and-peer). That branch reads
    first the host that the line names behind the word `at`: a host other than
    `dynamodb.{region}.amazonaws.com` shows a `region` of the unit's configuration that is another word
    than `{region}`, and goes to `{escalation_owner}` with the line. Where the line reads
    `lookup` with `WouldBlock`, escalate to `{escalation_owner}` with the line. Where they name the
    host's name service or its network path, escalate to `{escalation_network}` with the line and
    the readings and tell `{escalation_owner}`; a referral to step H1 keeps the escalation that step
    selects, `{escalation_owner}` for a host clock that reads wrong. In each of these cases issue no start
    and stop nothing while the fault is
    named: a start ends the same
    way while it stands, and the unit starts again by itself every 75 s and opens the table once the
    open's call answers. Change no resolver file and no trust store under this runbook. A line
    `store table ...: DescribeTable returned ...`, `store table ...: DescribeTable answered HTTP ...` or
    `store table ...: DescribeTable reply is unusable`, and a
    `DescribeTable call failed` line with `stage: Exchange`, is the line of a failed open of the store table:
    the branch of [RB-store-degraded step 1](RB-store-degraded.md#step-1-confirm-the-outage) for a unit that
    ended by exit 1 judges it and names its party. Issue no start for it, and this step's Deviation stops no
    such unit: the unit starts again by itself every 75 s and opens the table once the store answers the open.
    A `DescribeTable call failed` line with `stage: Credentials`: the read of the instance role's
    credentials failed ahead of any request to the store
    ([the reconciler guide](../../agents/reconciler.md#credential-read)); escalate to `{escalation_owner}` with
    the line and, for `kind: InvalidData`, with the time `date -u` prints on `{reconciler_host}` beside a
    reference clock's, issue no start and stop nothing. A unit that reads `inactive` has no restart of its own: once the
    line's party reports the cause ended, take the start rule above. In every other case the start goes by the start rule above.
  - 2: the journal's line names the failed check after the path of `{config}`, and its prefix names the file. A
    line with the usage text under it is a command-line error: the unit's `ExecStart` is not the shipped one.
    This step repairs no unit file; keep the unit stopped and escalate to `{escalation_owner}` with the line.
    Each repair below needs `{approver}`, who checks the change against the journal's error and the file as
    found. A `directory file: <path>: ...` or `status key file: <path>: ...` line holds the refused file's path
    behind its label, behind the path of `{config}`, also where the walk of the file's path failed behind the
    state directory's lock. A repair of either file acts only where that path
    equals the value of `directory` or `status_key` that `{config}` holds now and the path the repair names.
    Equal paths show that the names agree: the path rule and the second reading of the cases below stay in
    force. Where the paths differ, repair neither file, keep the unit stopped and
    escalate to `{escalation_owner}` and `{escalation_security}` with the line and both paths. A line of a
    build that prints no path, as `directory file: <error>`, names the file by its label alone: a repair then
    acts on the file that `{config}` names for that label, and only where `{config}` and that file are both
    shown unchanged since the start of the run that printed the line. The unit is stopped, so step 2's comparison
    has no `active` unit and no document to hold. Read, for `{config}` and for that file, both change times, the
    resolution of the path and the change of each directory above the one that holds the name, as that step
    does, and the start of the run
    from one reply of
    `systemctl show -p ActiveState -p InvocationID -p ExecMainStartTimestamp --timestamp=unix kestrike-reconciler`,
    which a failed unit keeps for its last run; `timeout 10 journalctl '_SYSTEMD_INVOCATION_ID=ID'; echo "journal=$?"`
    prints the line under that `InvocationID`, and where it prints `journal=124` the read is made once more under
    `timeout 60`, behind which a second `journal=124` is a reading that failed.
    Every change reads below the start's seconds less 1, as in that step, and no component is a
    symbolic link. These readings are of the shell's mounts, and the unit read both files in a mount namespace
    of its own, which hides `/home`, `/root` and `/run/user` and holds a `/tmp` and a `/var/tmp` of its own
    (`ProtectHome=yes` and `PrivateTmp=yes` in `kestrike-reconciler.service`). They count only where neither
    path passes one of those five directories, where one reply of
    `systemctl show -p RootDirectory -p RootImage -p MountImages -p ExtensionImages -p ExtensionDirectories -p BindPaths -p BindReadOnlyPaths -p TemporaryFileSystem -p InaccessiblePaths kestrike-reconciler`
    prints each of the nine with no value, so that the unit puts no other tree at a path, and where
    `{host_change_record}` rules out a mount made over a component, or taken off one, since the start. Record the file's
    device and inode with the readings (`sudo stat -c '%d:%i' -- <file>`) and read the pair again immediately
    ahead of the repair, which acts only on the same pair. Where a
    reading fails or shows anything else, or a step of the wall clock behind the start is not ruled out, the
    line is one whose paths differ. A `the path is not absolute` line holds no path and names a value
    of `{config}`, as step 2 states. The report that a line on a readable key file owes is owed for the path
    the line names, also where `{config}` names another file now.
    - `configuration file: ...`, `configuration field ...` or `zone configuration refused: ...`, a refused
      `{config}`: keep a copy of the file as found in a directory that is no parent directory of `{config}`,
      change only the field, owner or mode the error names, and
      start once `date -u +%s` on `{reconciler_host}` reads 2 or more above the changes of `{config}` and of each
      parent directory of its path (`sudo stat -c '%Z' --` on each), as
      [RB-census step 3](RB-census.md#step-3-raise-the-cap) does: an earlier start leaves step 2's comparison
      unmet until the unit's next start. Where the clock does not read so behind `sleep 10`, keep the unit
      stopped and escalate to `{escalation_owner}`. The copy put back undoes the repair, takes the same wait
      ahead of a start, and the service reads the file only
      at a start. A refused
      field takes its value from the last configuration the service admitted, as the deployment's record or
      the copy kept at an earlier repair holds it; with no such record the change has no target proof: keep
      the unit stopped and escalate to `{escalation_owner}`. A
      `configuration file: ...` line that names none of the three has no repair in this step: a `{config}` that
      is absent (`No such file or directory`), is no regular file (`not a regular file`) or is larger than the
      service reads (`larger than 65536 bytes`), a parse error that names a line and column and no field, apart
      from the one of a file cut short that is stated below, and a parse error that names a missing `format`. Keep the unit stopped and escalate to `{escalation_owner}`
      with the line. A file of another format takes no change of a field and has a repair of its own. Its
      line names M, the one format that the installed executable reads
      (`kestrike-reconciler --version`, run from the installed file, prints it on the line
      `family=configuration`): from this build on it reads `a format other than M`, with the file's number
      left out, or over a file of format 1
      `` format 1, expected 2, which states no `replacement` ``, and a line that an earlier build wrote reads
      `format N, expected M`, with the file's number N. The line says that `{config}` holds the file of another build
      than the installed one: an install or a return of the executable left the other build's file in place,
      or the file was changed under the unit that ran. A changed `format` alone leads to errors that each
      name one more field to add or take out, so the repair puts a whole file at `{config}`, by the order of
      an upgrade and of a way back in [the reconciler guide](../../agents/reconciler.md#deployment), which
      keeps a copy of each build's file. A way back that was under way when the unit stopped is held apart,
      and the deployment's record shows it, by the entry that the guide's order writes ahead of its second
      block: one that was cut behind its rename leaves the former build's
      file under the new executable, beside the copy of the new build's file that its first block kept. Where
      the line reads `format 1, expected 2` and a kept copy of format 2 is at hand, take a way back as under
      way unless the record shows that none was. It
      is finished by the guide's order, from the install of the kept executable, which this step does not
      make: keep the unit stopped and escalate to `{escalation_owner}` with the line and that record, and
      take neither act below, since each puts the zone back on the build that was being taken back. In
      every other case, where a kept copy whose `format` reads M is at hand, the newest such copy that
      equals the file at `{config}` in `state`, `region`, `table`, `zone`, `name`, `directory`,
      `status_key` and `writer` goes back: a copy of it at `{config}.kept`, the installed executable's
      `verdict --config {config}.kept` as `{reconciler_user}`, under the sudo rule that the Required access
      row names for that name, and a rename over `{config}` only where that run exits 0 or 5 and its first
      line prints as `name=<name>` the zone in which the instances of `{directory_file}` run. The run
      needs no document of step 2, since the unit is stopped, and gives leave for this rename alone; its
      standard error takes step 2's capture. Every other exit renames nothing, that of a `sudo` that
      started no run among them, and so does a first line that prints another zone: keep the unit stopped and
      escalate to `{escalation_owner}` with the exit status and that line. Each other field in which the copy differs from the file at `{config}`, `format` and
      `replacement` apart, is a change made since the copy was kept, as a `population_cap` that
      [RB-census step 3](RB-census.md#step-3-raise-the-cap) raised: `{approver}` rules for each whether
      the copy at `{config}.kept` takes it ahead of the `verdict`. Where none is at hand and the installed
      executable is the new one of an
      upgrade, the file at `{config}` is the former build's, and the upgrade's order is taken from its start:
      it keeps that file, writes the new build's file beside it and renames it over `{config}` behind the
      same `verdict`. The start behind either rename takes this branch's wait. Where neither file is at
      hand, a kept copy whose `format` reads M or a file of the former build from which that order writes
      one, keep the unit stopped and escalate to `{escalation_owner}` with
      the line. Where a kept copy whose `format` reads M is at hand, a syntax error of the whole file takes
      the same repair: a line that reads `EOF while parsing` behind `configuration file: `, which a start
      prints over a `{config}` that is empty or cut short of its end. Such a file states no field, so the copy is
      held in those eight fields to the last configuration the service admitted, as the deployment's
      record holds it; with no such record, keep the unit stopped and escalate to `{escalation_owner}`
      with the line. A `configuration file: ...` line whose text is the parser's is held apart: a line that names
      a line and a column, as a value of the wrong type, an unknown field, a missing or repeated field and a
      syntax error do. From this build on such a line quotes no value of the file that `--config` of the unit
      names: it states a data error by its kind and its place, as
      `a value of the wrong type at line L column C`, and names an unknown field by the name the file gives
      it, which is text of the file. A line that an earlier build wrote carries the parser's own message,
      which can quote a value, as `invalid type: string "...", expected u16`, and the journal can hold such
      lines; where that path names a file that holds a key, the value can be key material. So for a line that
      carries the words `invalid type`, `invalid value` or `unknown variant`, and for a line whose build is
      not known, read no more than its classification and the approver's check of a
      repair take, and copy no word of it: the record, the evidence and the escalation to
      `{escalation_owner}` carry the exit status, the opening words `configuration file:` and the fixed label
      `diagnostic withheld` in the line's place, and the line itself goes to `{escalation_security}` alone
      by a protected channel, or is withheld where none is at hand, as step 2 rules for a run of `verdict`.
      The unit's journal already holds the line, where each member of a group that reads the system journal
      on `{reconciler_host}` can read it (`systemd-journal`, or `adm` where the host grants it): no record,
      ticket or journal excerpt copies it, and `{escalation_security}` is told that the journal holds it.
      The fixed texts quote no file text and go as they stand: `No such file or directory`,
      `not a regular file`, `larger than 65536 bytes`, `a format other than 2`,
      `` format 1, expected 2, which states no `replacement` ``,
      the lines on the file's owner
      and write permission, the lines `... stands in the state directory ...` and
      `the path passes a symbolic link of procfs, which can name an object and no path`, a path that `init`
      and `run` refuse for each of the three files and that has no repair in this step. A
      `zone configuration refused: ...` line carries the name of the first check of the zone's values that
      failed (`ConfigRefusal`), which is not always a field of `{config}`, and behind the name the requirement
      of that check, with each field between backquotes and each fixed bound by its value, as
      ``zone configuration refused: TickFloor: `tick_us` must be at least 1000``; behind `Bounds(Zero(...))`
      and `Bounds(Overflow)` it holds the nested refusal, behind `owner`, and behind `Bounds(WindowTooShort)`
      the relation that the owners' `window` fails. `Zero(<field>)`, `FreshPeriods`,
      `LossTicks`, `TickFloor`, `ReportPeriod`, `EnrollStuck`, `CreateAttempts`, `HostHold`, `PopulationCap` and
      `PairCap` each name one field; `PairCap` is the owners' `registrant_max` below 3, and `TickFloor` is a `tick_us` below 1000, a
      period written in another unit than microseconds. Its repair writes the approved period in
      microseconds, which is 1000 where one millisecond is the approved period, since the check admits a
      `tick_us` of 1000, and never a value chosen only because it clears the bound. `ReportPeriod` is a
      `report_period_us` at or below 3000000, the three seconds for which a host's agent seals one status
      of an owner (`STALE_US`). Its repair writes the period at which the zone's hosts seal their reports, in
      microseconds; where the hosts seal every three seconds or faster, keep the unit stopped and escalate to
      `{escalation_owner}` with the line. The check of `ReportPeriod` stands ahead of the check of `Tick`, so a
      file whose period is at or below 3000000 reads `ReportPeriod` also where its `tick_us` is above the
      period, as in a file with no `tick_us`, which takes 10 s. `EnrollStuck` is an `enroll_stuck_us` at or
      below 63000000, the 63 seconds in which a standby's process shows itself again behind a restart. Its repair
      writes the approved time in microseconds; where the approved time is at or below that bound, keep the unit
      stopped and escalate to `{escalation_owner}` with the line. `Name` and `Directory`
      name the fields `name`
      and `directory`, whose change is no repair of this step. `Zero(PopulationCap)` names a field of
      `{config}` only where the file holds `population_cap`: with the field absent the cap is the directory
      file's shard count, so the line names a directory file that lists no shard, and no change of `{config}`
      repairs it. Every other name states a relation between two or more values, such as `Tick` (`tick_us`
      above `report_period_us`), `DetachSettle` (`detach_settle_us` at or below 120 s plus `tick_us`),
      `WindowSettle` (the owners' `window` times 1,226,000 at or above `detach_settle_us` times 774,000),
      `Bounds(WindowTooShort)` (the owners' `window` at or below the larger of `report_period` and
      `report_deadline`, plus `report_deadline` plus `clock_error`; a
      `window` that an earlier executable admitted can read so; a line that an earlier build wrote names the
      two as `WindowSettle { ... }` and `Bounds(WindowTooShort { ... })`, with numbers of the refused
      configuration between the braces),
      `Calls`, `Backoff`, `Silence`, `SilentPeriods`, `AttachStuck`, `Dwell(...)`,
      `Overflow` and every other `Bounds(...)`. The line states the relation, or the nested
      refusal, and neither it nor this host
      says which
      of the values is the wrong one. A line of that kind, and a `Zero(PopulationCap)` beside a `{config}` with
      no `population_cap`, have no repair in this step: keep the unit stopped and escalate to
      `{escalation_owner}` with the line. A change of the file's owner or mode follows the path rule of the
      status key file's case below; a path that fails the rule, a command that fails or a second reading that
      shows another file has no repair: keep the unit stopped and escalate to `{escalation_owner}` and
      `{escalation_security}` with the path's reading. A repair that
      would change `state`, `region`, `table`, `zone`, `name`, `directory`, `status_key` or `writer` is no repair
      of this step. The first five point the service at another store, zone or state directory, and `directory`
      and `status_key` at another directory file or key file. `writer` is the number under which a verifier
      looks up the status key and keeps its replay state
      ([the reconciler guide](../../agents/reconciler.md#status-output)). On this host `{config}` states it,
      the first line of each run in the journal prints it as `writer=<n>` behind `zone=<zone>` and
      `name=<name>`, and each
      `status.sealed` carries it in clear. Each reconciler that runs at one time holds a number of its own, the
      reconcilers of the other zones on the same store table among them. Keep the unit stopped and escalate to
      `{escalation_owner}`. A line
      `configuration field "directory": its file stands in the state directory ...`, the same line for
      `"status_key"`, or `configuration file: it stands in the state directory ...` comes from `init` or `run`
      behind the state directory's lock and carries no path of `{config}` ahead of it. The line reads so
      wherever the input's path, as the kernel resolves it, looks a name up in `{state_dir}`, at the load or
      behind the lock: for a file that stands in `{state_dir}` or in a directory below it, and for a file
      outside it whose path reaches it through a symbolic link that stands in `{state_dir}`. It reads so too
      for an input that is the file at a name the service writes there, or the file that a symbolic link at
      such a name, as `status.json`, leads to. Its words are
      "stands in the state directory" for each of them, so the line does not show which of them holds. For
      each of them no change of `directory`, `status_key` or `state` is a repair of this step, no file or
      link of `{state_dir}` is moved or removed here, and no name of `{state_dir}` is read, as step 1's
      Action has it. Keep the unit stopped and escalate to `{escalation_owner}` with the line. The check
      compares the load's walks first: where the load's walk of an input passed `{state_dir}`, the line is
      one of these three, also where a walk behind the lock fails. In every other case a walk of an
      input's path that fails behind the lock, as where the directory file was removed between the load and
      the lock, prints its error in the load's words behind the path of `{config}`, as
      `kestrike-reconciler: {config}: directory file: <path>: No such file or directory (os error 2)`, and goes by
      the branch of the file its prefix names: the three lines above alone stand with no path of `{config}`
      ahead of them. A `{config}` that another user owns
      (`it belongs to a user other than root and this process's user`) or that its group or others may write
      (`its group or others may write it`) has no repair in this step either: another writer can have set any
      of those fields, and a change of the file's owner or mode would start the service on them. Read its owner,
      group and mode (`sudo stat -L -c '%U %G %a %F %s' -- {config}`, which follows a final link as the
      loader does and shows the file at the path at this read, which can be another than the one refused), keep the unit stopped and escalate to
      `{escalation_owner}` and `{escalation_security}` with that reading.
    - `directory file: ...`, a refused directory file. The file holds the report key and the planned-request
      key of every listed host, and the service takes it only from a regular file that `{reconciler_user}` owns
      and that grants its group and others no permission. Behind its check's name a `refused: ...` line states
      the condition the check refuses, and a key value or a shape error states what the loader expected:
      - ``refused: TooMany: the file lists more than 4096 hosts, more than 8192 keys in `report_keys` and `request_keys` together, or more than 4096 shards``
      - ``refused: RolesMax: `host_roles_max` is 0 or above 128``
      - `refused: DuplicateHost(Host(N)): host N is listed more than once`
      - `refused: DuplicateInstance(Host(N)): host N names the instance of a lower-numbered host`
      - `refused: DuplicateShard(Shard(N)): shard N is listed more than once`
      - ``refused: Layout(Shard(N), ...): the layout of shard N has fewer than 3 slots, a `slot_units` other than its `entries` require, or `units` below the floor of its slots``,
        with the refused value in the place of `...`, as `TooFewSlots { slots: 2 }`
      - `refused: MissingKey(Host(N)): host N lacks a report key or a request key`
      - `refused: DuplicateKey(Host(N)): host N has two report keys or two request keys`
      - ``refused: SharedKey(Host(N)): a key of host N holds the value of an earlier entry of `report_keys` or `request_keys` ``
      - ``refused: UnlistedKey(Host(N)): a key names host N, which `hosts` does not list``
      - ``refused: TooManyDisks: the file lists more than 4096 disks``
      - ``refused: UnlistedDisk(Host(N)): a disk names host N, which `hosts` does not list``
      - ``refused: ForeignDisk(Host(N)): a disk names host N, which `hosts` lists in another zone than the directory's``
      - ``refused: SharedDisk(Host(N)): a disk of host N has the reach `shared`, and `disks` takes `instance` or `attached` ``
      - ``refused: EmptyDisk(Host(N)): a disk of host N has 0 `units` ``
      - ``refused: DuplicateDisk(Host(N)): a disk of host N names the volume of an earlier entry of `disks` ``
      - ``the volume of a disk of host N: expected `vol-` and 1 to 17 lowercase hexadecimal digits``
      - `` `disks` in a file of format 2: raise `format` to 3 once every loop of the zone runs a build that reads format 3 ``
      - `the report key of host N: expected 64 lowercase hexadecimal digits`, and the same behind
        `the request key of host N`
      - `an unknown field at line L column C`, `an unknown variant at line L column C`,
        `a value of the wrong type at line L column C` and `a value its field does not take at line L column C`,
        the last for every other value a field refuses, such as a number outside its range

      `ForeignShard(Shard(N))` and `ForeignKey(Host(N))` carry a tail as well, and no file reaches either: the
      loader gives each shard the file's zone and builds report and request keys alone. Each case goes by the
      check's name, which stands ahead of the tail. By the error:
      - An error of the content that names what to change and lies outside the key lists: a named field other
        than `format`, `report_keys`, `request_keys` and the fields of their entries, the number or the instance
        of a host in `hosts`, a shard, or a `refused: ...` that carries a host or a shard, or `RolesMax` (the
        field `host_roles_max`), and is none of the five of the key case below and no error of `disks`, whose
        case follows this one. Repair it under
        [the directory-file edit rules](README.md#editing-the-directory-file): hold `{directory_lock}`, change
        only what the error names, raise `version` by one, write the new file, and check and install it as
        those rules state; the previous content at a higher version undoes it. The rules' target proof needs a running
        tick, which a unit stopped on exit 2 does not give, so the approver's check stands in its place. The
        rules' `check` exits 2 there with `uncompared`, since the configured file fails its check: the rules'
        part 4 then prints `exit 2 candidate lines 1` and keeps the line in `$refusal`, a file of the
        operator's own, where it is read. That line,
        naming `{directory_file}` and the journal's error, opens the repair, and `check` and `install` then run
        with `--uncompared`, as [the rules state](README.md#editing-the-directory-file). Then
        start. Under that word both commands
        hold the candidate to the hosts of the file as found, where its values read: every host stays listed,
        every host but the one that the error names keeps its row and its keys, and `version` lies above the
        file's. A refusal there names the host, and a change that belongs to another host than the error names
        has no repair in this step: keep the unit stopped and escalate to `{escalation_owner}`.
      - An error of `disks` or of one of its entries, `host 0` where that entry is one of them included, takes the
        same repair by the same rules, and the change is a removal alone: take out each entry that the line's
        condition fits, and for `DuplicateDisk(..)` each entry of that volume, since no field of the file shows
        which host holds the disk. Under the line for a file of format 2, take the whole list out and leave
        `format` as it is: format 3 waits until every loop of the zone runs a build that reads it
        ([the zone's local disks](../../agents/reconciler.md#the-zones-local-disks)).
        No build that the service runs actuates, and there a removal changes no shard. A zone loop that actuates takes
        the disk of a shard's next generation from the list, and there the removal of one entry can give that disk up
        for good while its shard does not name it active yet. Where the list still holds the shard's own lost disk, the
        loop retires the record of the disk it created and takes another listed one, and no later entry brings a
        retired disk back. An empty list gives nothing up by itself: the shard waits until the list holds its disks
        again. So ahead of the removal read these, and keep what they print:
        - the list with no key of the file,
          `sudo -u {reconciler_user} jq -c '(.disks // [])[]' -- {directory_file}`;
        - `kestrike-record 'volume#<volume id>'` for each volume that leaves
          ([reading a store record](README.md#reading-a-store-record));
        - for the shard that its `shard:` line names, `kestrike-record 'shard#<shard>'` and
          `kestrike-record 'replacement#<shard>'`.

        A volume record short of `retired`, beside a shard record whose `active:` line names another volume, is the
        disk of a replacement under way or a displaced one, and the receipt's `phase:` line names a created disk.
        Where a volume that leaves is of that kind, or one of these reads fails, take the whole list out in place of
        the single entries. One later edit then lists every entry again, with what the line named corrected, since a
        version that holds the lost disk and not the created one gives the created one up. Until the correction is
        known the list stays empty: escalate to `{escalation_owner}` with the line and what the reads printed. A disk
        in service, whose shard names it active, loses nothing by the removal. A lost disk that leaves the list ahead
        of its record's retirement leaves that record short of retired. No act follows from a record left short of
        retired: the later edit lists that entry again, also where its disk is gone, and the loop then retires it. A
        disk that its host still has goes back into the list behind a reading of the disk there.
      - A key error has no repair in this step. It is every error of `report_keys`, of `request_keys` or of
        one of their entries: `the report key of host N` or `the request key of host N` (a key that is not 64
        lowercase hexadecimal digits); a parse error that names `report_keys` or `request_keys`; a missing or
        repeated `key`; a missing or repeated `host` whose line lies in one of the two lists; `host 0` where
        the entry with host 0 is an entry of those lists; and `refused: MissingKey(..)`, `ForeignKey(..)`,
        `DuplicateKey(..)`, `SharedKey(..)` or `UnlistedKey(..)`. Each asks for a key's value, for the host a
        key belongs to or for a choice between keys, the approver's check reads no key, and the service takes
        any key of the right form. A new key value enters the directory file only with `{key_custodian}`'s key
        as its target proof, and no step gives one to a stopped unit.
        [Step F2](#step-f2-correct-the-directory-key) writes a listed host's report key alone, behind step F1's
        finding of a refused report tag, which a stopped unit does not give. No step replaces a listed host's
        planned-request key: `TBD - BLOCKS EXECUTION`.
        [RB-host-replacement](RB-host-replacement.md#step-3-add-the-replacement-host) writes both keys of a new
        host. Keep the unit stopped and escalate to `{escalation_security}` and `{key_custodian}` with the
        line: the escalation ends this procedure.
      - `a key file must belong to this process's user and grant no group or other permission`, or
        `Permission denied`: read the file's owner, group, mode, type and size, which shows no content
        (`sudo stat -c '%U %G %a %F %s' -- {directory_file}`). Where `{reconciler_user}` or root owns the file,
        neither its group nor others may write it, the owner and mode explain the error, and the path passes
        the path rule of the status key file's case below, the same rules
        write it again with `version` raised by one and no other change, owned by `{reconciler_user}` at mode
        0600; then start. A path that fails the rule, a command that fails or a second reading that shows
        another file has no repair: keep the unit stopped and escalate to `{escalation_security}` and
        `{key_custodian}` with the path's reading. A file that its group or others could read was open to them,
        and a file that the unit refused by the first of these two lines may have been, whatever the reading
        shows now: the case of a readable key file, the last under exit 2, applies to both.
      - A file that another user owns (`it belongs to a user other than root and this process's user`) or that
        its group or others may write (`its group or others may write it`) has no repair in this step. Its keys
        can be another writer's, a rewrite at mode 0600 would carry them to the service, and the approver's
        check of the change reads no key. Keep the unit stopped and escalate to `{escalation_security}` and
        `{key_custodian}` with the owner, group and mode as found. The case of a readable key file, the last
        under exit 2, applies to a file that the unit refused by either line, whatever the reading shows now.
      - `zone N, the configuration's zone is M` has no repair in this step. The file is another zone's, or
        `{config}` names another zone's file. A `zone` changed in the file would run this zone's service over
        the other zone's shards and keys with every check passed, and a change of `{config}`'s `zone` or
        `directory` is no repair of this step. Change neither value, keep the unit stopped and escalate to
        `{escalation_owner}` with the error.
      - Every other reading has no repair in this step: a file that is absent (`No such file or directory`), is
        no regular file (`not a regular file`) or is larger than the service reads
        (`larger than 4194304 bytes`), a file of another format (`format N, expected 2 or 3`, or a parse error
        that names a missing `format`), a parse error that names a line and column and no field (a JSON syntax
        error, a value of the wrong type, an unknown variant or an unknown field), `refused: TooMany` and
        `refused: TooManyDisks`, which judge a whole list (more hosts, keys, shards or disks than a directory may
        hold) and name no entry, and an error that the owner and mode do not explain. The line
        `format 3, expected 2` is an earlier build's over a file of format 3: the installed executable is behind
        the file ([RB-rollback](RB-rollback.md#what-the-code-does)). A file of format 1 holds
        report keys alone: a changed number leaves its planned-request keys missing, and the key case above
        gives every new key to `{key_custodian}`. Keep the unit stopped and escalate to `{escalation_owner}`.
    - `status key file: ...`: the file that `status_key` of `{config}` names failed its read or its content check
      (`fn status_key` in `crates/kestrike-reconciler/src/config.rs`). The service takes the reconciler key
      only from a regular file that `{reconciler_user}` owns, that grants its group and others no permission, and
      that holds 64 lowercase hexadecimal digits and at most one newline after them
      ([the reconciler guide](../../agents/reconciler.md#status-key-file)). Never print, copy or edit the file's
      content, and put no part of it into `{evidence_store}`. In the commands below `<status key file>` stands
      for that path, the value of `status_key` read from `{config}`. Read the file's owner, group, mode, type
      and size, which shows no content:
      `sudo stat -c '%U %G %a %F %s' -- <status key file>`.
      This step repairs the owner and the mode alone, and only where the file passes the service's rule for an
      input it trusts: a regular file of 64 or 65 bytes that `{reconciler_user}` or root owns and that neither
      its group nor others may write. Its error reads
      `a key file must belong to this process's user and grant no group or other permission` or
      `Permission denied`. The repair names the path again, as root, so the path has a rule of its own. Read
      every component of it, `sudo namei -l -- <status key file>` (on a host with no `namei`, the `stat` above
      for each directory in turn), and go on only where every directory on the path belongs to root or
      `{reconciler_user}`, neither its group nor others may write it, and the last component is the regular
      file read above and no symbolic link. An account that can write one of those directories can put another
      file or a link under the name between two commands, a `chown` as root follows a link, and the service's
      next start opens whatever the name then holds. Change the owner without following a link,
      `sudo chown -h {reconciler_user} -- <status key file>`, and the mode as the service's user, who can
      change only a file of its own: `sudo -u {reconciler_user} chmod 0600 -- <status key file>`. Read the file
      again with the `stat` above: it shows the same regular file of the same size, owned by
      `{reconciler_user}` at mode 600. Then start. The owner as found undoes the repair; a mode that granted
      the group or others a permission is never put back. A path that fails the rule, a command that fails and
      a second reading that shows another file have no repair: keep the unit stopped and escalate to
      `{escalation_security}`. A file that its group or others could read was open to them, and a file that
      the unit refused by one of the three lines on a key file's owner and permissions may have been, whatever
      the reading shows now: the case of a
      readable key file, the last under exit 2, applies to both. Every other reading has no repair in this
      step. A file
      that another user owns
      (`it belongs to a user other than root and this process's user`), or that its group or others may write
      (`its group or others may write it`), can hold another key than the reconciler's, and a change of its
      owner or mode would hand that key to the service. A file that is absent (`No such file or directory`), is
      no regular file (`not a regular file`), holds another size (`larger than 65 bytes`) or fails the digits
      (`expected 64 lowercase hexadecimal digits`) holds no key the service takes, and no operator act supplies
      one. An error that the owner and mode do not explain has no repair either. Keep the unit stopped and
      escalate to `{escalation_security}` and `{key_custodian}`. `the path is not absolute` names the value of
      `status_key` itself: it is the `{config}` case above.
    - A readable key file: a directory file or a status key file that its group or others could read was open
      to them, on a stopped unit and on a running one. A key file that the unit refused by one of the three
      lines on its owner and permissions,
      `a key file must belong to this process's user and grant no group or other permission`,
      `it belongs to a user other than root and this process's user` or `its group or others may write it`,
      may have been open to them as well, whatever owner and mode the reading shows now: the unit read the
      owner and mode at the read its line reports, the line keeps neither, and a mode narrowed since shows
      nothing of who could read the file then. This case's report is owed for such a file as for one found
      readable, as step 2 owes it for a run's line. The repair above closes the file and not the exposure:
      a copy taken before stays good until the keys are replaced where they are checked. Report the file to
      `{escalation_security}` and `{key_custodian}` with the owner
      and mode as found, whether or not the start succeeds, and ask `{key_custodian}` to replace the keys: the
      report key and the planned-request key of every listed host for the directory file, the reconciler key
      for the status key file. That replacement is `TBD - BLOCKS EXECUTION`: no step of these runbooks replaces
      a key at the hosts or at the verifier of the status. On this tree the start goes ahead before it. The
      service only reads and takes no host report, so nothing here checks a report; a status sealed under the
      reconciler key and a request sealed under a planned-request key are checked outside the service, and a
      stopped unit ends no use of a copy. For a service that takes host reports or actuates, the start after
      such a finding reads `TBD - BLOCKS EXECUTION` with the rest of this step's effect. A start that succeeds
      does not end the report: the exposure stands until `{key_custodian}` confirms the replacement.
  - A running unit whose loop refuses the directory file (step 1): the same repair of the directory file, with
    `{approver}` and under the same rules, and the unit left running. A file that another user owns or that its
    group or others may write has no repair here either, and neither has a change of `zone` in a file of
    another zone: leave the unit running and escalate as that case says. For a key error the one repair here is
    the restore of the last admitted content named below, its keys included; this step writes no new key value
    (the key case above).
    The rules' target proof cannot hold here: a refused or unread document reads no `admitted`, which that proof
    asks, and the last admitted status can be older than the bad file. In its place `{approver}` checks the change
    against the document's `directory_read` and the last content the loop admitted, which is the previous file where
    an edit broke it (the rules' words: restore the previous content at a version above both the admitted version
    and the refused version, by their repair with `--prior` and the kept copy). `check` and `install` take that
    copy only where the unit's document, written inside three tick periods, reads `refused` for the file as it
    stands and states the copy's SHA-256 as `directory_held`; a copy that they refuse with two digests is not
    the content that the loop holds, and the copy to name is the one of the first digest. The refusal counts only as those
    rules hold it, read afresh under the lock: with `{directory_lock}` held, take their reading, whose baseline is
    the first document that carries the `InvocationID` of the `active` reply as its `run.invocation`, and whose
    deadline is three tick periods behind the read of that baseline. Read `run.directory` of the baseline and of each
    later document of the running unit first: it is the path that the unit rereads. Where it reads another path than
    `{directory_file}`, or `null`, wait for no further document and repair nothing: release `{directory_lock}`,
    leave the unit running and escalate to `{escalation_owner}` and `{escalation_security}` with the document and
    both paths. Where it reads `{directory_file}`, act on the `directory_read` of a document whose `tick` reads two
    or more above the baseline, and on nothing else. `admitted`: repair nothing and release `{directory_lock}`.
    `refused` whose `check` reads `Owner`, `Writable` or `Zone`: no restore, since the file takes no repair here, so
    change nothing, release `{directory_lock}`, leave the unit running and escalate as the case above of that check
    says. Every other `refused`: the approved restore. `unread`: no restore and no rewrite on a running unit,
    whatever its `kind` reads, so change nothing, release `{directory_lock}` and escalate to `{escalation_owner}`. The
    journal's line of that `tick` is evidence of the cause: it decides nothing, and the repair waits for none. With
    no such document at the deadline, repair nothing, release `{directory_lock}`, leave the unit running
    and escalate to `{escalation_owner}` with the baseline and the last document. The lock is held through the
    restore and until it ends as the rules' edit does.
    With no copy of an admitted content the repair has no
    target proof: release `{directory_lock}`, leave the unit running and escalate to `{escalation_owner}`. The
    loop rereads the file at its next tick; the next document reads the new `directory_version`, and
    `complete.instances`, `complete.volumes` and `complete.store` read true again where no listing or store
    read fails. `complete.reports` stays false while the admitted directory lists a host in the zone: the report
    source answers `Unreachable` for every host
    on this tree ([the reconciler guide](../../agents/reconciler.md#status-output)), so a false
    `complete.reports` does not show that the repair failed.
  - A running unit that prints no line (step 1): the silence by itself shows no stall. The run prints a tick's
    status line behind that tick's publish, a tick makes its calls in series, and no deadline bounds a whole
    tick ([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)): a tick of many shards
    under slow reads prints no status line for its whole length while each read answers. This branch reads
    `status.json` by step 1's rule, on what the journal proves of the file. Where the journal of the running
    invocation holds a status line, the run has published, and each publish puts a file that the run created
    under the name: `observed_at_us` and `tick` below are then that run's own, also where the journal fell
    silent behind the line. Where that journal holds no status line, as ahead of a long first tick's publish
    and under a stream that refused from the unit's start, which read alike, nothing proves whose file stands
    under the name: make neither read of `status.json`, read the age of the journal's last line alone, wait
    the interval below once, or, where it is longer, the time that the reconciler guide gives for the zone's
    tick, from the unit's `Started` line, with step 1's reply of `systemctl show` at each end, and make the match of
    [reading the reconciler status](README.md#reading-the-reconciler-status) once more. A status line then is
    the proof, and step 1's Action reads the unit from there. No line then, behind two replies that read
    `active` under one `InvocationID`: record the cause as unknown, leave the unit running and escalate to
    `{escalation_owner}` with both replies, what both matches printed, that age, `tick_us` and the
    interval. Read two ages at one
    moment on `{reconciler_host}`, in one
    command line. `journalctl -u kestrike-reconciler -n 1 -o short-unix` prints the time of the journal's last
    line, which the journal stamps on the host's wall clock, in seconds since the Unix epoch;
    `observed_at_us` of `status.json` is the time the reconciler wrote on that wall clock at the start of its
    last published tick, in microseconds since that epoch; and `date -u +%s` reads the clock now. `tick_us`
    is the tick period the run loaded at its start. Read it from `{config}` (10 s where the file names none)
    only where step 2's comparison shows `{config}` unchanged since the unit's start; where it does not, the
    running period is unread and no interval of this branch counts: leave the unit running and escalate to
    `{escalation_owner}` with both ages and that comparison's readings. Both ages are readings of one
    wall clock, so a step of it moves both alike. The ages give the length of the silence and no cause. Read
    progress by publications across an interval taken from `tick_us`: two tick periods or, where the journal
    holds an overrun line behind the unit's last `Started` line, the `<d>` of the last such line and one tick
    period. A run whose ticks fit their period, or take no longer than that `<d>`, publishes a document inside
    the interval. At each end of the interval take step 1's reply of `systemctl show` and the `tick` of
    `status.json`. The wait is that one interval, taken once: the second reading ends this branch by one of the
    three outcomes below, and the branch waits for no further interval and no later document. Both replies read `active` under one `InvocationID` and the second `tick` is the higher:
    the run published, so its loop works. [A late status](#a-late-status) reads its lines; where the journal
    holds no status line of the later tick, that line did not reach the journal: a run drops each line that its
    stream refuses and publishes on, as behind a stop of the journal service, which ends a unit's stream until
    the unit's next start ([the reconciler guide](../../agents/reconciler.md#tick-timing)). Behind a stream's end
    every later line of the run is dropped the same way, a failed read's line among them, so the journal's
    silence shows no sound source. Escalate to `{escalation_owner}` with the readings and the time of the
    journal's last line of the unit; a restart of the unit gives the next run a new stream, and this branch
    gives none. Leave the unit
    running. Both replies read `active` under one `InvocationID` and the `tick` is unchanged: the readings show
    no publication and no cause. A tick that still runs its reads, a loop that stands inside one read, publish
    or print, and a stream that nothing drains
    ([the reconciler guide](../../agents/reconciler.md#tick-timing)) read alike from outside the process, and
    the unit file sets no watchdog, so nothing ends the run. Record the cause as unknown, and never as a stall.
    This step neither stops nor starts such a unit: escalate to
    `{escalation_owner}` with both ages, `tick_us`, the interval, both replies, both readings of `tick`, the
    journal's last lines and the unit's `MainPID`. A reply that reads another state than `active`, or two
    replies that print different `InvocationID`s: the unit stopped or restarted inside the interval, and no
    reading of this branch counts. Classify the unit anew by step 1's Action.
  - A running unit that the `moved-unserved` row of [RB-route-standby-capacity](RB-route-standby-capacity.md)
    sent here: record from `status.json` the shard, its owner and the row's `moved`. Only behind a read of
    `part.owners_ended` at 0, as [What the code does](#what-the-code-does) states that read and its exception for
    this tree's service, behind the answer that the paragraph on a wave at work asks, and behind the locked read of
    the holds, as ahead of every start, and the read of a running unit's restart above: where
    [the watermark rules](#watermark-rules) permit, stop the unit, and then start it by the start rule above. The new
    loop holds no count of a shard's
    owner changes, no mark and no reading of that row, for the named shard and for every other shard of the
    zone, so a shard that read `MoveBound` can change its owner up to twice more. The restart stops no owner
    process and ends no attach.
  - 3: read the alarm in the last line `ClientWithdrawn: the store client's alarm reads ...` of the stopped run
    (`journalctl -u kestrike-reconciler -n 50`); the line decides the stopped run's withdrawal. For a document that
    step 1 permits reading, record a disagreement, its label, invocation, `tick` and `observed_at_us` with the line's
    time. The times do not identify the invocation. Take a later-timed disagreement to `{escalation_store}`; without
    the stopped run's withdrawal line, record the exit's alarm as unread, with the file label and its invocation if
    the document was read. Do not select a repair or start from the file: start, stop and repair nothing, escalate the
    unread alarm and any label kept from a firing to `{escalation_store}`, and end this branch. `Regression`,
    `Checkpoint` or `Namespace`: do not start. First read the line
    `store table "<table>" at <endpoint>: opened, TableId <id>, state <path>` of the stopped run and of each run that the
    journal holds ahead of it, with each run's line of the times in force
    (`journalctl -u kestrike-reconciler --no-pager | grep -E 'times in force|opened, TableId'`), and record
    them. A run prints the line once, directly behind its line of the times in force, and it is the one read
    of the table that run opened ([the reconciler guide](../../agents/reconciler.md#configuration-file)); a
    line of the times in force with no such line behind it is the run of a build that prints none, and its
    table is unread. A line with no `state` behind its `<id>` is an earlier build's.
    Where one of those lines names another `<path>` than the others, the `state` word of `{config}` changed
    between two runs, and the run under it held `{store_table}` to the marks of another service or of an
    earlier time. A withdrawal of that run alone shows no store that went back. Keep the unit stopped, open no
    step of the store restore on it, and escalate to `{escalation_owner}` with the lines and the `state` word of
    `{config}`.
    Where one of those lines names another `<table>` or `<endpoint>` than the others, the `table` or the
    `region` word of `{config}` changed between two runs, and the run under the other words read another
    table: it raised the watermark to each record of that table that passed the watermark's checks, also where
    it withdrew at a later record ([the reconciler guide](../../agents/reconciler.md#state-directory)). A
    `Regression` of a run over `{store_table}` behind it is then what those marks produce where a record of
    `{store_table}` stands below one of them, and alone it shows no store that went back.
    Keep the unit stopped, open no step of the store restore on that reading alone, and escalate to
    `{escalation_owner}` with the lines and the `table` and `region` words of `{config}`: the watermark is the
    service's own, raised by a run over another table, and neither this runbook nor step W1 of
    [RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file), which restores a lost file
    or one the service did not last write, holds an act for it. Where the lines name one `<table>` and
    `<endpoint>` under two `<id>`s, the table was made again or restored between those runs.
    Where they name one `<table>`, one `<id>` and one `<path>`, read the last `status.json` of the stopped run.
    A shard row whose `error` reads `Regression(Value(Shard(...)))` can stand for a record of a later format
    than that run's build reads, at the version that the watermark holds, as behind a way back of the
    executable. Read that shard's record with the decoder of `main`'s head ([reading a store
    record](README.md#reading-a-store-record)), hold its `ver:` to the version that
    `sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler marks {state_dir}/watermark` prints for the
    shard, and hold its `format:` line to the `reads=` range of the line `family=ShardRecord` that the stopped
    run's own file prints for `--version`. A format above that range is a whole record, and no store went back:
    keep the unit stopped and the `watermark` as it stands, open no step of the store restore, and escalate to
    `{escalation_owner}` with both lines. The way out is an executable whose range holds the format, installed
    by the status reader entry of [RB-activation step
    11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares) over the same
    state directory.
    In every other case of one table and one `<id>`, under two `<id>`s, and where the journal holds no such line, follow
    [RB-store-degraded](RB-store-degraded.md#store-restore).
    `Log`: first read the line `the watermark did not record: <error>` among the same lines. A run prints it
    once, for the watermark write whose failure withdrew its client, and `<error>` is that write's own error,
    which ends with the operating system's words where a system call failed.
    `No space left on device (os error 28)`: the file system under `{state_dir}` is full; read
    `df -h {state_dir}` and `df -i {state_dir}`, since a file system out of inodes gives the same error, and
    the disk needs no repair. Free space outside `{state_dir}`, and move or remove no entry of it. The line does
    not show whether the write found no room or the sync behind it failed, and freeing space does not show which
    marks reached the disk. So start nothing, also where the conditions below hold, and escalate to
    `{escalation_owner}` with the line and both readings. Apply the exit 4 space branch's incident match to
    `journalctl -k -n 100`: report only lines matching the failure's boot, time and device. On a failed,
    inaccessible or empty read, or no match, report kernel evidence unavailable for this incident and why.
    Send the escalation either way; the start waits for a ruling in `{evidence_store}`.
    `Read-only file system (os error 30)`: the kernel made
    that file system read-only; read `findmnt -n -o OPTIONS -T {state_dir}` for `ro` and
    `journalctl -k -n 100` for the errors of its device. `Input/output error (os error 5)`: the disk failed a
    write or a sync; read the same lines of the kernel. A repaired disk does not show which marks reached it, so
    for a failed write or sync this holds over the start below: start nothing and escalate to
    `{escalation_owner}` with those lines. `Too many open files (os error 24)`: a raise that
    writes the watermark whole met the unit's descriptor limit
    ([the reconciler guide](../../agents/reconciler.md#deployment)); read
    `systemctl show -p LimitNOFILESoft -p LimitNOFILE kestrike-reconciler`, of which `LimitNOFILESoft` is the
    limit that an open of the service meets, repair no disk, and escalate to `{escalation_owner}`
    with the line and the reply. `the watermark file has more than one hard link` and
    `the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)`: the branch below for exit 4 with the same
    text applies. `entity not found`: the name `watermark` holds another file than the one the service wrote, or
    the file that the service wrote has no name left, which is a replaced or a lost file. An error that opens with
    `invalid data`, alone or with a colon and more words
    behind it: the file `watermark` has another length than the service gave it, so another writer cut it or
    lengthened it, and it can lack marks that the client raised. Treat it as a replaced file, whatever its link
    count reads and though the three conditions of a start below hold. Where the mount read below prints a line,
    the mount branch that it names applies instead. `No such file or directory (os error 2)`: the name `watermark`
    may be gone. Where the error names a read ahead of these words, as
    `the metadata read of the opened log found no entry:` or `fstat of watermark behind its open:`, that read
    failed. Neither form shows by itself that the file is lost or that it stands: establish that by the reads below
    before any act. Record the line whole with what each read printed.
    `the record's name links another file than the one written`: a raise that wrote the watermark whole read,
    behind its rename, another file under the name `watermark` than the one it wrote, which is a replaced file.
    Issue no start behind this line, whatever the reads below print: the branch below for exit 4 with any other
    cause gives the act behind a cause that opens with `the record's name links another file`, and that act
    applies here. A cause that opens with `the record's name links another file than the one read, or none` or
    with `the record's name links no entry behind the write's publication` ends a start alone, by exit 4
    behind the path of the state directory, and the same branch gives its act. Another
    error, or no such line, as a build that prints none leaves it: the cause is not named, and the disk under
    `{state_dir}` is one cause among those above. The line names the first failed step of one write and rules
    out no second cause, so the reads that follow stand in every case. Read whether a mount covers the entry
    (`findmnt -n -o SOURCE,TARGET,FSTYPE {state_dir}/watermark`). A printed line: a raise refused a path that
    names another file than the one the service holds, a link count read by that path is the covering file's, and
    the branch below for exit 4 with
    `the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)` applies,
    with no start. No line: this does not show that no mount covered the entry, since `findmnt` reads the mount
    table of the shell that runs it, the unit has a mount namespace of its own (`ProtectSystem=strict` and
    `PrivateTmp=yes` in `kestrike-reconciler.service`), and a cover can be gone by the time an operator looks.
    Read the watermark's link count, `sudo stat -c %h {state_dir}/watermark`. The count names no cause: the line's
    error does. Behind `the watermark file has more than one hard link` the branch below for exit 4 with that text
    applies at every count. Behind another error, or no such line, what this branch says of it holds. Where that
    allows a start and the count is above 1, take the exit 4 hard-link branch before starting, since a start
    refuses a file with a second name. With no line `the watermark did not record: <error>`, read the unit's
    descriptor limit ahead of any repair of the disk, by the command above. The shipped unit sets no
    `LimitNOFILE=`, so the reply is the service manager's default or a site's own setting. A raise that replaces
    `watermark` whole opens its staging file and its directory on top of the descriptors the run holds. Where one
    of those opens meets the limit, the raise fails and the client withdraws under `Log`
    ([the reconciler guide](../../agents/reconciler.md#deployment) counts the descriptors a run takes). A limit
    that those counts reach: the disk is not shown at fault, and this step changes no unit file and no limit.
    Keep the unit stopped and escalate to `{escalation_owner}` with the reply and the journal's line. A limit
    above those counts, or a line that names another error: repair what the line named, and
    the disk under `{state_dir}` where it named an error of the disk or no line stands;
    under rule B of [the watermark rules](#watermark-rules) start once only when the original table is
    unchanged,
    `{state_dir}/watermark` is the file the service last wrote (no restore, snapshot or rename touched it since the
    service started), and you have established, from `{host_change_record}`, that no mount was made over the
    entry or taken off it since the service started: the record covers the whole time from the service's start
    to this reading, and no entry of that time names a mount made over, or taken off, `{state_dir}/watermark`,
    `{state_dir}` or a directory above it, each by its resolved path where a component is a symbolic link.
    A readable file does not show this. Where the third condition stays open, as on a host whose site keeps
    no such record: keep the
    unit stopped, also across a boot by the hold of
    [step W1 of RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file) with this step's
    checks, and escalate to `{escalation_owner}` with the journal's line and the reading. A file shown lost or
    replaced: keep the unit stopped and follow
    [RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file), under that step's Precondition.
    A cause you cannot confirm, over a file shown to be the one the service last wrote: that step's restore does
    not apply. Start nothing and restore nothing, keep the unit stopped, also across a boot by the hold of that
    step with this step's checks, and escalate to `{escalation_owner}` with the journal's line and the readings.
    Where the file is shown neither way, do the same, the hold included, and say so in the escalation.
  - 4 with `the watermark file has more than one hard link`: `{state_dir}/watermark` has a second name, as `ln`,
    `cp -l` or `rsync --link-dest` gives a file. The service writes the watermark in place, which would change the
    bytes under that name too, so it refuses the file
    ([the reconciler guide](../../agents/reconciler.md#state-directory)). Apply
    [the watermark rules](#watermark-rules) on entry to any exit-4 branch. An exit 3 with `Log` arrives here
    too
    where its line reads `the watermark did not record: the watermark file has more than one hard link`, and ahead
    of a start that the `Log` branch allows over a file with a link count above 1. The start of an exit 3 that
    arrives here keeps rule B and that branch's three conditions: the original table
    is unchanged, no restore, snapshot or rename touched the file since the service started, and
    `{host_change_record}` shows, by that branch's reading, that no mount was made over the entry or taken off it since the service started.
    Before removing a name or starting after either exit, with the other writers of the file held as above,
    establish that `{state_dir}/watermark` still holds the
    bytes the service last wrote. A backup copied over any of its names in place is a restore. Where the check
    does not show the file unchanged, keep the unit stopped and follow
    [step W1 of RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file). Leave the watermark
    entry in place; restore nothing here and run no `init`. An in-place raise checks links before length. At count
    1 a valid older watermark can load without warning even at a different length: the load checks the file against
    its own header. A start that refuses the load exits 4: read that run as this step reads an ended run, and
    follow the exit 4 branch for its line. Read the count
    (`sudo stat -c %h {state_dir}/watermark`) and the file's mount point
    (`findmnt -n -o TARGET -T {state_dir}`),
    and list the file's names: `sudo find <mount point> -xdev -samefile {state_dir}/watermark`. Remove no name
    until the whole listing has passed. For each listed name read
    `sudo stat -L -c '%d:%i' -- <directory of the name> {state_dir}`. The listing passes only where all of this
    holds: `find` and each `stat` exit 0; the names are as many as the count; no two names agree in both the
    first line and the last part of the name; exactly one name has equal lines and final part `watermark`; and
    all others are known spares, needed by no reader or writer, outside other services' state directories. Keep
    that equal-lines `watermark` entry. Where the listing does not pass, remove nothing, keep the unit stopped
    and escalate to `{escalation_owner}` with the count and the listing. A name that nothing reads,
    such as a backup: with `{approver}`, who checks the name against the listing, remove it. Behind that check and
    directly ahead of the removal, read the entry at the name itself once more:
    `sudo stat -c '%d:%i' -- {state_dir}/watermark <name>`, which follows no link at the name itself, has to exit 0
    and print one pair twice. Only then run `sudo rm -- <name>`. Where the entry cannot be read or its pair
    differs, remove nothing, list the names again and start this check anew, with `{approver}`. This is a last read
    and no lock on the name: a rename between it and the removal goes unseen. For a wanted backup at count 1, choose
    a vacant name in a directory reserved for this
    copy through verification. Require `sudo cp -npT -- {state_dir}/watermark <name>` to exit 0. A skipped
    destination can also give 0. Require `sudo stat -c '%F %h %d:%i' -- {state_dir}/watermark <name>` to show
    two singly linked regular files with distinct device:inode pairs. Then require
    `sudo cmp -- {state_dir}/watermark <name>` and `sudo sync -- <name> <directory of the name>` to exit 0.
    Leave a failed destination untouched. For a collision
    choose a fresh name. At count 1, start only with the file shown unchanged and, after an exit 3, the three
    conditions above met too.
    After exit 3, keep the unit stopped if any of the three fails. Escalate that reading to
    `{escalation_owner}`. A name inside another service's state
    directory, a name whose use you cannot establish, a listing that shows fewer or more names than the count, or
    a count that stays above 1: keep the unit stopped and escalate to `{escalation_owner}` with the count and the listing.
  - 4 with `the file watermark stands on another mount (mount ID <m>) than its directory (mount ID <n>)`: a
    mount covers the entry `{state_dir}/watermark`, as a bind mount of another file at that name does. The
    line's two numbers are the mount IDs of the file and of its directory, in that order, as the service read
    them in the unit's own mount namespace: `/proc/self/mountinfo` names a mount by the first field of its
    line, and in a shell's table the same numbers can name other mounts, so send the numbers with the
    journal's line and look them up in no shell. A line that names a kept staging
    entry and holds that text as its cause arrives here as well, ahead of any move of the staging entry. The
    service refused the mounted
    file ahead of every read, write and sync of it
    ([the reconciler guide](../../agents/reconciler.md#state-directory)), so the mounted file and the entry
    beneath the mount stand as they stood. The line does not show which of the two holds every raise: an earlier
    build wrote a mounted file in place. Restore nothing and run no `init`. This step holds no unmount: read the
    mount (`findmnt -n -o SOURCE,TARGET,FSTYPE {state_dir}/watermark`), which reads the mount table of the shell
    that runs it and can print no line; keep the unit stopped whatever it prints, also across a boot by the hold
    of [step W1 of RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file) with this step's
    checks, and escalate to `{escalation_owner}` with the journal's line and that reading.
  - 4 with `the kernel reports no mount ID for the file watermark or for its directory`: the service compares the
    watermark's mount with its directory's and needs a kernel that reports a mount ID, Linux 5.8 or later. Keep
    the unit stopped and escalate to `{escalation_owner}` with the kernel release (`uname -r`).
  - 4 with `the mount of the file watermark or of its directory could not be read`, or with that text for the
    file `watermark.tmp`: the service did not hold the watermark, or its staged file, to its directory's mount,
    since a read of a mount ID or the comparison of the opened file with the entry it pinned failed; the line
    ends with that failure.
    A line that names a kept staging entry and holds that text as its cause arrives here as well, ahead of any
    move of the staging entry. The line shows neither a cover nor its absence. Restore nothing and run no `init`;
    keep the unit stopped and escalate to `{escalation_owner}` with the journal's line.
  - 4 with `the mount of the file /proc/thread-self/fd/<n>/. or of its directory could not be read`: the open
    of `{state_dir}` itself was refused, ahead of the directory's lock, of the staging sweep and of every read of
    an entry. The service opened the directory, then opened the path of that descriptor in its own thread's
    descriptor table, `/proc/thread-self/fd/<n>/.`, and compared the two. The line ends with
    `the path reached another directory than the held one` where the path led elsewhere, as under a mount over
    `/proc/thread-self/fd` in the unit's mount namespace, and with the failure's own error where the path's open
    or the comparison failed. The line opens with `state directory <path>:`, the configured directory, and
    `<n>` is a descriptor number of the service's process: look it up in no shell. The line shows no fault of
    `{state_dir}` or of an entry in it. A line of this form that ends with `Too many open files (os error 24)`
    is this branch's and takes no start: read the unit's descriptor limit by the `Log` branch's command and
    add the reply to the escalation. Restore nothing and run no `init`; keep the unit stopped and escalate to
    `{escalation_owner}` with the journal's line.
  - 4 with
    `the file watermark.tmp stands on another mount (mount ID <m>) than its directory (mount ID <n>)` or
    `the kernel reports no mount ID for the file watermark.tmp or for its directory` as the cause of a kept
    staging entry: the open's sweep holds each staging entry it pins to the state directory's mount ahead of
    every read of the entry's bytes, and it did not show this one to stand there, as where a mount covers
    `{state_dir}/watermark.tmp`. The two numbers are read as in the branch above for the file `watermark`. The
    sweep read no byte and removed no entry at that name. Make no move of the
    entry, restore nothing and run no `init`; keep the unit stopped and escalate to `{escalation_owner}` with
    the journal's line and the kernel release (`uname -r`).
  - 4 with a kept staging entry's line that ends
    ``keep the `watermark` and each kept staging entry in place and restore nothing: the read of the `watermark` failed and told no format version: <error>``:
    the open kept a staging entry and could not read the `watermark` beside it, which shows neither damage
    nor another build's file. Move, remove and restore nothing and run no `init`; keep the unit stopped and
    escalate to `{escalation_owner}` with the journal's line.
  - 4 with `Input/output error (os error 5)` alone behind the path: a read or a write in the state directory
    failed, the open's read of the `watermark` among them, and the line names no file and shows no damage.
    Move, remove and restore nothing and run
    no `init`; keep the unit stopped and escalate to `{escalation_owner}` with the journal's line.
  - 4 with a line that names a format version of the `watermark`, as
    ``the file `watermark`: format version <found>, this build reads versions 2 and 3; run the binary that wrote it; the file stands as it was written``
    does with no kept staging entry and as
    ``the file `watermark` states format version <found>, this build reads versions 2 and 3`` does behind one:
    the file's header states a version that this build does not read, which shows nothing of the rest of the
    file. Keep the `watermark` and each kept staging entry in place, restore no copy over it, run no `init`
    and keep the unit stopped. The build that wrote the file reads it or names its damage
    ([the reconciler guide](../../agents/reconciler.md#state-directory)); this step installs no build, so
    escalate to `{escalation_owner}` with the journal's line.
  - 4 with `kept the staging entry "<name>" in <directory>: <cause>;` and no branch above for the line: the
    kept entry enters this branch, and the words of the line's act do not. This build's line prints, behind
    the cause, an act that opens
    `with the service stopped, move no kept staging entry` and ends `see RB-control-plane step 3`. The line of
    an earlier build, as a kept executable that went back prints it, can end with another act for the same
    state, one that says to move the entry among them: the act is this branch's and not the line's, and it
    moves nothing. The open's
    sweep found an entry
    at the watermark's staging name, or under another spelling of it, that it could not show to be the
    service's own whole or empty leftover, and left that entry and the `watermark` as they stood
    ([the reconciler guide](../../agents/reconciler.md#commands)). A kept line with a branch of its own above
    goes by that branch: one whose cause names a mount, one whose act opens `with the service stopped, keep the`
    and one that names a format version of the `watermark`, and each moves
    nothing. A kept line whose cause ends with `Too many open files (os error 24)` is this branch's, and no
    start follows it: a start needs the descriptors that the line says are gone. Keep the unit
    stopped: it reads `failed` behind exit 4, and the unit file restarts no run that ends so. Each start
    of the unit ends at exit 4 with this line while the entry stands, and this branch is the act for
    it. Move nothing:
    the item on a kept staging entry in [RB-bind-volume](RB-bind-volume.md) step 3's Deviation moves an entry
    with `kestrike-bind --move-kept`, which takes a directory that holds a `bind.lock`, and this directory
    holds none. Escalate to `{escalation_owner}` with the journal's line. This branch permits one read of the entry,
    ahead of the escalation: `sudo stat -c '%n %F %U %a %h %s %y' -- {state_dir}/watermark {state_dir}/<name>`,
    with the line's `<name>` as one shell word. It opens neither file and follows no link. Send its output with the
    line, and open, copy and decode neither file.
    Put no file in the place of `watermark` and none under a staging name.
    A line `removed the staging entry "<name>" in <directory>: <proof>` of the same run reports an entry the
    sweep removed and asks no act.
  - 4 with `the displaced name "watermark.displaced" holds an entry, and this write changed nothing`: the
    reload of a start, behind the table's open, found an entry at `watermark.displaced` that it could not
    show to be a watermark of `{reconciler_user}` at mode 0600 with one name whose every mark the
    `watermark` meets, and left that entry and the `watermark` as they stood
    ([the reconciler guide](../../agents/reconciler.md#commands)). The line is the record writer's own: its
    `record` is the `watermark`, and its `owner` is the process that writes it, here the reconciler. The
    entry can hold marks ahead of the `watermark`'s, as a watermark that was put at `watermark` while a
    start ran does. Keep the unit stopped: it reads `failed` behind exit
    4, and each start of the unit ends at exit 4 with this line while the entry stands. This branch's act
    holds over the act the line gives and over the guide's two acts for an operator. Move nothing and
    restore nothing: a start behind a move of the entry runs over the marks of the `watermark` with no
    line, also where the entry's marks stand ahead of them. Read both entries,
    `sudo stat -c '%n %F %U %a %h %s %y' -- {state_dir}/watermark {state_dir}/watermark.displaced` and
    `sudo sha256sum -- {state_dir}/watermark {state_dir}/watermark.displaced`, then the marks of each file,
    `sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler marks {state_dir}/watermark` and
    `sudo -u {reconciler_user} /usr/local/bin/kestrike-reconciler marks {state_dir}/watermark.displaced`,
    and record what each command prints with its exit status. `marks` writes nothing: it prints
    `format <version>, marks: <count>` and one line for each mark of the file, and it ends at exit 2 with
    one line `file <path>: <cause>` for a file it does not read whole, whose marks are then unread
    ([the reconciler guide](../../agents/reconciler.md#commands) states the lines and the comparison). A build
    with no `marks` command ends at exit 2 with the usage text, and the marks are unread there too. A
    line of the entry whose key the `watermark` prints with a lower version, with a lower `(g, E)` or fence
    or not at all shows the entry ahead of the `watermark` at that mark; `cmp` and `sha256sum` show that two
    files differ and not which of them stands ahead. The lines show nothing of which file the service last
    wrote. Escalate to `{escalation_owner}` with the journal's line and every reading. The entry moves, or
    takes the name `watermark`, on the escalation's word alone.
  - 4 with `another process holds the directory's lock` (`StateError::Busy` in
    `crates/kestrike-reconciler/src/state.rs`): a live process holds the directory's `flock`, and no repair of
    the directory ends that. Leave the directory and its files unedited. This branch sends no signal and gives
    no start. Find the holder:
    `sudo lsof {state_dir}`
    lists the processes with the directory open, and `ps -o pid,lstart,unit,uunit,args -p <pid>` shows each one's
    start, unit and command. The listing shows each process that has the directory open at its moment, also one
    that has it as its working directory alone (`cwd`), and that alone shows no process as the holder of the
    lock: a second run opens the directory ahead of its own try of the lock, so it can stand in the listing too,
    the refused start read no holder, and the holder can have ended ahead of the listing. For each row that
    shows the directory on a descriptor, `sudo grep FLOCK /proc/<pid>/fdinfo/<fd>`, with `<fd>` the number that
    opens the row's `FD` column, prints a `lock:` line for the lock held through that descriptor at that read,
    and the line names the locked file as `<major>:<minor>:<inode>`. That number can have been closed and taken
    again since the listing, so hold the line to the directory: `sudo stat -c '%D %i' {state_dir}` prints its
    device and its inode. The line is of this directory where its `<inode>` is the second of the two, its
    `<minor>` has two digits and its `<major><minor>`, written with no colon and no zero at the front, is the
    first, as `103:01:612563745` beside `10301 612563745`. A line of this directory with `FLOCK`, `ADVISORY` and
    `WRITE` shows that the process holds its exclusive lock, and one with `READ` in the place of `WRITE` a
    shared lock, which refuses the service as well: record which. No line, a line of another file or a read that
    fails shows no holder. A signal ends
    a run with the marks of volume records that it keeps in memory alone. Neither an empty listing nor the end
    of a process behind a signal shows that the former holder ended its last tick, so neither gives a start.
    The unit's own main process (`systemctl show -p MainPID kestrike-reconciler`): the service runs; start
    nothing and return to step 1. Every other case, an empty listing, a holder that the read shows, one that you
    cannot name and one on another host among them: keep the unit as found, start nothing, signal nothing and
    escalate to `{escalation_owner}` with the listing and each reply.
  - 4 with ``the entry `<name>` could not be compared with the input files: <error>``: the check that holds the
    input files to `{state_dir}` looked up a name the service writes there, and the lookup failed for another
    cause than a missing entry or a link's missing target, as a loop of links at `status.json` gives. The line
    names an entry of `{state_dir}` and refuses no input. It has no repair in this step, and no name of
    `{state_dir}` is read, moved or removed here: keep the unit stopped and escalate to `{escalation_owner}`
    with the line.
  - 4 with `Too many open files (os error 24)`, behind the path alone, behind the name of a status file, as
    `status.json:`, or at the end of another cause than a kept staging entry's or the descriptor path's
    (`/proc/thread-self/fd/<n>/.`), whose branches stand above: an open of the run met the unit's descriptor limit, at the start's opens in `{state_dir}` or at a tick's publish, and the line shows no damage of the directory. Read
    the limit by the `Log` branch's command,
    `systemctl show -p LimitNOFILESoft -p LimitNOFILE kestrike-reconciler`, and the lines of the ended run
    ahead of the exit, as the branch below for any other exit status reads a run's own lines, by its
    `InvocationID` or behind its `Started` line. Failed reads that name `(step: lookup)` there show lookups in flight against name
    servers that did not answer: each holds a socket for each name server it asked until it returns, and
    twelve can be in flight ([the reconciler guide](../../agents/reconciler.md#deployment) counts them and
    gives the limit a site keeps). Repair nothing in `{state_dir}` and change no unit file and no limit under
    this step. Escalate to `{escalation_owner}` with the line, the reply and those lines, and to
    `{escalation_network}` where they name the lookup. Start only once
    `time getent ahosts dynamodb.{region}.amazonaws.com` answers on `{reconciler_host}` under `timeout 10`,
    as the exit 1 branch runs that read, and then by the start rule above. A start that ends
    with the same words met the limit at its own opens, and no further start follows. A start that runs can
    end the same way at the name service's next silence while the limit stands.
  - 4 with `No space left on device (os error 28)`, behind the name of a status file, as `status.json:`, or
    behind ``the file `watermark`: ``: the file system under `{state_dir}` is full. A tick can run out of space
    publishing a status file. Its line says nothing about a later start. A converting reload can fail before
    the exchange, or the directory sync can fail after the exchange with the new file in place
    ([the reconciler guide](../../agents/reconciler.md#state-directory)). Report the failed stage, the file at
    `watermark` and the durability of its marks as unknown wherever the run's line does not establish them. A
    space error without a status-file name does not permit the status-file start below; for an unidentified
    cause use the exit 4 escalation, not a start. The line shows no damage of the directory, and this branch
    owes none of the reads of the
    branch below for a line that names the file `watermark`. Read `df -h {state_dir}` and
    `df -i {state_dir}`, free space outside `{state_dir}`, and move or remove no entry of it, as the `Log`
    branch above does for that error. Behind ``the file `watermark`: `` start nothing, also with space freed and
    every read of the start rule passed: a reload that finds the file in the build's other format syncs that
    file and its directory ahead of the new file, so the line does not show whether the new file found no room
    or that sync failed, and freed space does not show which marks reached the disk. That start waits for a
    ruling in `{evidence_store}`, as in the `Log` branch above. For the escalation read `journalctl -k -n 100`:
    it shows at most the last 100 kernel entries of this boot. Use only lines you can match to the failure's
    boot, time and device. If the read fails, is inaccessible or empty, or gives no matching lines, report
    kernel evidence unavailable for this incident and say why. Send the escalation and wait for the ruling
    either way. Behind the name of a status file, then start, by the start rule
    above. A start that ends with the same
    words found the file system still full, and the Deviation holds it. Where nothing outside `{state_dir}`
    can be freed, issue no start. In either case escalate to `{escalation_owner}` with the line and both
    readings.
  - 4 with any other cause: read the cause in the journal's line `state directory <path>: ...`, which names
    the directory the run opened, the `state` of `{config}`. A cause that opens with
    ``the file `watermark`: `` and then holds an error of the operating system other than
    `No space left on device (os error 28)`, as
    `Permission denied (os error 13)`, names the watermark file: the directory's owner and mode stay as they
    stand, and this step holds no repair of the file. Keep the unit stopped, read the entry's mount and link
    count as the `Log` branch above reads them and its owner, mode and type
    (`sudo stat -c '%U %G %a %F' -- {state_dir}/watermark`), and escalate to `{escalation_owner}` with the
    journal's line and the readings. The directory
    failed a check, or a publish failed with an error other than
    `No space left on device (os error 28)`: repair the state directory as
    [the reconciler guide](../../agents/reconciler.md#state-directory) states, then start. A repair of the
    directory's owner or mode, for the line
    `the directory must belong to this process's user and grant no group or other permission` or
    `Permission denied`, has a rule of
    its own. Hold the line's `<path>` to `{state_dir}` and read
    `sudo stat -c '%U %G %a %F %d:%i' -- {state_dir}`. The repair applies only where all of these hold: root or
    `{reconciler_user}` owns the directory and neither its group nor others may write it, as at mode 750 or
    755; for `Permission denied`, the owner and mode explain why `{reconciler_user}` cannot open the
    directory, as root's directory at mode 700 does; every directory above it belongs to root or
    `{reconciler_user}` and neither its group nor others may
    write it; the last component is the directory itself and no symbolic link; and the `Log` branch's three
    conditions hold for `{state_dir}/watermark`, since the owner and mode show nothing of what the file
    holds. Then, with `{approver}`, who checks the reading against the journal's line, run
    `sudo chown -h {reconciler_user} -- {state_dir}` and `sudo -u {reconciler_user} chmod 0700 -- {state_dir}`.
    Both commands must succeed, and the second reading must show the same device and inode, owned by
    `{reconciler_user}` at mode 700; then start. A directory that another account owned or could write, a
    `Permission denied` that the owner and mode do not explain, a
    path that fails the rule, a command that fails, with the owner and mode as then found recorded, or a
    second reading that shows another entry has no repair: keep the unit stopped and escalate to
    `{escalation_owner}` and `{escalation_security}`. Where one of the first two conditions on the watermark
    is not shown, keep the unit stopped and follow step W1 as below; where the third stays open, keep the unit
    stopped and escalate as the `Log` branch does. These watermark lines take no repair and no start in this step,
    since none of them shows that the file holds what the service last wrote. Keep the unit stopped, follow
    step W1 as below where its precondition holds, and otherwise escalate to `{escalation_owner}` with the line.
    This is the act behind a line that names the file `watermark` with `is no regular file`,
    `is longer than a watermark file can be, or its read ended short of its length` or
    `does not decode as a watermark`; behind the line
    `the watermark file is not a regular file of this user with mode 0600` or
    `the watermark file lost its last name while the start read it`; and behind a line whose cause, behind the path
    of the state directory, opens with `invalid data`, `entity not found`,
    `the record's name links another file` or `the record's name links no entry`, alone or with more words
    behind it. Any other line that names neither a failed check of the directory nor a failed publish, and for
    which this branch names no act, takes the same act. The directory ran before
    and holds no `watermark`, or the repair would put another `watermark` file in place: keep the unit stopped and
    follow [RB-store-degraded](RB-store-degraded.md#step-w1-restore-the-watermark-file). Restoring a `watermark`
    file is that step's act, with its two approvals, and no part of this step. Never run `init` over a directory
    that ran before. A line that names the file `watermark` and goes on, behind a colon,
    `format version <found>, this build reads versions 2 and 3; run the binary that wrote it; the file stands as it was written`
    is none of the three: the line rests on the file's first 64 bytes, shows no damage, and the build that
    wrote the file reads it. It licenses no step W1 and no restore
    ([a lost watermark file](RB-store-degraded.md#a-lost-watermark-file)): keep the unit stopped, leave the
    `watermark` and each kept staging entry in place, and escalate to `{escalation_owner}` with the line, for
    a start of the build that wrote the file, which reads it or names its damage.
  - 126 with the ended run's line `kestrike-reconciler: refused: this host's CPU lacks ...`: the executable
    that printed the line was built for features this host lacks. The line does not identify the file now
    installed at the unit's `ExecStart=` path. This step has no repair for it and issues no start: keep the
    unit stopped, record the line, the status and the `Features` line of `/proc/cpuinfo` on
    `{reconciler_host}`, and escalate to `{escalation_owner}`. Where the unit reads
    `activating (auto-restart)` behind that exit, report a retry pending for the matched run at that sample.
    Record the reply and the run's lines. Report the installed unit file as read on disk and effective
    settings as read from the manager, or say which was not read. The pending job does not show which source
    scheduled it, the effective delay, or the executable it will run. Outside the watermark rules' holds,
    take the unit's lock, read its holds afresh by the Action's rule and, only where that read shows none
    that stands, stop the unit (`sudo systemctl stop kestrike-reconciler`) under that lock ahead of the
    record, and release the lock behind the stop. Where the lock is not taken or a hold stands, stop
    nothing and take the Action's branch for that lock or that hold. Over a known write of the
    watermark send no stop. The remedy that needs no build is the
    service on a host whose CPU has the features the line names. The other is an executable built for
    this host's CPU, installed in the order that
    [the reconciler guide](../../agents/reconciler.md#deployment) gives for another file at that path, with the
    status reader entry ahead of the install; this step installs nothing. The tree holds AArch64 install
    records for the cores `neoverse-v1` and `neoverse-v2` alone, so a build for another core, as the
    `neoverse-n1` of Graviton2, first writes its own record (`crates/spdk-sys/regenerate.sh`). Where this
    host's CPU model implements a feature the line names and the `Features` line lacks it, the kernel or the
    hypervisor hides the feature, and no build made on this host helps: it names the same core and is
    refused as well. The line belongs to the run that
    printed it: match it to that run by the `Started` line ahead of it and the `Main process exited` line
    behind it, as the journal read above takes the run that opens at the last `Started` line alone.
    Where a later run of the unit is active, a refusal of an earlier run calls for no repair and no start:
    this step gives a running unit no start, and a hold of step R1 stands as the Action reads it. A run that
    exits 126 with another line or with none goes by the next branch's record and its escalation, with no
    start: the shipped unit does not restart on 126.
  - Any other exit status, or a death by a signal (row 8 of the read; a Rust panic exits 101): record the
    status and the ended run's journal lines: where the reply holds the run's `InvocationID`, the
    program's lines that `journalctl _SYSTEMD_INVOCATION_ID=<InvocationID> -n 50 --no-pager` prints, the
    run's last 50; else of the
    journal's last lines (`journalctl -u kestrike-reconciler -n 50`) those of that run alone, which stand
    behind its `Started` line, and no line of an earlier run. Where the journal's `Main process exited` line of
    that run reads `code=dumped`, the kernel made a core dump of the run, as it does where a drop-in set the
    unit's core limit of 1 byte (`LimitCORE=1`) to zero, which the program keeps, where a privileged act
    raised the running process's limit, or where a build that sets no limit of its own ran under a unit file
    that sets none ([the reconciler guide](../../agents/reconciler.md#deployment)): a dump
    holds the directory's keys, the key that seals the status and the role's credentials, so leave what the
    host kept of it on `{reconciler_host}`, send it to nobody and name it to `{escalation_owner}`. With no bar
    of the live restart (above) in force, the shipped unit restarts by itself after 75 s, unless the service
    manager stopped it. Under that bar, `Restart=no`, no restart follows but one that was scheduled ahead of the bar; where
    the bar stands or may stand, the unit takes no start here, and the paragraph on the live restart governs it.
    When the unit is stopped and no such bar can stand, start it once,
    by the start rule above and only where rule B of
    [the watermark rules](#watermark-rules) holds, since a death by a signal leaves the final tick unproved.
    When the next run also ends by exit 1, by another
    status of this branch or by a signal, the
    same one or another (a panic after a kill, say), and the two stand in a row, this step's Deviation judges the two runs, with both runs'
    journal lines.
- **Expected invariant:** the service loads the recorded watermark and checks that the file has one hard link
  before the table's open, whose `DescribeTable` is the first request the run sends to the store or to EC2. It
  reloads the watermark behind that open, ahead of the first tick's listings and store reads. It prints its
  `status_schema=<n>` line ahead of the status line of the first tick whose sealed status it published, and
  prints a line per
  tick. The load, the link check and the reload are read from the new run's journal: a run reaches its first
  status line only behind all three, and a run whose watermark fails one of them ends with exit 4 and its
  `state directory <path>: ...` line. Where the journal of the start is not read, record the reload as unread.
- **Timeout:** two tick periods (`tick_us`, default 10 s); 10 s for each of the exit 1 branch's two reads
  on `{reconciler_host}`, and for the same lookup read of the exit 4 branch. A first tick that takes longer than two tick periods
  delays the `status_schema=<n>` line and the first status line past this timeout. While the unit stays active
  that delay is no failure of the restart: wait the time that
  [the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over) gives for the zone's tick, from its two
  listings and its count of store reads, before reading a Deviation. No step stops, repairs or
  starts the unit on that delay alone.
  The restore of a directory file keeps `{directory_lock}` past this Timeout, until the restore's own edit ends.
- **Deviation:** it exits again with the same status, or two runs in a row, as the Action's rule reads a row,
  end by exit 1, by another status
  outside 2 to 4 and 126 or by a signal, whether or not the two match: over a known write of the watermark send
  no stop, follow the Action's paragraph on it and escalate to `{escalation_owner}`; otherwise take the unit's
  lock, read its holds afresh by the Action's rule and, only where that read shows none that stands, stop the
  unit (`sudo systemctl stop kestrike-reconciler`) under that lock; release the lock behind the stop and
  escalate to `{escalation_owner}`. Where the lock is not taken or a hold stands, stop nothing and take the
  Action's branch for that lock or that hold. A run that ended by exit 1
  on a `store table ...: DescribeTable` line is not stopped here, whatever its `stage` reads and however
  many such runs stand in a row: RB-store-degraded step 1 stops nothing for a failed open, its party holds the line, and a stopped
  unit would not open the table when the cause ends.
  Every end of this step that leaves the unit of an actuating service stopped: name the stopped unit in the
  escalation, and say that no lost host's shard is taken over until a run of the loop has fenced its owner.
- **Retry or reconcile:** at most one start per repair. For a retry's intended start begin the Action again, including
  the table check for each run that requires it and the locked read of the unit's holds immediately ahead of the
  start. Each start that this step issues, the start of a stopped unit and the one further start behind a failed run
  among them, starts the file that the unit's `ExecStart=` names as it stands on disk, and it waits for no
  reader check: the status reader entry of
  [RB-activation step 11](RB-activation.md#step-11-each-release-entry-lists-the-format-set-its-artifact-declares)
  gates an install and holds no start. Behind the start, read the run's `status_schema=` line as step 1 reads
  it and take the running-file record where none names the file that runs: that entry states the record with its access, its evidence and its unread outcome.
- **Rollback or roll-forward:** while rule A of [the watermark rules](#watermark-rules) holds, over a known
  write of the watermark or a sign of one, none: stop nothing, put nothing back that an earlier repair of this
  step changed, take no removed name again, and name that repair in the escalation. In every other case, only
  under the unit's lock and where no hold stands by the Action's read,
  `sudo systemctl stop kestrike-reconciler`; after a repair, also the file as found put back
  (`{config}`), the previous content at a higher version (the directory file) or the owner as
  found (the status key file and the state directory). Where the lock is not taken or a hold stands, stop
  nothing, put nothing back and take no removed name again: leave the unit as found and each repair as it was
  made, and name both in the escalation to `{escalation_owner}`. A mode that granted the group or others a permission of a key file is never put
  back. A removed name of the watermark file is taken again as a copy, by the command and the reads of the
  branch of a second hard link, never as a link.
- **Evidence:** the start time, the start's `status_schema=` line and the first status line; for a repair, both persons and the error,
  or for a `configuration file: ...` line of the parser the exit status, the opening words and the label
  `diagnostic withheld` in the error's place, with where the line went. For
  `{config}`, both files. For the directory file, the change with every key left out, and for each key that
  changed its host and a SHA-256 of the key ([evidence](README.md#evidence)); a key changes in this step only
  where the running-unit branch restores the last admitted content. The full copies stay in the file's own
  protected directory and never reach `{evidence_store}`. For the status key file, the error, the reading
  of its path and the file's owner, group, mode, type and size before and after; no part of its content reaches
  `{evidence_store}`. For a repaired state directory, the journal's line, the reading of its path, its owner
  and mode before and after, and both persons. For a running unit that prints no line, the three readings,
  both ages, `tick_us`, the interval, the reply of `systemctl show` and the document's `tick` at each end of
  it, and the publication read or the words that the cause is unknown, with the escalation; where the
  invocation's journal holds no status line, what both matches printed in the place of the document's
  readings. For a `Log`
  withdrawal whose branch reads the unit's descriptor limit, that reply.
  For a `{config}` or a directory file that this step refuses for its owner or its write permission, the error
  and the file's owner, group, mode, type and size as found, and for a directory file or a `{config}` repaired
  in its owner or mode the reading of its path and the same reading of the file before and after. For a key
  file found readable by its group or others, or refused by the unit by one of the three lines on a key
  file's owner and permissions, whatever the reading shows, the report to
  `{escalation_security}` and `{key_custodian}` with its request to replace the keys. For a removed name of the
  watermark file, the link count and the listing of the names before, each removed name, both persons, and the
  count after. For each intended repair and each intended start not already refused by the table check, the
  time the Action took the unit's lock
  immediately ahead of it and the content of `{hold_file}` read under it; where a hold stood or the lock was
  not taken, each repair that this step made earlier and the words that neither a repair nor a start followed;
  where the file could not be read, the words that step R1's disposition of the unit is unknown, the exit
  status and the escalation; for each intended start subject to the table check, each run to be checked and
  its recorded `TableId` or what could not be identified, and for each of its `describe-table` attempts the
  time and the returned `Table.TableId` or why none was read; on refusal by that check, the reason and the escalation,
  to the store contact for a different returned ID and to the service contact for an unread or unidentified check.
  For a setting deferred by R1, the R1 record, the prior and resulting enablement, the enable or disable, sync and
  read-back results where attempted, and the start or refusal. Each reply of the Action's read and of its journal
  read, whole, with its time and the row it fit; each passed
  reply of the history read, whole, with its time; for each earlier exit 4 whose row gives no start, the W1
  record or ruling matched to that run, or the escalation with that run's lines; where no
  start followed, the row or the branch's sentence that gave none; for a failed open
  or a failed credential read, the line and the escalation; for
  a named fault of the name service or the network path, the line, the two readings and the escalation.
  For a stop by this step's Deviation, its time, both runs' replies and the escalation, and for a start
  that `{escalation_owner}` gave behind it, its time and who gave it. For boot protection and the live
  restart, each reply with its time, each command's exit, each unknown, the runs that could have loaded the
  file, what both parties were told and, for any later removal of a bar, its recorded authority and read-back.

### Step 4: Reconcile provider operations left unknown

- **Effect:** READ-ONLY
- **Precondition:** the service runs again.
- **Target proof:** the zone's `status.json`.
- **Action:** watch the shard rows over the next ticks. The loop reconciles without an operator: an issued create
  repeats its token on the restarted loop's first actuation, and attach and detach steps read the volume's
  attachment listing before they ask again (`crates/kestrike-aws/src/ec2/actions.rs`,
  `failover/zone_loop/actuate.rs`, RECORD-SETTLED). On this tree the service sends no mutating call, so nothing is
  left unknown; the step applies once the production gate opens. Where the service reads host reports, this start
  is one that the item on each shard's unserved count under [What the code does](#what-the-code-does) names: read
  the shard rows of the first document whose `holds.warm_up` reads false as that item states. Read `gate` beside the rows: behind the end of a run whose `gate` was an object, step 3's paragraph on a wave at work names what the new run reads, and [RB-wave](RB-wave.md) step 5 takes the wave up.
Read the document's `owed` beside the rows: the number of abandons the loop owes when the tick's survey runs
  ([the reconciler guide](../../agents/reconciler.md#status-output)). An abandon retires a created replacement
  volume and then moves the shard's replacement receipt to its next attempt, and the loop keeps an entry for it in
  its memory from the write it spends on it until that receipt write commits or the entry ends in another way
  that ABANDON-OWED states ([RB-orphan-cleanup](RB-orphan-cleanup.md) step 2 reads that rule). On this tree the service actuates no step, so `owed` reads 0 on every tick. A
  restarted loop starts at 0 as well: it holds no entry of an earlier run, and it ends an attempt whose abandon
  that run owed from the records, on the readings that [RB-orphan-cleanup](RB-orphan-cleanup.md) step 2 lists; over
  a lost active volume with none of them the receipt waits for the operator as a rejection's does.
- **Expected invariant:** the warm-up hold reads on (`holds.warm_up`) until its settle time passed and each source
  read complete once. That settle time is the longer of two report periods and `attach_settle_us`, 30 s at the
  default configuration. With the report source answering `Unreachable`, the hold stays on while the directory lists
  a host in the zone.
- **Timeout:** `{warm_up_wait}`.
- **Deviation:** a shard row reads `Replacing` with `phase` `Issued` for many ticks. Beside a shard record of single
  reach no create is sent: open
  [RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk). Beside one of
  shared reach its creates keep failing or
  returning an unknown outcome. A token EC2 dropped shows instead as two or more volumes under one token value; see the
  orphan cleanup procedure [RB-orphan-cleanup](RB-orphan-cleanup.md). With one volume or none under the token, no
  step of this procedure repeats a create. The journal names no create error: a create that returns no volume
  reads `CreateError::Unknown` to the loop, whatever the provider answered
  (`crates/kestrike-aws/src/ec2/actions.rs`), and the read of the provider's create errors is
  `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_provider}` and to `{escalation_owner}` with the rows, and
  stop.
`owed` stays above 0 over many ticks: on each of those ticks the loop still held at least one entry, one that
  stays or one behind another. An entry shows that the receipt's write had not returned committed to the loop,
  and a write that committed with its reply lost leaves the entry until an actuation reads the receipt moved. For an entry that stays, the
  retirement or the receipt write keeps failing or returning an unknown
  outcome at the store, the shard's replace step waits behind the receipt's hold, a due latch or a tick's spent
  write budget, the surveys leave the shard's records unread, or another build stored the shard's record in a format outside the shard record write range this reconciler's build declares: the loop plans no step for a shard whose record it cannot store (`Zone::unwritten` in `failover/zone_loop/plan.rs`), so an entry that stands on that record stays. The count names no shard and no cause, and at 64
  (`OWED_MAX`) the loop refuses the abandon of a further shard ahead of its writes. Read next the rows that can
  be the shard of such an abandon, which holds a receipt at `Created`: a row whose state reads `Replacing` with
  `phase` `Created`, or reads `ReplacementHeld`, `RetirementRequested` or `Unobserved`, or, over an active volume that
  reads available with no named spare, any state that the shard's own records give it, as `Protected` or
  `Enrolling` (`resumes` in `failover/zone_loop/plan.rs`). Read each such row's volume as step 5's
  Deviation of [RB-correlated-hold](RB-correlated-hold.md) and step 2 of
  [RB-orphan-cleanup](RB-orphan-cleanup.md) read a retired volume under its receipt, and read the journal's
  `tick <n>: store:` lines and `complete.store` of the same ticks
  ([RB-store-degraded](RB-store-degraded.md) for a store that fails). The count gives no act of its own: record it
  with each document's `format`, `tick` and `observed_at_us`, and go by what the rows and the lines show.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the documents.

### A late status

`status-late` fires on the first status, or the first evaluation instant, more than 20 s behind the zone's last
accepted status on the evaluator's receive clock. The row reads `zones.tick`, the number of the tick whose
survey the sealed status holds, sealed ahead of that tick's publish; `tick`, `part.tick` and `overran` of the
`status.json` that the same publish wrote describe the same tick. The row shows that a status came late or has not come. A tick
that ran over, a loop that stood still, a stopped or restarting unit and a status that did not reach the
evaluator all read so. Four lines of the unit's journal tell an overrun, a slow publish, a standstill inside a tick and a gap apart. Each stands apart from the
`status_schema=<n>` line, which a run prints once ahead of its first status line.

- `tick <n> took <d> us, longer than tick_us (<t> us)`: an overrun. The tick published its status late by its
  own length, and that alone is no ground for a stop, a start or a repair of the unit. Behind those words the line holds
  the time of each source's reads on the loop's clock,
  `: instances <i> us, volumes <v> us, store <s> us in <k> reads, watermark <w> us in <n> raises`,
  and it ends with `, store calls: <c>`
  ([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)): `<i>` holds the instance
  listing with the reads of the directory file and of the hosts' reports ahead of it, `<v>` the volume
  listing, `<s>` the tick's `<c>` store calls, which sent `<k>` reads, up to 16 a call, a read that the tick
  sent a second time counted once for
  each send, and `<w>` the tick's `<n>` watermark writes in `{state_dir}`, one behind each store call whose
  reads raised
  a mark. Where the tick sent store reads a second time, the line holds `, second sends: <r>`, their
  count, ahead of `, store calls: <c>`. It shows which source took the tick's time and no cause
  of it; a line that ends at `(<t> us)` is an earlier build's and names no source, and a line that ends at
  `<n> raises` or at `second sends: <r>` is an earlier build's, which sent one read a call. A tick that stood still
  prints the overrun line beside the line on no progress.
- `tick <n> published and printed its status for <p> us, longer than tick_us (<t> us)`: a slow publish. The
  publish of the tick's status files and the print of its lines took `<p>` behind the tick's reads, and the
  status came late by that time, whatever the reads took. The line gives the sum of the publish and the print.
- `tick <n> made no progress for <s> us, longer than two reads' deadlines and one tick period (<b> us), so its listings count from its start`:
  a standstill inside a tick. `<s>` is the longest time between two of the tick's marks of progress. The run
  takes a mark at the tick's start, behind each listing and each store read, behind the seal, behind the
  publish and behind the print of the tick's lines. The time between two marks can hold more than one act: the
  print of the gap line where the tick prints one, the read of the directory file and the instance listing
  stand between the first two marks, and the loop's judgment and
  the seal between the last store read's mark and the next. The line names no act. The host suspended, the
  process was stopped, or what stands between two marks took `<s>`: one act, or those that share a span.
  The bound `<b>` is twice the longest deadline of one read, a
  listing's 10 s, and one tick period, 30 s at the default `tick_us`. The run counts that tick's listings from the
  tick's start, and the next tick prints the gap line where it starts more than two tick periods behind that
  start. A listing that answered behind the standstill started its dwells or error runs again at that tick.
  Where a reading of the loop's clock failed at one of the marks, the run prints
  `tick <n>: a reading of the boot clock failed at a mark of the tick's progress (<error>), so its listings count from its start`
  in this line's place. Read `<error>` as the cause of that reading's failure; the run counts the tick's
  listings as behind a standstill and reports no end for it.
- `tick started <n> us after the previous one, more than 2 tick periods (<g> us)`, then the words on a previous
  tick that ran over and on the restart: a gap. The tick started past the bound behind the one before, whatever
  held the loop between the two, and the zone's dwells, absence counts and error runs started again at that tick.
  The unit's `StandardOutput=journal` and `StandardError=inherit` keep this line and the status lines in the one
  order by which the next paragraph reads its tick.

Read the lines of one tick together. One tick can print all four: the gap line at its start and, behind its
status line, the overrun line, the line on a slow publish and the line on no progress, in that order
([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)). A line and a document are of one
tick only where both are of one run and their numbers agree: the `<n>` of a line that reads `tick <n>`, the
`tick=<n>` of the status line and the `tick` of `status.json`. The gap line carries no number: its tick is the
one whose status line stands next behind it. The set of lines a tick printed decides what stands of it:

- An overrun line, a line on a slow publish or both, and no line on no progress: the run counted the tick's
  whole length as its work. Its evidence stands, and the loop's dwells and error runs go on across it.
- A line on no progress, or the line on a failed reading of the clock in its place, beside any other line: the
  tick stood still, and that line's entry above decides what stands. Behind a line on no progress, the tick's
  overrun line or its line on a
  slow publish shows where it stood: ahead of the tick's end inside `<d>`, or in the publish or the print
  inside `<p>`.
- A gap line, beside any other line: the dwells, counts and runs started again at that tick.

Record a gap line or a line on no progress and its escalation first, then read the others.

The times in these lines count on the loop's clock on `{reconciler_host}`, and the row counts on the
evaluator's receive clock. Between two accepted statuses the evaluator reads the time between the two publishes,
plus the later status's collection delay, less the earlier one's. The row fires at the first status or
evaluation instant behind its window, so a firing's time also holds the wait for that instant. A tick of
length `<d>` publishes more than `<d>` behind the publish before it. Two publishes further apart than the
window read late only where the later status's collection delay falls short of the earlier one's by less than
the excess, and two publishes inside the window read late where the later status's collection delay is the
longer by more than the rest of the window. The unit's journal gives the loop's share alone: where the lines'
times do not reach the window, the rest is the delivery's, which step 1's Deviation routes.

One overrun of an active unit is by itself no ground for a stop, a start or a repair. A run of them is a ground
for the escalation that the items below name by the source that took the time: a step of the loop acts only within
`tick_us` of its survey's time, so while each tick's survey takes `tick_us` or longer every step is discarded, and
the zone takes no lost owner's shard over, replaces no standby and writes no end
([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)). The run reads as `overran` true on
consecutive documents of one run and as the overrun line of each of those ticks. `overran` and the line's `<d>` hold
the tick's whole time, the seal included, so the journal is no clock of the survey: a slow seal alone prints the
line behind a survey in time, and a survey of exactly `tick_us` counts where the tick prints no line. The zone
part holds the run: `part.surveys_late` counts the ticks in a row that made no step, by a survey of `tick_us` or
longer or by an act that the loop refused as too late, and reads 0 in a new run and from a survey in time that
follows no such refusal. The line's `<i>`, `<v>`, `<s>` and `<w>` say which source took the time. The row
`surveys-late` fires on the status whose count reads above 2, so one late survey, or two in a row, raise
nothing. `status-late` fires at the first status or evaluation instant more than its window behind the zone's
last accepted status. What
fires later is what the missing steps leave behind them, `enrolling-past-stuck-bound` and `shard-unserved` among
them: in the loop's double a zone of 2,672 shards on 167 hosts at 20 ms a store call, whose every survey outlasts
its tick, raises `surveys-late` at tick 4, `no-standby-past-target` at tick 61, `enrolling-past-stuck-bound` at
tick 96 and `shard-unserved` at tick 111 behind the loss of one host. This section reads only. It
gives no start and no repair: each of those is step 3's, behind that step's read of the unit's holds
under the unit's lock, immediately ahead of it, as
[RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore) states the rule.

Read `systemctl is-active kestrike-reconciler`, the journal since the last status line and the last
`status.json`, as step 1 reads them.

- The unit is not active: step 1 routes it. For the same silence `status-absent` fires at the first evaluation past its own window, 60 s as shipped against
  this row's 20 s; [the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)
  gives the two rows' order under a raised window.
- The unit is active and a tick printed a gap line or a line on no progress, alone or beside other lines: the
  host or the process stood
  still, between two ticks under a gap line alone and inside the tick that printed the line on no progress.
  Record every line of the four that those ticks printed and escalate to `{escalation_owner}`. A volume in
  state `error` and an instance's dwell count
  again from the tick that printed the gap line. The status keeps a volume that it counted lost through that
  tick while the listing shows the volume in state `error`, so `volume-lost` keeps its firing, and the shard
  reads `VolumeImpaired` on the tick behind the standstill. A loss that begins while every tick stands still
  past the bound is judged by no tick and pages nobody: `shard-blocked` is its sign. A restart of the
  service still pages again for a volume that stays lost ([What the code does](#what-the-code-does)).
  Leave the unit running.
- The unit is active and its ticks printed overrun lines, with or without lines on a slow publish, and neither
  a gap line nor a line on no progress: the zone's ticks run long, and a `surveys-late` ticket names this
  item. Record `part.surveys_late` of the last document with its `tick`. The member reads the run at that
  document's tick alone: it reads 0 behind one survey in time, also where the run before it raised the ticket, so
  take the run's length from the overrun lines of consecutive ticks. The ticket ends at the first status that
  reads 2 or less and fires again at the third late survey behind it: a ticket that returns under the same
  lines is the same condition, recorded once. The condition has ended where the zone's surveys came in time for
  one hour: no overrun line in that hour, and `part.surveys_late` 0 in its documents. Where the overrun lines
  hold `second sends: <r>` and the tick's line `tick <n>: store: ...` reads `TimedOut` at an `elapsed` of 1 s,
  read the cause there: a store call that lost a read ran to the read's deadline, and its second sends can run
  as long again, which the mean of `<s>` by `<c>` does not show. Record each
  line whole and, from the document whose `tick` equals that line's `<n>`, `ended_us - observed_us`,
  `overran`, `complete` and the count of shard rows. Record each line `tick <n>: store: ...` of those ticks as
  well: the absence of that line shows that every store read of the tick answered, and `complete.store` true
  leaves the restart read unshown
  ([the reconciler guide](../../agents/reconciler.md#store-reads)).
  A document that admitted no directory goes by step 1's Deviation. `complete.store` false, such a line on a
  failed store read, or a `store-unread`
  ticket beside this one: the store fails reads, [RB-store-degraded](RB-store-degraded.md) step 1.
  `complete.instances` or `complete.volumes` false: step 2. `complete.store`, `complete.instances` and
  `complete.volumes` true, whatever `complete.reports` reads, which is false while the directory lists a host in
  the zone, and no line on a failed store read: the reads answer, and the line's end says which of them took
  the time.
  Where `<i>` or `<v>` is the greatest of the four, a zone listing answered slowly. Make the CLI listing of
  the same action, as step 2's Action runs it, `describe-instance-status` for `<i>` and the two volume
  listings for `<v>`: where it is slow or fails as well, with no denial or throttle of the read profile,
  escalate to `{escalation_provider}`, and in every other case to `{escalation_owner}`, each with the lines
  and the CLI listing's time, as step 2's item on `failed at Exchange` goes. `<i>` holds the one call of
  the report source too, which asks for each host of the zone that `{directory_file}` lists, the retired
  ones among them, at most 16 at a time
  ([the reconciler guide](../../agents/reconciler.md#the-reports-a-tick-reads)). Where the CLI listing is
  fast and `<i>` stays the greatest, count the hosts that the file lists in the zone and send the count to
  `{escalation_owner}` with the lines.
  Where `<s>` is the greatest, the store's reads took the time, and `<s>` divided by `<c>` is the mean time
  of one store call of that tick, which sends up to 16 reads at once; on a line of an earlier build, which
  prints no `<c>`, divide by `<k>`. Escalate to `{escalation_store}` with the lines and that mean, as
  [RB-store-degraded](RB-store-degraded.md) step 1 sends a fault of the store that its list does not name,
  and tell `{escalation_owner}`. `<k>` is the tick's own count: one read for the census, one for each shard
  whose row reads `Initial` and three for each other shard, so 3,001 for 1,000 shards with records, and the
  added reads of [the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over) on top. `<c>`
  counts the calls that sent them, 190 for those 1,000 shards.
  Where `<w>` is the greatest, the watermark's writes took the time, and the store's table answered in
  `<s>`. Divide `<w>` by `<n>` first: the quotient is the mean time of one watermark write of that tick with
  its sync. A tick makes one such write for
  each call that read a shard record that changed, and the first tick behind `init` one for each call of
  shard records, so `<n>`
  reads 0 on most ticks, and on that first tick `<w>` can be the greatest over a disk that answers in time.
  Where the mean is long, the disk under `{state_dir}` answers late: read `df -h {state_dir}` and
  `journalctl -k -n 100` for that disk. Escalate to `{escalation_owner}` with the lines, that mean and both
  reads. A line that ends at `<k> reads` is an earlier build's and counts the watermark's
  writes in `<s>`.
  A line that names no source, an earlier build's: escalate the measured overrun to `{escalation_owner}`
  with the readings. Where no row of that document reads `Unobserved`, add `<d>` divided
  by the least count of store reads that
  [the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over) takes from the document's rows: an
  upper reading of the mean store read's time, since `<d>` holds the two listings as well. The row
  fires again on each status while the ticks stay longer than its window: add the repeats to that escalation.
  `status-absent` beside these lines of an active unit: compare each `<d>` with that row's 60 s. A `<d>` above
  it explains the row where the two statuses' collection delays do not take the excess back; a shorter one
  leaves step 1's reads of the seal and the delivery to do.
  A `<d>` above the sum of the silent window, one report period and one tick period (`silent=`,
  `report_period_us=` and `tick_us=` of the line `times in force` that the same invocation printed at its
  start; 80 s at a report period of 10 s and the default `tick_us`) on each tick: at that tick length the loop
  reads no standby's nomination, so a loop that acts starts no new takeover fence, and a takeover whose owner's
  attach is live waits while the ticks stay that long. A fence whose end is written and a mark that stands need
  no nomination. A `<d>` above the fresh window (`fresh=` of that line) on each tick: the loop reads no named
  standby silent at that tick length. The spacing of two tick starts decides both, and `<d>` is a lower reading
  of it ([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)). Where that line of the
  invocation is not in the journal, record the sum as unread. State these readings in the escalation.
  Leave the unit running.
- The unit is active and its ticks printed lines on a slow publish and none other of the four, on the tick of
  the late status or the one
  ahead of it: the tick's reads ended and its publish or its print took long, so the status came late with no
  overrun line and no gap line. Record each line's `<p>` beside the document's `ended_us - observed_us`, which
  can read a short tick. The publish writes the status files into `{state_dir}` and the print writes the unit's
  standard output and standard error: escalate to `{escalation_owner}` with the lines. The row fires again on
  each status that comes more than its window behind the one before: add the repeats to that escalation. Leave
  the unit running.
- The unit is active, prints a status line each tick period and none of the four lines: the status does not
  reach the evaluator, step 1's Deviation on a fresh `status.json` beside a row that still fires.

The row assumes the default `tick_us` of 10 s: its window is two such periods. A zone whose `tick_us` is above
20 s reads late on every status of a healthy loop, and the evaluator of a zone whose `tick_us` is above 10 s is
deployed with the row's window raised to twice that `tick_us`
([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)). The evaluator of a zone whose
`silent_us + report_period_us + tick_us` is below 40 s is deployed with the window lowered to twice that
`tick_us`: the row is the alarm of a zone whose ticks start more than that sum apart, which reads no nomination
and fences no lost owner. It fires on at least one of each two consecutive statuses of such a zone where its
window is at most half the sum and the collection delay of the statuses falls, from one status to the second
behind it, by no more than the sum less twice the window, 40 s at the defaults. Past that fall the row can stay
quiet: a backlog that delivers late statuses no further apart than the window fires nothing, and no check holds
the delivery to the bound. The difference of `observed_us` in two documents of one run whose `tick` numbers
differ by one, held against
the sum, shows the state whatever the delivery: the service replaces `status.json` at each tick, so two
documents that a collector holds can stand several ticks apart. Compare `tick_us` of `{config}`
with the window before reading a fault.

### The status-absent window

`status-absent` reads a zone's status absent after 60 s without a new accepted status on the evaluator's receive
clock. `status-late` reads the same series with a window of 20 s, so at those two shipped windows one long
silence fires that row first
([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over) gives the order under a raised
window), and
[a late status](#a-late-status) is read first. Keep `tick_us`, plus the tick's own duration and the collection delay, below that window. The unit's
restart delay (`RestartSec=75`) stands above the window, so each run that published a status, ended and was
restarted by the unit raises the row once, a single restart among them, where the evaluator received the two
statuses more than 60 s apart: between the ended run's last accepted status and the next run's first
lie the time from that publish to the exit, the 75 s, the start, the first tick and the new status's collection
delay, less the old status's collection delay. A restart by hand leaves the 75 s out of that sum. What is left is the time from the last publish to the exit, up to one tick period where no tick runs over, the start, whose open of the store table sends two calls at the most, each under a deadline of 1 s ([the reconciler guide](../../agents/reconciler.md#credential-read)), the first tick and the new status's collection delay, less the old status's. Leaving the two collection delays aside, in a zone whose ticks keep their period that stays inside this window; it passes the 20 s of `status-late`, which then fires once, where the start and the first tick take longer than 20 s less the time from the last publish to the exit. A last status that reached the evaluator more than 15 s later
than the first status of the next run does can keep the two inside the window, and the row then stays quiet. The
row stops at the next accepted status. An evaluator that starts again with no kept boots accepts the first seal it
reads, whatever its age, so behind its start a quiet row shows a running reconciler only once `run.invocation` of
`status.json` equals the running unit's `InvocationID` (step 1). A run that ends before its first publish adds its
time to the gap of
the run before it. The delay counts on the service manager's `CLOCK_MONOTONIC`, which leaves out the time the
host is suspended, and the window on the evaluator's receive clock. A run seals no lower than one microsecond
above the stamp of the `status.sealed` it read in `{state_dir}` at its start, so a wall-clock step back across a
restart, or a clock set right behind runs under a clock that ran ahead, leaves its statuses accepted by a
verifier that kept the earlier runs, where each of those runs sealed above the stamp of the run before it.
Where the run read no stamp, which its line
`..., so this run's seals carry the wall clock's reading` says behind its first tick's publish, a verifier can
refuse the new run's statuses as `Duplicate` until a new seal carries a
stamp above the lowest it kept; correct the clock against a trusted source and keep the verifier's replay state.
Read the journal back to the time the clock was set right. The line of any run since then counts for each later
run: a later run reads the low stamp that the refused run wrote and prints no line. A run of an earlier build
prints none ([the reconciler guide](../../agents/reconciler.md#status-output)).

### A zone taken out of service

A zone that a person takes out on purpose keeps its unit stopped by a hold in `{hold_file}`. Step 3 reads that file
ahead of each start and starts nothing under a hold, so the two tickets of the stopped unit bring no start.

Subject to [the watermark rules](#watermark-rules), take the zone out in this order:

1. Retire none of the zone's hosts here, and do not drain yet: item 2 drains them, under the lock that keeps its list of the active ones. A host set `draining` returns to `active` by one edit of the
   directory. A host set `retired` returns by none, and the line that admits its retirement does not say so: a host
   that leaves for good goes by [RB-host-replacement step 4](RB-host-replacement.md#step-4-retire-the-old-host), with
   that step's two persons.
2. Where a host of the zone will stop while the zone is out, record the zone's origin request rate as
   `{origin_baseline}`, with its window, and the zone's shard records as `{zone_baseline}`, as the entry conditions
   of [RB-zone-return](RB-zone-return.md) state them: the way back compares both. Then set the zone's hold by
   [RB-zone-hold step 1](RB-zone-hold.md#step-1-set-or-clear-the-flag), and drain the hosts in the directory by
   one edit ([editing the directory file](README.md#editing-the-directory-file)). Under that edit's lock write down
   the number and the instance of each host of the zone that `{directory_file}` lists `active`: the edit drains those
   alone, and the way back returns those alone. A host that the file lists `draining` already was drained by another
   act, such as a host replacement, and stays that act's.
3. Tell the holders of the zone's alarms ahead of the stop. `need-fresh` fires at the third status behind a
   retirement. `status-late` fires 20 s and `status-absent` 60 s behind the last status. Both stand until the next
   accepted status, and so does each row that stood at the last one, the page `volume-lost` among them.
4. Stop and disable the unit by the Action of
   [RB-store-degraded step R1](RB-store-degraded.md#step-r1-stop-the-reconciler-before-the-restore), for this
   zone's unit, with that step's pass over the hosts that its hold file names and its read of `Table.TableId`,
   which the way back needs. Record in that step's Evidence that the run takes the zone out, the hosts that item 2
   wrote down, the reason and the person who ends it: the hold line names the run alone, and whoever takes the two
   tickets escalates by it.
5. Keep `{state_dir}` as it stands and run no `init`. While the unit is stopped, `sealed` reads the last tick
   and exits 0, and prints nothing of its age. `verdict` reads the zone's volumes from the provider when it runs: it
   exits 0 with the volumes as they stand then, and 5 where the listing fails. No row fires for a volume that goes
   bad while the zone is out, so `verdict` is the read that shows one.

Subject to [the watermark rules](#watermark-rules), bring the zone back in this order:

1. Tell the holder of `volume-lost`: where a volume reads lost, the row pages again about one tick behind the start.
2. End the hold and start the unit by step R1's Rollback, with no `init` and ahead of each edit below: the run
   then takes the drained file as its first directory and prints each edit as a change of it. A start that exits
   4 because the state directory is gone or holds no watermark goes to
   [RB-store-degraded step W1](RB-store-degraded.md#step-w1-restore-the-watermark-file) by step 3's branch for that status.
   That Rollback gives no start to a unit recorded as `inactive` or `failed` ahead of the holds, to one whose last
   exit calls for no start, to one under another hold and to one whose table check refused. A unit stays off where that
   Rollback completed its return to the inactive state: the `hold` line whose state it returned reads `inactive`, step
   R1's Evidence shows that no start was owed and none was issued, the saved boot setting and the unit's inactivity are
   verified, and this run's `end` line is written. Leave its hosts `draining` and the zone's hold as it stands, and end
   this run for that unit here. Take [step 3](#step-3-restart-a-stopped-service) only where step R1 itself refers the
   unit to step 3, also behind a start that it issued and whose read was not `active`. Step 3's own checks stand ahead
   of a start there, and its check of the recorded `TableId` covers this run as well as each outstanding return of the
   unit on this host. Leave every other unit that does not run as found, and escalate to `{escalation_owner}`. Behind
   either road, and whoever made the start, item 3's edit goes on only where each of these holds:
   - The edit takes `{directory_lock}` first and the unit's lock second, as step 3's repair of the directory file does,
     and keeps both until it has ended. Part 6 of the edit gives back the first alone, so give back the second behind it
     (`exec 8<&-`), and both the same way where one of these reads stops the edit. `{hold_file}`, read under the second,
     prints `whole` and shows no hold.
   - [The edit's target proof](README.md#the-target-proof) holds, which shows that the running unit admitted the drained
     file, and its document reads `holds.operator` true.
   - `systemctl is-enabled kestrike-reconciler` prints the `<enabled>` word of the `hold` line whose state that Rollback
     returns.

   Otherwise, also where step 3 gives no start to a unit that stays stopped, leave the hosts `draining`, change
   neither the unit nor its boot setting, and escalate to `{escalation_owner}` with the reads and with the zone's hold
   as the running unit's document reads it: set, clear, or not known. It is not known where no fresh document of the
   running unit reads and where its `directory_version` is null, whatever `holds.operator` shows there. A clear hold
   keeps no new restart, attach or replacement of the zone back: where the target proof holds beside `holds.operator`
   false, set the hold again by [RB-zone-hold step 1](RB-zone-hold.md#step-1-set-or-clear-the-flag) and escalate then.
3. Set the hosts that the second item of the way out wrote down from `draining` to `active` by one edit, and no other host.
   Leave one `draining` where the directory lists it with another instance or where an open host replacement names it;
   one that is `retired` returns by no edit. Without that list set none `active`, and escalate to `{escalation_owner}`
   with the hosts that read `draining`. The unit can end behind the reads of item 2, so item 4 waits for that edit's
   first end: a document of the running unit reads `admitted` with its version
   ([the end of an edit](README.md#the-end-of-an-edit)). Behind every other end, a repaired edit among them, the zone's
   hold stays set: escalate to `{escalation_owner}` with the reads.
4. Where hosts of the zone stopped, return them and clear the zone's hold by [RB-zone-return](RB-zone-return.md),
   from its step 1, with the two readings of the way out as its baselines. Where none stopped, that runbook has no
   entry: clear the hold by [RB-zone-hold step 1](RB-zone-hold.md#step-1-set-or-clear-the-flag).

## A report the reconciler refused

`report-forged` (page, from the telemetry guide): the loop refused a host report whose tag failed under the report
key the directory holds for the report's host (`failover/report.rs`, `Reader::accept`). The cause is a key the
directory and the host disagree on, after a key change on one side, or a report the host's key did not seal.

### Step F1: Compare the keys

- **Effect:** READ-ONLY
- **Precondition:** `zones.events.refused.tag` rose.
- **Target proof:** the host whose report was refused, read from the unit's journal
  (`journalctl -u kestrike-reconciler --since '{since}'`): the line
  `tick <n>: report of host <h>: refused (Tag), not verified under the report key the directory holds for that host; ...`,
  which the run prints on the tick that first refuses that host's report
  ([the reconciler guide](../../agents/reconciler.md#refused-reports); the loop is `run` in `crates/kestrike-reconciler/src/run.rs`).
  `<h>` is the host of the directory whose report the loop asked its source for: bytes refused for their tag
  show nothing of who sealed them, so the line names the host whose key failed and no sender. The refusal
  stands for that host until the run prints `tick <n>: report of host <h>: this tick's read of it refused none`;
  a host with a refusal line and no such line behind it in the same run is the target. The status carries
  only the count, which `status.json` prints as `part.events.refused.tag`, and no host. Where the journal
  of the run holds no refusal line, as behind a rotation or under a build that prints none, the target is
  not shown: escalate to `{escalation_owner}` with the alarm record.
- **Action:** first read the unit's state and journal as step 1's Action does, ahead of any read of
  `status.json` in this step and in step F2: where that Action allows no read of `status.json`, make none,
  of it or of any other name in `{state_dir}`, and go where that Action sends. Then compare
  the host's entry in `report_keys` of `{directory_file}` with the key the host derives
  (`TBD - BLOCKS EXECUTION`: no command prints a host's report key, and no step gives a file of a report that the
  host sealed, over which `kestrike-reconciler report` ends 1 with `Tag` where the two keys differ); read the directory's `version` history for a
  key edit. On this tree the reconciler's report source answers `Unreachable` for every host, so no report reaches
  the tag check and `report-forged` cannot fire from the service.
- **Expected invariant:** a refused report leaves in place the last report that the loop accepted from the host. It
  clears the measured gap of that held report, so a nomination in it ends no owner until the host's next accepted
  report ([the reconciler guide](../../agents/reconciler.md#a-tick-that-runs-over)).
- **Timeout:** none.
- **Deviation:** the keys agree: treat the report as forged; escalate to `{escalation_security}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the directory versions, the alarm record of `report-forged`, and the journal's refusal line
  for the host with the closing line where the run printed one.

### Step F2: Correct the directory key

- **Effect:** REVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step F1 found the directory's key stale; `{approver}` agrees.
- **Target proof:** the host number and its current key from `{key_custodian}`, and the proof
  [editing the directory file](README.md#editing-the-directory-file) asks.
- **Action:** `TBD - BLOCKS EXECUTION` while step F1 cannot compare the keys. Once it can: write the host's key into
  `report_keys` as [editing the directory file](README.md#editing-the-directory-file) states. The loop forgets the
  report state of each host whose report key changed.
- **Expected invariant:** the host's next report is accepted, and its second accepted report takes the host out
  of the count `zones.hosts.silent` and, beside a running instance, gives it a live verdict on the same tick. On
  the key change the loop forgets the host's report state and ends its run of refused reports (`admit` in
  `failover/zone_loop/observe.rs`). The first report the loop accepts after that sets the host's baseline, and
  the next one that advances its sequence stamps the advance (`ReportMemory::advance` in
  `failover/zone_loop/evidence.rs`). A host with no advance counts silent (`ZoneLoop::tick` in
  `failover/zone_loop/mod.rs`) and has no live verdict: short of `retired`, beside an instance the listing shows
  running with its checks not impaired, it reads unknown, and from the stamp on it reads live (`host_evidence`
  in `failover/zone_loop/evidence.rs`). The loop forgets the host's state on the tick that admits the new
  directory version, which `directory_version` in `status.json` shows, so from that tick to the stamp the host
  does not read live. `status.json` gives the verdicts as counts of the zone (`verdicts`), not by host. The
  reading that shows this host's acceptance: on a tick at the new `directory_version` whose
  `complete.instances` reads true, `live` under `verdicts` equals the number of hosts of this zone that
  `{directory_file}` lists short of `retired`, so every such host, this one included, reads live. Where another
  host of the zone does not read live, the counts cannot single this host out: `unknown` falling by one and
  `live` rising by one inside the timeout agrees with the acceptance and does not prove it, since another host's
  verdict can move on the same ticks, and the record states the acceptance as not read.
  `zones.events.refused.tag` stands still. `status.json` prints it and `zones.hosts.silent` as
  `part.events.refused.tag` and `part.hosts.silent`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)): read both on the documents of
  this step, and record them beside the `verdicts` reading.
- **Timeout:** from the edit's end, two report periods for a new refusal to count and three for the acceptance to
  show, 20 s and 30 s at a report period of 10 s, since the first accepted report after the key change sets the
  baseline alone and can come a tick late.
- **Deviation:** the report refused again: escalate to `{escalation_security}`. The edit itself refused: take
  [the repair of a refused edit](README.md#the-repair-of-a-refused-edit) under the same `{directory_lock}`, to that
  repair's own end.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** the previous key at a raised version.
- **Evidence:** both persons, both version numbers and a SHA-256 of each key, never the key, and
  `directory_version`, `complete.instances` and `verdicts` of the tick read for the acceptance, beside the
  number of this zone's hosts the file lists short of `retired`.
