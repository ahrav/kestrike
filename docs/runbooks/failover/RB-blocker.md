# RB-blocker: a shard whose recovery is blocked

| Row | Content |
| --- | --- |
| Owner | `{runbook_owner}` |
| Revision | 281 |
| Status | DRAFT |
| Outcome | The operator knows which check holds the shard, the hold ends by the event the code names for it, or the procedure ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the volume retained. For a host that serves below the record's tenure, the stale process stops serving or the procedure ends at its blocked stop; for an owner that no rollback restarts, the shard serves on its own host on the earlier build, or the procedure ends at step B1's blocked shell or restart or at its escalation; for a host that suspects itself, the reach of the suspicion is read and the network repair is escalated. For a tenure withdrawn on an unverified registrant, the poll's judgment is watched to one of its three ends, or the wait is escalated at its timeout. For a tenure withdrawn with no flip request and no hold, the operator knows how the tenure ended: a retirement request, a later tenure, the next incarnation's restart, or a stop, which only a planned transfer brings: its commit, or a stop request that finds it outstanding. For a lost owner whose standby cannot gather a quorum, the operator knows the premise the loop read, and the return of the standby's probers is escalated. For a held owner whose volume's stored format this build refuses, the refusal and its reach are read; a volume another build formatted (`foreign-format`) on a shard of shared reach is retired to the spare through [RB-retirement](RB-retirement.md) exit B, unless [step M1](#step-m1-recognise-the-refusal) holds its request, which is then escalated; every other refusal is escalated, with the volume retained and unchanged. For a single-reach open that ends parked `other-device` or `blank-device`, or held `format-mismatch`, the operator retains both root slots (on an atomic area the whole root area, the device's first 32,768 bytes) and the shard record and escalates to `{escalation_owner}` with the owner entry and the shard record item, and for `format-mismatch` also with the device's persistence unit where read and the `build.digest` of the last report in which an entry read `serving` for the volume, which names the last serving build only behind step M1's check that the two digests are equal. The record's label prints in the `label:` line of `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)), by its state and its format ID in hexadecimal; the retained bytes' root format IDs print in the `roots:` line of `kestrike-inspect --image`, as [the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one) states. For an owner that parked behind a warm load that ended short of `Live` at start after start, the operator knows which end the reads show and whether its shard record names a standby, and the rerun of the parked owner ends at its act marked `TBD - BLOCKS EXECUTION` or at an escalation, with the volume retained and the checkpoint named, unless a start's own cold fallback cleared it. |
| Applies to / excludes | A restart or takeover that refused and holds or parks, a tenure withdrawn on an unverified registrant, a lost owner whose standby cannot gather a quorum, a tenure withdrawn with no flip request and no hold under a foreign registrant label or under an attachment listing that reads `foreign` or `duplicate`, a shard the reconciler reads blocked, a single-reach shard whose owner's host does not answer, a stopped takeover, a held owner on a live host, an owner parked behind a warm load that held at every start, a held owner whose volume's stored format this build refuses, an owner that stalls while its health bit reads true, an owner that no rollback restarts, a host that serves below the record's tenure and a host that suspects itself. Excludes a device hold or an impaired volume ([RB-hold-device](RB-hold-device.md)), a retirement request ([RB-retirement](RB-retirement.md)) and a write of unknown outcome ([RB-unknown-write](RB-unknown-write.md)). It also applies to a parked owner over a single-reach device whose entry reads `entries.metadata` `other-device` or `blank-device` ([the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one)). `device-refused` (ticket) reads the label on the parked entry and enters through [the recovery route guide](RB-route-recovery.md#decision-table); at `E > 0` a held or parked owner entry at the record's tenure on a fresh owner report classes its shard blocked where the shard's state fixes no class and the loop does not read the owner lost (step 1's Action states the order), so `shard-blocked` can ticket it through step 1 as well. One such entry is the exception: the entry of a restart held on a bump that was not sent ([A restart held on a store error](#a-restart-held-on-a-store-error)) gives its shard no class, so the shard reads `silent` unless its state, a lost owner or a successor's entry fixes another class, and `hold-store` is its page. |
| Entry conditions | One of the entry points below, or a shard that a step or a section of this runbook or of another guide sent to step 1. |
| Global abort | A step would release a hold, retire a volume, create one or format one: the first three are steps of [RB-correlated-hold](RB-correlated-hold.md) and [RB-retirement](RB-retirement.md), under their approvals, and no procedure formats a volume. |
| Required access | `{report_viewer}`; read access to `{state_dir}` on `{reconciler_host}`; `{store_read_role}` for the records of `{store_table}`; `{ec2_read_role}` for the volume reads of step 1's deviation and the instance and volume reads of step I1, and `{instance_control}` for the end of an instance by the first way on of [a single-reach device](#a-single-reach-device-that-is-not-the-recorded-one); `{config}` (the zone's `replacements_inflight_max`, for the bound of step M3). For the clock probe of [a planned restart held on the next start's composition](#a-planned-restart-held-on-the-next-starts-composition): a shell on the owner's host as the user the serving owner's process runs under, the `kestrike-inspect` file of the serving build, and the two clock paths, the scale, the read attempts, the suspend-bracket limit and the maximum uncertainty that the serving owner runs under; that shell and the read of those values from a running owner are `TBD - BLOCKS EXECUTION`. For the open line that step K1, [the line check](#a-record-read-failed-or-a-host-local-refusal) and the `window` park of [a single-reach sequence](#a-single-reach-sequence-that-refused) read: on a lab build, a shell on the owner's host as the user its supervisor runs under; on every other build that read is `TBD - BLOCKS EXECUTION`. For step B1: on a lab build, a shell on the owner's host as a user who may rename a file in the directory of the executable that the host's owner units start, with the earlier artifact's owner executable on that host; on every other build that shell is `TBD - BLOCKS EXECUTION`. The decoder `kestrike-record`, for each store record that this runbook decodes: built from `main`'s head and put on `PATH` as [reading a store record](README.md#reading-a-store-record) states, on a host that holds the native SPDK install the crate links. A host with no such install runs a copy of that build where it holds the shared libraries that section names; on a host that lacks one the read stops, as that section states. |
| Decision authority | `{oncall}` for the read-only steps; `{oncall}` and `{approver}` for the stop of an owner process, for the earlier build in the file that a host's owner units start (step B1), for the retirement of a refused volume (step M3) and for the exit from an unheld reservation (step U2), which [RB-retirement](RB-retirement.md#step-6-exit-b-declare-the-loss) carries under its own approvals; `{escalation_owner}` and `{approver}` for either way on of [a single-reach device](#a-single-reach-device-that-is-not-the-recorded-one), of which the second reads `TBD - BLOCKS EXECUTION`, and the first as well in a build whose gate is closed. |
| Highest effect and overlays | IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED among the classified steps (the stop of an owner process, steps T2 and V2, can move the process's shard and each other shard its host owns that names a standby on another host and that the host's unhealthy heartbeat leaves out, and no step returns a committed takeover; the retirement of a refused volume, step M3, and the exit from an unheld reservation, step U2, discard the volume's cached objects for good) and for the two ways on of [a single-reach device](#a-single-reach-device-that-is-not-the-recorded-one), which end an instance or zero a disk's root area; the rerun of a parked owner, step P1, is the stop of an owner process and spends one more epoch and one more fence of every coverage page at the start behind it, which no step returns, and that start's own cold fallback can clear the checkpoint and lose the warm set; the effects of steps X2 and N2 read `TBD - BLOCKS EXECUTION` |
| Execution ownership | `{oncall}` executes; `{approver}` observes the stop steps (T2, V2 and P1) and step B1, agrees to either way on of [a single-reach device](#a-single-reach-device-that-is-not-the-recorded-one) on the same proofs, and accepts the loss of steps M3 and U2. |
| Verification | Read on the owner entry of step 2, since a parked owner's shard row can read `Protected` with no blocker. A path that recovers: the entry no longer reads the refusal or withdrawal step 2 read, and the owner the shard record names passes [the serving check](README.md#the-serving-check). Read both once more on the thirtieth status behind the first that counts no blocked shard, or later: `shard-blocked` raises no second ticket for a shard that is blocked again ahead of it. For a stall, `entries.served` also rises over `{stall_window}`. A path that ends at an act marked `TBD - BLOCKS EXECUTION` or at an escalation, in a step or in a section's text: the entry still reads the check or withdrawal step 2 read, or the stalled counters of step T1, the shard record and the volume record read as before, and the escalation is acknowledged. Step 1's exits that read no owner entry: beside an alarm that names no shard, the alarm record and both documents' records, or the one document's record with the record that no document that differs from it was read inside the window; for a named shard with no row, the record of the shard, of what named it and of the document, and for a shard sent on an owner entry of the step or section that sent it and of the entry as it was read there; for a referred shard whose record is not read, the entry and the row; for a row that stays `LossUnconfirmed`, the row and the volume's state and status; for the blocker `LossUnconfirmed` that stays, the row, the counts under `verdicts` and the documents read; for a row whose `state` read `LossUnconfirmed` and that has no route by its next document, both rows read, or the row read and the next document's record where that document holds no row of the shard, and the volume's state and status where the next row reads `Protected` or `Initial`; for a row's wait that ended with no new document, the row, the last document's record and the record that no document that differs from it was read inside the window; and for each of them the escalation is acknowledged. An exit of step 1 that opens another runbook, or a section or a step of one, goes by that runbook's Verification row. A parked restart that refused `unheld` (step U1): an escalation on a volume record that names another shard than the entry's, or that was not read, is acknowledged with the shard record and with the volume record or the fact that it was not read; an escalation behind a report that lacks the entry is acknowledged with the report that carried the entry and the shard record read again, and no later report owes the entry. A host that serves below the record's tenure (steps V1 and V2): `zones.stale_serving`, read as `part.stale_serving` of `status.json`, no longer counts the pair beside a fresh report of its host, or, beside a document that prints no `part`, the host's entry no longer reads `serving` below the record's tenure and the escalation of step V1 is acknowledged, and the host part's `health` is read after `RESTART_GRACE_US` has passed since the stop; where step V2 ends at its act marked `TBD - BLOCKS EXECUTION`, the pair still reads as step V1 read it and the escalation is acknowledged. A host that suspects itself (steps N1 and N2): `detector.self_suspect_us`, `detector.peers` and the shard rows whose blocker reads `SelfSuspect` are read, and the escalation to `{escalation_network}` is acknowledged. A tenure withdrawn on an unverified registrant (step L1): the entry reads `entries.flip` true and `retirement-requested` pages, or `entries.ended` reads `deposed` or the entry no longer reads `unverified`, and the owner the shard record names passes the serving check, or the escalation at the timeout is acknowledged. The deposed entry can keep `unverified` with `entries.flip` false: a withdrawn tenure keeps its first cause when a later one requests no flip (`withdraw` in `failover/serving.rs`), and it ends `deposed` on a successor ahead of its cause (`withdrawn` in `host/serve.rs`). A tenure withdrawn with no flip request and no hold (step W1): the entry reads `entries.flip` true and `retirement-requested` pages, or `entries.ended` reads `deposed` or `rerun` and the owner the shard record names passes the serving check, or `entries.ended` reads `stopped`, the shard record is read, and the owner it names, this host behind a stop request or another host behind a committed planned transfer, passes the serving check, or the escalation at the timeout is acknowledged. A lost owner whose standby cannot gather a quorum (steps Q1 and Q2): the shard row no longer reads `QuorumUnreachable`, or the escalation is acknowledged. A held owner whose volume's stored format this build refuses (steps M1 to M3): where step M3 served a `foreign-format` request, the shard record names the spare active at the next generation, the refused volume reads retired, and the spare's owner passes the serving check; where a `foreign-format` request stands unserved, at the act of [RB-retirement step 6](RB-retirement.md#step-6-exit-b-declare-the-loss) marked `TBD - BLOCKS EXECUTION` or at an escalation of step M1, the entry still reads `foreign-format` with an `entries.serving` state other than `withdrawn` or `closed`, and `entries.ended` `retire` where the incarnation's end is published, the shard row reads `RetirementRequested`, the shard record names the same active volume, and the escalation is acknowledged; for every other refusal, a `foreign-format` entry that held and a `slot-unreadable` entry included, the owner entry still reads the refusal step M1 read, the shard record names the same active volume, and the escalation is acknowledged. Step I1: the row, the shard record and the instance's state as read, with the escalation acknowledged where the step escalates. An owner parked behind a warm load that held at every start (step P1): the entry of the owner the shard record names reads `serving` on a later host report, behind the rerun or behind a successor's takeover; or the start behind the rerun cleared the checkpoint by its own cold fallback, the shard record names none, and the entry of the start behind it reads `serving` with the warm set recorded as lost; or the owner parked again, or the rerun stands at its act marked `TBD - BLOCKS EXECUTION`, the shard record names the checkpoint, the cut and the ancestry step P1 read, and the escalation is acknowledged with the entry, where the host's reports carry one, and the record item as read. |
| Escalation | `{escalation_owner}`; `{escalation_network}` for a host that suspects itself and for an owner's lost port; `{escalation_store}` for a restart held on a store error (step S1) and for a fresh acquisition's `confirm` of store class `log` ([a fresh acquisition that refused with no retirement request](#a-fresh-acquisition-that-refused-with-no-retirement-request)). |
| Entry points | `shard-blocked` and `recovery-stuck` (ticket, this slug); `shard-recovering` (ticket, this slug), which counts a zone and names no shard, through [A shard that stays recovering](#a-shard-that-stays-recovering); `fresh-refused`, `owner-stalled`, `owner-ended-fault`, `metadata-unsupported` and `first-format-held` (ticket, this slug), each as its sentence below states; `record-uncompletable` (page, this slug), which fires on a parked entry of kind `restart` whose check reads `named` or `coverage`, the entry of a shared-reach restart that refused its shard record's named checkpoint or page cap and, since an entry states no reach, the parked refusal of a single-reach restart under either label as well, enters at step 2 with that entry, and step 3's table sends a single-reach entry to [a single-reach sequence that refused](#a-single-reach-sequence-that-refused) and a shared-reach one to [the section on a record that no host can complete on](#a-record-that-no-host-can-complete-on), a `coverage` entry by way of the coverage section; `stale-serving` and `self-suspect-host` (page, through the ownership and network guides); `moved-unserved` (page, through the standby-capacity guide), by the section that the owner entry's state names; `registrant-foreign` with `entries.withdrawal` `unverified` (page) and `withdrawn-unverified` (ticket), through the ownership guide; `registrant-foreign` with `entries.flip` false and `entries.withdrawal` `recorded-holder` or `unheld` (page), through the ownership guide, to the recorded-holder section (step R1) and the nobody-holding section (step U1); `registrant-foreign` with `entries.flip` false and any other withdrawal that holds nothing (page), through the ownership guide; `enumeration-foreign` with `entries.flip` false (page), through the ownership guide, by its `entries.withdrawal` as the three `registrant-foreign` entries before it; `hold-no-holder` and `hold-no-holder-serving` (page, `RB-hold-no-holder`); `hold-store` (page, `RB-hold-store`); `suffix-only` (page, `RB-suffix-only`); `quorum-unreachable` (page, `RB-quorum-unreachable`); `shard-blocked` with an owner entry that reads `entries.metadata` `foreign-format`, `unsupported`, `format-mismatch` or `slot-unreadable`, that entry read on a host report in another phase with no alarm (but for `unsupported` in phase `recovering` or `withdrawn`, which `metadata-unsupported` tickets under this slug), the blocker `RetirementRequested` beside an owner entry of `foreign-format`, and `shard-blocked` or `load-refused` with an owner entry that reads `entries.metadata` `unloadable` and `entries.load_refusal` `stale-write` on a volume an earlier build formatted or on a volume whose last serving build's `recovery block` version cannot be read, through the recovery guide (slug `RB-unsupported-volume`, which no row names: no row reads `foreign-format` or `slot-unreadable`, `metadata-unsupported` names this slug, and `load-refused` names the recovery guide); `owner-ended-fault` (ticket, this slug), which fires on an owner entry that reads `entries.ended` `fault` (step 3 routes it to step M1), and which opens [An owner that ended by a fault or a signal](#an-owner-that-ended-by-a-fault-or-a-signal) where that entry reads `serving`; the blocker `RecordedHolderHold` in `status.json`; the blocker `RestartHeld` in `status.json` (a restart held after a bump whose reply is unknown, whose diagnostic entry reads store `unknown`: step 3 routes it to [RB-unknown-write](RB-unknown-write.md)). `fresh-refused` (ticket, this slug) enters at step 2 with the entry it fired on, and step 3's table routes that entry in its order: to [RB-unknown-write](RB-unknown-write.md) where its store reads `unknown`, to [a single-reach sequence that refused](#a-single-reach-sequence-that-refused) beside a shard record of single reach, and otherwise to the section on a fresh acquisition that refused with no retirement request. The row reads no reach and no store class: it fires on three consecutive reports of an entry that reads kind `fresh`, outcome `refused` and `next` `stop` (a fresh refusal reads `next` `restart` only beside a record whose `E` is above 0), so a refusal that a rerun cures inside three reports raises nothing. The row reads the entry the report contract carries. The host code builds that entry in the final status of a fresh acquisition that refuses with no retirement request and reruns (`fresh_rerun_status` in `host/recover.rs`), and the supervisor that hands such a status to a host agent ships on no tree, so the row fires in no deployment until a build seals it ([RB-activation step 5](RB-activation.md#step-5-operator-commands-exist-for-the-gated-steps)). A fresh acquisition that refused and parks over a shard record of single reach publishes such an entry too (`single_refused_status` in `host/incarnation.rs`). `owner-stalled` (ticket, this slug) opens the stall section (steps T1 and T2): it fires on six consecutive reports of one tenure whose `entries.served` shows no rise behind a baseline report, on an entry that reads role `owner` and phase `serving`. The row also fires on an idle owner, and step T1 tells the two apart and keeps an idle owner's ticket open while the flat run lasts; its window is an assumed number of the alarm catalog ([RB-activation step 5](RB-activation.md#step-5-operator-commands-exist-for-the-gated-steps)). An owner entry that reads `entries.metadata` `other-device` or `blank-device`, which `device-refused` tickets where it is parked and refused ([RB-route-recovery](RB-route-recovery.md#decision-table)): from that ticket, or read by hand on a host report, it enters at [the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one); parked at `E > 0`, it can count in `shard-blocked`, which enters at step 1, and step 3 routes it to that section. An entry that reads `entries.recovery.kind` `fresh`, `entries.recovery.check` `confirm` and `entries.recovery.store` `log`, which no alarm row reads: read by hand on a host report, or sent by [RB-unknown-write](RB-unknown-write.md) step 1 behind an alarm that this entry superseded, it enters at step 3, whose table reads the shard record's reach and `entries.recovery.next` ahead of the kind: on a shard of shared reach with `next` `stop` or `restart` it reaches [the section on a fresh acquisition that refused with no retirement request](#a-fresh-acquisition-that-refused-with-no-retirement-request), whose `log` branch escalates to `{escalation_store}`; beside a shard record of single reach it reaches [the single-reach sequence](#a-single-reach-sequence-that-refused), and with `next` `flip` it reaches [RB-retirement](RB-retirement.md). |
| Evidence | The host report entries, the `status.json` rows and the shard record read, and for the parked restart of step U1 the volume record read, in `{evidence_store}`. |

The recorded-holder exits below rest on the restart's lineage arm (`failover/restart.rs`, `Check::Lineage`). The
index entries of this file anchor `pub enum Lineage`: `check` refuses the index when the symbol is renamed or
removed, and once a rehearsal records the action digests, a change of `failover/restart.rs` reads them STALE.

An alarm confers no authority: a page here licenses no takeover, no replacement and no hold release.

## What the code does

A restart refusal requests a retirement, holds, or does neither (`fn disposition` in `failover/restart.rs`):

- A **hold** (`next = hold`) retains the volume and issues no record write after it; the host ends the process
  `Exit::Held`, except for `Unheld` and some coverage refusals, which park (`host/recover.rs`). It ends by a rerun
  after the fault cleared, by the named standby's takeover, by the fresh-host attach to the retained volume, or by
  a replacement on control-plane evidence of actual volume loss (DEVICE-FAILURE-HOLD). While a restart holds
  (`Exit::Held`) and the shard record names a standby on another host, the host's health bit reads false, so the
  standby's detector reads a declared failure and can take the shard over once (HOST-HEALTH in `host/agent.rs`). A bring-up whose
  warm load ended short of `Live` holds the same way, and its process ends and is rerun, while the shard record
  counts fewer than five attempts past its manifest; at five or more
  that end parks, unless its cold fallback attempted a drop (`HELD_WARM_ENDS` in `host/fallback.rs`), and
  [a warm load that holds at every start](#a-warm-load-that-holds-at-every-start) states the figure and how the
  park ends.
- A **park** (`Exit::Retire`, `Exit::Refused`, `Exit::Retired`) keeps the process running with no device,
  rereading its role; it leaves when a role read returns a role other than the one it waits in and other than
  the retired role (`Rerun::RoleChanged`), when a role read fails on a withdrawn store client
  (`Rerun::Records`), when a role read unwinds (`Rerun::Unwound`) or on a stop request (`host/exit.rs`); a role
  read that fails on a usable store client keeps it. A park
  that took a parked status for another shard's name on its volume's record leaves in one more way: at
  its first role read that returns both records with a volume record that names this shard or none, whatever
  role that read returns (`Rerun::RoleChanged`). These parks publish a parked status (ONE-EXIT in
  `host/incarnation.rs`): a park behind a served
  tenure, a park on a request to retire of a fresh acquisition or of a bring-up short of `Live`, the park of a
  restart refused for want of a holder (`unheld_status` in `host/recover.rs`), and a park
  whose role read, the incarnation's or the park's own first, returned a volume record that names another
  shard while the shard record names this host owner and that volume active
  ([RB-handoff](RB-handoff.md#an-active-volume-whose-record-names-another-shard) gives that case's reads and
  its act). Every other park publishes none. A parked
  process reads to the host's health bit as [the health bit of a host](#the-health-bit-of-a-host) states for a
  row of phase `Parked`, and the park of a restart refused for want of a holder is no exception: a `Parked`
  status stands aside from the silent state only while the agent's receipt of it is fresh, and past that the
  role's silence clock decides. A park that
  publishes no parked status leaves its `Starting` status with the agent, which reads silent by that clock alone.
  The agent judges so the process of the shard record's active volume, and no other.
  The park of a warm load that held at every start publishes none. Behind a load that ended `unloadable` the agent
  keeps the held final status the bring-up handed over, which holds the bit false at any age where the record names
  a standby on another host; behind every other end the bit reads by the last status the agent kept ahead of the
  park, as [a warm load that holds at every start](#a-warm-load-that-holds-at-every-start) states.
  A restart sequence can park on `Exit::Retire` without
  publishing another status after `Starting`, and the standby can receive a nomination on the failure that the
  false bit declares. A fresh acquisition or a
  bring-up short of `Live` that parks on `Exit::Retire` offers `Parked` labelled `retire`, with the entry of its
  request, as its park begins and ahead of each of its waits: a fresh acquisition's entry names no
  tenure, and a bring-up's names its own. An agent's receipt of that status at most `STALE_US` old sets this row
  aside from silence by the same rule, and another role of the host can still read the host unhealthy. A report
  carries that entry only while the agent's last receipt of the
  status is within `STALE_US`, no later status of the volume has replaced it and the entry fits under the cap of 128
  entries, so a report without the entry does not show that the park ended. The restart's park on that exit supplies
  no entry for its request: its incarnation hands the
  request to the caller of the driver, which has no effect on the host's health, and the command that reads a kept handover is `TBD - BLOCKS EXECUTION`. For
  either retirement request, make
  [the target check](RB-retirement.md#step-1-confirm-the-request) without waiting for an entry.
  A restart parked on a shard record that no host can complete on publishes a parked status with the entry of
  its refusal every status period, so the rule above on a `Parked` status at most `STALE_US` old holds its host's
  health bit true while the park publishes; that park also leaves at a read of the restart role over a record
  that passes the checks of `completable` in `failover/restart.rs`
  ([A record that no host can complete on](#a-record-that-no-host-can-complete-on)).
- A **stop** (`next = stop`) carries no recovery hint: `Records`, `Deposed`, `Fresh`, `SuffixOnly` and the
  host-local refusals but `Retained`.

A takeover refusal never reads `next = hold`: it reads `next = restart` if its check is `Check::Restart` or the
refusal carries a recovery target. Otherwise (`takeover::Next::Stop`), the standby wait records the `takeover`
attempt it started as `refused`, with its check and `next = stop`, and waits again. The standby status of the
wait's next role read carries that attempt's recovery part at the tenure of the nomination's target (`standing` in
`host/recover.rs`) where that read returns `Standby`, `Unnamed` or `Retired`: a role read that fails publishes no
new status, and one that returns `Restart` or `Fresh` ends the wait as a rerun (`Rerun::RoleChanged`) with no
standby status. Where the publication sees three or more completed checks of the host-local record in a row refused, a recorded standby's status carries that refusal in the attempt's place, with check `local`, a null tenure and no count ([a host-local refusal](#a-record-read-failed-or-a-host-local-refusal)). The attempt counts toward `entries.recovery.attempts` if a later host report includes a
tenure's owner entry or a final held entry (a held restart's diagnostic entry or the entry from a held load's final
status), in either case built from the same process's recovery status for this volume.

A serving owner's entry carries three counts of its tenure beside `entries.tenure`: `entries.served`, the reads
that completed; `entries.missed`, the answers of missing it sent; and `entries.evicted`, the objects that its
storage's maintenance evicted. Each count starts from zero with the tenure and only rises within it, so a reader
takes the difference of two entries of one `entries.tenure`, and a count below the last one read belongs to a new
tenure. Two readings matter. Where `entries.missed` rises while `entries.evicted` stands still, the keys were
never stored here, or an earlier tenure held them and this one started without them (`entries.retention`,
`entries.metadata`), or an INVALIDATE or the expiry sweep removed them, or the owner withholds its reads
(`entries.withheld`). Where both rise, the volume can be too small: a stream of keys asked for once reads the
same. A repeated request's repeated answer counts in `entries.missed` again, a GET whose first extent names
another key counts there, and a GET of an expired object that the sweep has not yet removed is answered
`Expired`, which a client takes as a miss and which moves neither count. A GET that ends with
another status than missing moves neither count. A fourth count, `entries.reports_late`, holds the Reports of the
serving authority that a deadline pass of the owner's thread found past their deadline in the tenure; a stall of
that thread counts a Report that the device answered in time.

### The health bit of a host

The host agent sets the health bit of the host's heartbeat from the statuses it holds and the shard records of
its last accepted sync (HOST-HEALTH, `Agent::healthy` in `host/agent.rs`). The bit is host-wide. It reads false
while the last synced record of one shard names this host owner and a standby on another host, and the process of
that record's active volume is in one of three states:

- **held:** its last status reads the phase `Held`, or carries the exit label `Held` in a phase other than
  `Serving`. A status whose own entry carries the withdrawal label `suspend` neither starts nor ends this state. An
  entry is the status's own where it names the status's volume and shard and its tenure and role fit the status's
  tenure and phase (`Agent::own_entry`);
- **silent:** the silence clock of its status row is more than `RESTART_GRACE_US` (60 s) old. A row of phase
  `Parked` or `Closing` stands aside from this state while the agent's own receipt of that row is at most
  `STALE_US` (3 s) old;
- **unreported:** the agent holds no status for this `(shard, volume)` role, and the role's wait for one is more than
  `RESTART_GRACE_US` old. The wait counts from the first sync in the role's current run of consecutive mentions, or
  from the silence clock of a row that a status of another shard replaced.

**The silence clock** is one time for each status row (`Received::since`, set in `Agent::receive`). A status that
renews the clock sets it to the agent's receipt of that status. `Agent::renews` decides which does: a `Serving`
status that names a tenure renews the clock, and so does every other status, a `Starting` one only as the first
status the agent takes of its incarnation, until the role's count of starts has turned the clock. The agent counts
a start (`Agent::count`) at the first status it takes of an incarnation while its last sync names this host owner
of the shard with that volume active, and at a sync that newly names the host so it counts the volume's newest
incarnation at that sync's time. It keeps the time of the first start it counts. The count turns the clock at the
first status of a third or later start that the agent takes more than `RESTART_GRACE_US` behind that first start
(`turned`). From that status on the row's clock reads the time of the first counted start, whichever status
renewed it before, and no status renews it but a `Serving` one that names a tenure. So the 60 s of the silent
state run from the last status that renewed the clock while the count has not turned, and from the first counted
start once it has: behind a turned count a process reads silent as soon as its row is no fresh `Parked` or
`Closing` one. A `Serving` status that names a tenure ends the count, and so does a sync that names another owner
or another active volume for the shard. The agent keeps the count in memory, so an agent that restarts counts
anew. It also dates the silence of an owner that gives it no status from its own first sync, so an agent that
starts again more often than each `RESTART_GRACE_US` (60 s) keeps the bit true beside an owner that is gone. No
standby is nominated then, for as long as it goes on: a person gets the ticket `shard-silent` and the page
`shard-unserved`. Read the journal of that host's agent beside the owner's, and end what stops the agent. An
owner that reaches one `Serving` status in each start and ends again does the same with an agent that never
restarts: each such status ends the count, no standby is nominated, and the shard serves for the part of each start
that its reports show. End the owner's fault by its last line. Give no `Handoff` for it: the gate refuses one
`owner-not-serving` on each report without a serving entry of the shard, and one that lands on a report with such an
entry is admitted, asks an owner that has ended again by then, and halts the zone's gate `progress-unverified` past
`{wave_progress_us}` ([RB-handoff](RB-handoff.md) step 3). The owner's process has to stay down for longer than 60 s
behind its last status before the bit reads false and the standby takes the shard over
([step T2](#step-t2-stop-the-stalled-owner-process) states that stop, and what blocks it on this tree).

**The takeover mark** keeps one role out of all three states (`took_over`, set in `Agent::sync` and read in
`Agent::healthy`). The agent marks a role at the sync that first names this host owner of the shard with that
volume active, where it holds a nomination that it sent to its own standby process for the shard and whose target
reads the generation of the synced record and exactly one attempt below its `E`. The agent reads the record and
no result of a write. A takeover at the host's own nomination leaves such a record, and so does the owner's
planned transfer to this host where it commits behind such a nomination, so the agent marks both. A takeover
whose record a restart's bump raised once more ahead of that sync reads two attempts above the nomination and
takes no mark, and neither does a role gained with no sent nomination of that tenure, as that of a planned
transfer's target that sent none: the agent judges each of them as any owner. The mark ends at a `Serving` status
of the volume that names a tenure, at a sync that names another owner or another active volume for the shard, and
with the agent, which keeps it in memory.

### Step 1: Find the blocked shard

- **Effect:** READ-ONLY
- **Precondition:** an entry point fired, an entry point's report entry was read by hand, or a step or a section of this
  runbook or of another guide sent a shard to step 1.
- **Target proof:** the shard number from the alarm's series, the `status.json` row, or the report entry's
  `entries.shard`. Where the alarm's series names a zone, as that of `shard-blocked` does, the document's `zone` is
  that zone: such an alarm counts over a zone and names no shard. The document prints no writer: it is held to the
  alarm's zone alone, and where more than one reconciler has published for the zone it is not shown to be the
  document of the writer whose statuses the alarm counted.
- **Action:** list every row of `status.json` whose `class` reads `Blocked`, from one read of the whole document
  ([reading the reconciler status](README.md#reading-the-reconciler-status) gives the command), and record beside
  the list that document's `format`, `zone`, `tick` and `observed_at_us`. That one read also gives each row's
  state and each row this step reads outside the list: no second read supplies them, since a second read can meet
  the next tick's document. A row's `class` is the class its tick
  counted for the shard, so the list names every shard that tick counted as blocked, not only the one an entry
  point named. `shard-blocked` counts a zone: while one shard of the zone reads `Blocked` a second one fires nothing on that row, so take the list again from each document read under a standing firing. The row fires on the third status in a row that counts a blocked shard and again only once 30 statuses in a row have counted none (`again` of the row in `failover/report/alarms.json`), so a second shard that turns `Blocked` meanwhile raises no ticket of its own: read every row of the list at each visit, not the first one alone, and of the other rows `shard-unserved` still pages for a second blocked shard that nobody serves, since `zones.events.begun.unserved` rises for each shard that passes its bound while another shard's alarm stands ([RB-shard-unserved](RB-shard-unserved.md)). Hold the document's time and the alarm's time as counts of whole seconds since the Unix epoch,
  which read the same in every time zone, and record each count with its time in UTC. `observed_at_us` counts
  microseconds since that epoch, and `jq -r '.tick, (.observed_at_us / 1000000 | floor, todate)'` prints a
  document's `tick`, its whole seconds and its time in UTC, a line each. Take those lines from the one read
  that gives the list, by giving that read's kept output to the `jq` line, since a second read can meet a
  later tick's document. The alarm's time is the evaluator's receive time for what the alarm fired on, read
  on the evaluator's receive clock: the reference firing (`Fired` of the reference evaluator in
  `failover/report/alarm_tests/mod.rs`) holds it as `at_us`, a count of microseconds. What a deployed pager or
  ticket shows for that time, and from which epoch its evaluator counts, is unconfirmed. Take a time the page
  or the ticket prints as the alarm's only where the alarm record names it as the evaluator's receive time,
  with its unit and epoch or with its date, its second and its offset from UTC, and bring it to whole seconds
  since the Unix epoch. A receive time counted from another epoch than the Unix epoch is brought there only
  where the alarm record states that epoch as a date, a second and an offset from UTC: a count from an
  evaluator's start or from an epoch that is named and not dated has no conversion. A time of another event,
  as a ticket's creation or a page's delivery, a time that names no second, a time whose epoch or offset is
  not stated and a receive time with no conversion are not the alarm's time: record each as it was printed,
  with what printed it. Such a time beside a receive time that the rule takes changes nothing: the receive
  time is the alarm's. Where the page and the ticket print no time that the rule takes, record that the
  alarm's time is unread, and label nothing. Where
  the document's whole seconds read above the alarm's, label
  the list as later: a shard
  can have left the class or joined it since the firing. The two times are read on two clocks, the reconciler
  host's wall clock and the evaluator's receive clock, so the comparison orders the list against the firing in
  neither direction: a list with no label is not shown to be the firing tick's, and a labelled list is not shown
  to be a later tick's. A document whose `format` reads below 4 prints no `class`: its list is every row whose
  state is one that the builder classes `Blocked` whatever the owner's entry reads, `RetirementRequested`,
  `VolumeImpaired` or `LossUnconfirmed` (`ShardState::class` in `zone_loop/status.rs`), by that one rule on each
  document of such a format that this step reads, whether or not an entry point, a report entry, a step or a
  guide named a shard. A `ReplacementHeld` row is not in that list: it keeps the pass it has where something
  named its shard, and ends no search for a blocked shard.
  An empty list does not show that no owner is parked: the reconciler of this tree reads no host report
  ([reading a host report](README.md#reading-a-host-report)), so no owner entry gives a row its class. The shard
  of an owner that holds or parks then reads `Silent` where its state fixes no other class (`Fresh` where the loop reads the owner's host lost, as it reads a host the directory lists retired in the document's zone, or `Blocked` under the row of a lost owner that this step's Deviation names), and
  that owner's report entry is the read. A shard of the directory the loop last admitted that the tick could not
  read prints the state `Unobserved` and reads `Silent`, so the list does not hold it, whatever the shard read on
  an earlier tick. A document holds no row of a shard outside that directory, and no row at all while the run has
  admitted no directory. The list holds each
  listed row whole. Where an entry point, or a step or a guide that sends this procedure to step 1 for a shard,
  named a shard the list lacks, read that shard's row as well, from the same read.
  Where the document holds no row of a named shard, this exit comes first for every named shard, one that a step
  or a section of another guide sent on an owner entry among them: record the shard, what
  named it and the document's `format`, `zone`, `tick` and `observed_at_us`, and for a shard sent on an owner
  entry also the step or section that sent it and the entry as it was read there, give the shard no state and no
  class, take no other row in its place, escalate to `{escalation_owner}` with that record, and end that shard's
  pass: the shard goes to no other step on a guess.
  On each row read `state`, `blocker`, `target`. Take each listed row, and
  each row read outside the list, through the Deviation and, where it does not end the row's pass, through steps 2
  and 3, one shard at a time: a branch that stops or opens another runbook ends that shard's pass and no
  other's. Where a step of another guide sends back to step 1 a shard that this procedure opened that guide
  for, or a step or a section of this runbook sends a shard back to step 1, the return resumes that shard's pass
  and starts none for another row: read that shard's row again, from
  one read of the whole document, recorded with its `tick` and `observed_at_us`; a row of that read whose pass
  this investigation already took to its end, and that reads as it did then, is recorded as taken. A shard that a
  step or a section of another guide sent to step 1 on an owner entry which that step or section read takes the
  branch of its row's state, with one
  exception. The branch that would open the guide whose step or section sent the shard is not taken while the
  shard record
  ([reading a store record](README.md#reading-a-store-record)) still names the owner, the active volume and the
  tenure of that entry: the shard then goes on through steps 2 and 3, which route the entry, and the checks of
  steps M1 and M2 stand. Where the record names another owner, active volume or tenure than the entry, the shard
  is routed by its row as any other; where the record is not read, escalate to `{escalation_owner}` with the
  entry and the row, and end that shard's pass. A referral that names a branch of this Deviation takes that
  branch, as step D1 of [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold) names the branch of
  `RetirementRequested` for an entry whose `entries.flip` reads true. A `VolumeImpaired` row found from
  the list alone still opens [RB-hold-device](RB-hold-device.md#an-impaired-volume); a row whose pass this
  investigation already took through that guide, and whose row, volume reads and owner entry read as they did
  then, is recorded as taken and opens no guide again: its earlier pass stands.
  The class `blocked` that `shard-blocked` counts holds the states
  `RetirementRequested`, `VolumeImpaired` and `LossUnconfirmed`, the state `Replacing` where its blocker reads
  `NoEligibleHost` (`Builder::class` in `report/status/build.rs`), and, at `E > 0` while the owner's report is fresh,
  an owner entry at the record's tenure, `entries.tenure` `(g, 2E)`, that reads held, parked, hold `held` or
  metadata unloadable (`ShardState::class` in `zone_loop/status.rs`, `entry_class` in `report/status/build.rs`).
  An owner entry with a null tenure or another tenure joins no shard, and its shard reads class `silent`; the
  diagnostic entry of a restart held on a bump whose reply is unknown is the one exception: at `2E` and at
  `2E - 2` its shard reads `blocked` where the shard's state fixes no class, the loop does not read the owner
  lost and the owner's report is fresh, checked in that order (`Builder::class` in `report/status/build.rs`).
  The diagnostic entry of a restart held on a bump that was not sent gives its shard no
  class: the shard reads the class its state fixes, `fresh` for a lost owner, the class of a successor's entry,
  or `silent`, and `hold-store` is its page
  ([A restart held on a store error](#a-restart-held-on-a-store-error)). A record at `E = 0` reads class `fresh` where
  its row's state is `Initial`. A state that the loop finds ahead of that test keeps its own class: an impaired volume
  reads `VolumeImpaired` and `blocked` (`assess` in `zone_loop/plan.rs`). Either way a fresh acquisition that parked
  is shown by its report entry alone.
- **Expected invariant:** one state and at most one blocker per shard (ONE-STATE).
- **Timeout:** none for the reads; for every wait of this step for a next document, a row's or that of an alarm
  that names no shard, the window of the alarm row `status-absent`, 60 s, counted from the read of the last
  document.
- **Deviation:** a hold in neither row nor report: the deploy gate halted `restart-refused` on the shard, its row
  names another blocker, as `CensusFull`, and the owner's last report holds no entry of the shard. The hold can be
  the first-format hold that the loop remembers from an earlier report of that host. Look for an earlier report of
  the host, or a ticket `first-format-held`, whose entry names the record's owner and active volume. Where one
  does, open [the section on it](#a-volume-whose-first-format-is-held-back). Where none does, record the hold as
  unconfirmed and escalate to `{escalation_owner}` with the row, the shard record and the report, with no act on
  the device. State `RetirementRequested`: read the owner entry as step 2 does. An entry that reads
  `entries.metadata` `foreign-format` goes on through step 3 to steps M1 to M3, which serve the request through
  [RB-retirement](RB-retirement.md) only after step M1's build check and step M2's list; every other request
  opens [RB-retirement](RB-retirement.md). A `foreign-format` request whose root version step M1 reads as
  `0x8005`, this build's sealed encoding, or cannot read is never served: step M1 holds it with the volume
  retained and escalates it, and [RB-retirement](RB-retirement.md) takes no exit B for it. State `VolumeImpaired`:
  open [RB-hold-device](RB-hold-device.md#an-impaired-volume). State `ReplacementHeld`: open
  [RB-correlated-hold](RB-correlated-hold.md). State `Replacing`, for a row that something named: open
  that runbook at step A1. With the blocker `NoEligibleHost`, which a shard of
  single reach alone reads: no listed disk fits it, so open
  [step L1 of that runbook](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk).
  State `LossUnconfirmed` beside a shard record whose `reach:` line reads
  `instance` or `attached`, the words `kestrike-record 'shard#<shard>'` prints for single reach
  ([reading a store record](README.md#reading-a-store-record)): go to
  [a single-reach shard whose host does not answer](#a-single-reach-shard-whose-host-does-not-answer), which carries
  the row's pass on; the volume reads of the next branch do not apply to it. State `LossUnconfirmed` beside a record
  of shared reach: the active volume reads lost and the loop
  has not confirmed the loss, beside another impaired or lost volume before its confirmation, or alone in a view
  that is incomplete on the tick, whose run of complete views is below the loss run, on a tick that left a
  shard of the zone unread, or beside a volume with no health that the zone's records name, which is another
  shard's active volume, the spare its record names or the volume that its receipt of a later generation records
  as created (`assess` in `failover/zone_loop/plan.rs`; the state is
  `ShardState::LossUnconfirmed` in `zone_loop/status.rs`); read the volume's state and status as
  [RB-correlated-hold](RB-correlated-hold.md) step 1 does, read-only, and do not assume the loss will be confirmed.
  Read `complete.store` in `loss_ticks` documents in a row, 2 by default, this one first. Where one of them reads false, the row is no unresolved
  evidence yet: the loop decides a lone loss only on the last of `loss_ticks` ticks in a row that each read every shard,
  and the service guide gives that wait by the share of such ticks
  ([Store reads](../../agents/reconciler.md#store-reads)): at the default of 2, 2 ticks on average where 997 ticks in 1,000 read
  every shard, its zone of 1,000 shards at one lost send in 1,000, and 420 where one tick in twenty does, which
  that zone meets at one lost send in 125. Take the unread shards by the `store-unread` row of the store guide
  ([RB-route-store](RB-route-store.md)) and keep this ticket open beside it.
  The last of those `loss_ticks` documents still reads `LossUnconfirmed`, and each of them reads `complete.store`
  true: read `part.volumes.unknown` in them. Above 0, a volume with no health holds the loss: find it by the
  records and by `kestrike-reconciler verdict`, as
  [step A1 of RB-correlated-hold](RB-correlated-hold.md#step-a1-watch-the-replacement) reads them in its
  Deviation, and name it in the escalation. In either case no step of this procedure confirms or
  refutes a loss; escalate to `{escalation_owner}` with the row and the volume's state and status, and stop. The
  blocker `LossUnconfirmed` under state `StandbyUnknown` or `NoCandidate` is another case
  (`Blocker::LossUnconfirmed`): the named standby's host, or for `NoCandidate` the one host the shard's start may
  reserve, reads unknown or in conflict on the loop's host evidence. The volume read above does not apply to it,
  and no step of this procedure settles a host's verdict: record the row and the counts under `verdicts` in
  `status.json`, read the next documents, and escalate to `{escalation_owner}` with them when the blocker stays. Where such a row of state `StandbyUnknown` reads the class `Blocked`, one of three holds, which the builder reads in this order (`Builder::class` and `entry_class` in `failover/report/status/build.rs`): the owner's host reads lost as well; the owner's host reads other than lost and its fresh report holds the diagnostic entry of a held restart of the shard; or that fresh report holds the owner's entry at the record's tenure, and the entry reads held or parked, hold `held` or metadata `unloadable`. `verdicts.lost` at zero in the same document rules the lost owner out, and the row then goes on through steps 2 and 3, which read the owner's entry and so tell the other two apart. Above zero the counts name no host and the row shows no takeover in progress: the standby acts on its own evidence, which the loop does not read. Escalate at once, with the row, the counts under `verdicts` of the same document and the owner and the standby that the shard record names. A lost owner is the same case in either order: it is lost while the standby's host is silent, or it is lost first and that host goes silent ahead of its takeover. The state ends when a later document's row no longer reads it: the standby's host reads live, by its reports and its instance evidence together (`host_evidence` of the loop's evidence module), or its loss is confirmed. Reports that return beside a row that still reads the state end nothing, and the escalation stands.
  A row whose `state` read `LossUnconfirmed` and reads another state in the next document goes by that state and
  its blocker, first match. A state with
  a branch of this Deviation (`RetirementRequested`, `VolumeImpaired`, `ReplacementHeld`, `Replacing` with
  `NoEligibleHost`) takes that branch.
  `StandbyUnknown` or `NoCandidate` under the blocker `LossUnconfirmed` takes the case of that blocker above. A
  row of any other state whose `class` still reads `Blocked` goes on through steps 2 and 3.
  `Replacing`: open [RB-correlated-hold at step A1](RB-correlated-hold.md#step-a1-watch-the-replacement).
  `ReplacementExhausted`: open [an exhausted generation](RB-correlated-hold.md#an-exhausted-generation).
  `Protected`, or `Initial` at `E = 0`: the row reads so behind a volume that reads healthy again and behind a loss
  the decision retains while the owner's host answers, so it is not routed as a loss by its state. Where the volume's
  state and status read
  in this pass read the state `error`, open [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone);
  where they do not, escalate to `{escalation_owner}` with both rows read and those reads, and stop.
  Any other state, or no row of the shard in the next document: escalate to `{escalation_owner}`, with both rows
  read or, where the next document holds no row of the shard, with the row read and that document's `format`,
  `zone`, `tick` and `observed_at_us`, as the Action names them for a named shard with no row, and stop. Each of
  the last four ends
  the row's pass, which does not go on to steps 2 and 3.
  For every wait of this step for a next document, a document that differs from the last one read in its `tick`
  or its `observed_at_us` is a new document: a restarted service counts its ticks from 1, so the new `tick` can
  be the lower one. A document whose `tick` and `observed_at_us` read the same as the last one's is a new document
  as well where its list or a row's state differs from the last document as this step recorded it. Where the
  pair, the list and the rows' states read the same, the document is treated as the file the service left, and
  the wait goes on: that does not show that no document was published. A row's wait ends at the Timeout: where no
  new document has arrived by then, record the row, the last document's `format`, `zone`, `tick` and
  `observed_at_us` and that no document that differs from the last one was read inside the window, escalate to
  `{escalation_owner}` with that record, and end that shard's pass alone.
  An alarm whose series names a zone and no shard, beside a list that is empty, has this branch whether or not an
  entry point, a report entry, a step or a guide named a shard: the alarm keeps the record, the read of the next
  document and the escalation that the branch gives it, a shard that something named keeps its own pass beside
  the branch, and neither ends the other. An alarm whose own section this runbook holds goes to that section, as
  `quorum-unreachable` goes to
  [a lost owner whose standby cannot gather a quorum](#a-lost-owner-whose-standby-cannot-gather-a-quorum) and
  its step Q1, and the rest of this branch is for `shard-blocked`, which counts the class the list reads. For
  it, record the alarm's series and time with the document's `format`, `zone`,
  `tick` and `observed_at_us`, and read the next document, whole and once as the Action reads the first. Its
  list is taken by the Action's rule for its own `format`, by `class` at format 4 or above and by state below
  it. Where that list holds a row, record it beside its document's `format`, `zone`, `tick` and
  `observed_at_us`, and take each of its rows as the Action takes a listed row. Where it is empty as well,
  escalate to
  `{escalation_owner}` with the alarm record and both documents' records, and stop: no shard goes to step 2 on a
  guess. Read `complete.volumes` of each document whose list is empty first. Where it reads false, that list says
  nothing of a volume, and the alarm's run goes on through such a status by its guard: read on, one document at a
  time, to the first that reads it true, four at the most, and take that document's list by this rule. Where no new
  document has arrived at the Timeout
  ([the status-absent window](RB-control-plane.md#the-status-absent-window)), record that no document that
  differs from the last one was read inside the window,
  escalate to `{escalation_owner}` with the alarm record and the one document's record, and open
  [RB-control-plane at step 1](RB-control-plane.md#step-1-tell-an-outage-from-a-stopped-service) as a referral
  from this step, in place of a fired entry point of that runbook, with the one document's `format`, `zone`,
  `tick` and `observed_at_us` and the fact that no document that differs from the last one was read inside the
  window: liveness is
  judged by whether new documents keep arriving, and that step tells an outage from a stopped service. A shard
  that an entry point, a report entry, a step or a guide named keeps the pass the Action gives it, whatever the
  list holds.
- **Retry or reconcile:** read again on the next tick; states are recomputed every tick.
- **Rollback or roll-forward:** none.
- **Evidence:** the alarm's series and time where an alarm fired; the list of rows of class `Blocked`, or below
  format 4 of the three states of that class, with its
  document's `format`, `zone`, `tick` and `observed_at_us`, and that document's whole seconds with their time in
  UTC; where an alarm fired, the alarm's whole seconds with their time in UTC and the source they were read
  from, or that the alarm's time is unread with each time that was printed and what printed it; the list
  marked later where the document's whole seconds read above the alarm's, a mark that compares two clocks as
  the Action states; each row read outside the list with its own
  document's `tick` and `observed_at_us`; for a named shard with no row, the shard, what named it and the
  document's `format`, `zone`, `tick` and `observed_at_us`; for a shard that a step or a section of another guide
  sent on an owner entry, that step or section and the entry as it was read there and, where the Action has the
  shard record read, what it names or that it was not read; the volume's state and status and the counts under
  `verdicts` where the Deviation has them read; each next document read, by its `format`, `zone`,
  `tick` and `observed_at_us`, with the rows read from it; where a wait ended with no new document, the record
  that no document that differs from the last one was read inside the window, with the last document's `format`,
  `zone`, `tick` and `observed_at_us` and, for a row's wait,
  the row; and, for each row, the branch of the Deviation or the step its pass
  went on to, or that it is recorded as taken.

### Step 2: Read the owner's recovery fields

- **Effect:** READ-ONLY
- **Precondition:** step 1 or a `fresh-refused` ticket named the shard, or [A shard that stays recovering](#a-shard-that-stays-recovering)
  or another guide referred it, with its owner entry or, where its read found no entry of the owner for the shard, with the
  shard record alone.
- **Target proof:** the owner host, the active volume and the reach the shard record names
  ([reading a store record](README.md#reading-a-store-record)); `target` in `status.json` is the census slot's,
  `null` without a slot. Step 3's single-reach row reads the reach.
- **Action:** read that host's entry for the shard: `entries.recovery.kind`, `.outcome`, `.check`, `.store`,
  `.next`, `.attempts`, `.age_us`, and `entries.phase`, `entries.ended`, `entries.hold`, `entries.withdrawal`,
  `entries.flip`, `entries.metadata` and `entries.load_refusal`
  ([reading a host report](README.md#reading-a-host-report)); step 3's rows match on each of them. Where
  `entries.metadata` reads `collided` or `metadata-failed`, read as well each further field that the held-load form
  in the Target proof of [RB-hold-device](RB-hold-device.md) step D1 names: step 3's row for those labels matches
  that whole form. A `fresh-refused`
  ticket names the host, the shard and the volume, and no report. The latest entry is what the owner reads now and no
  proof of the check that raised the ticket. Where the host and the volume are the record's owner and active volume
  and the entry still reads kind `fresh`, outcome `refused` and `next` `stop`, take it to step 3. Otherwise escalate
  to `{escalation_owner}` with the ticket, the entry and the shard record.
- **Expected invariant:** `entries.recovery.check` names one check of `restart::Check`, `takeover::Check` or
  `fresh::Check`, or is absent in three cases. While `entries.recovery.outcome` reads `running`: a check describes
  a refused attempt, and the entry `recovery-stuck` fires on is still running; step 3's last row routes it by its
  outcome. For an entry that reads blocked with no recovery check (`entry_class` in
  `report/status/build.rs`): a tenure that withdrew while serving and holds, with `entries.hold` `held` and
  `entries.flip` false, or a warm load that ended `entries.metadata` `unloadable`; step 3's first rows route these
  by that label. The held tenure's `entries.withdrawal` reads `unheld` or `recorded-holder`. A tenure that a
  deposing command status withdrew (`conflict`, `preempt-aborted`) is not among them: the turn that takes the
  status ends the incarnation as a rerun before a Report can judge the holder (`withdrawn` in `host/serve.rs`),
  so its last entry reads `entries.hold` `pending` or `superseded`, and step 3 routes it by the withdrawal
  label. A tenure withdrawn `unverified` is not among them either: its lapse sets no hold, so the entry
  reads `entries.hold` `clear` and class `withdrawn`, which `withdrawn-unverified` tickets, and step 3 routes it
  by the withdrawal label whatever the hold reads. While
  `entries.recovery.outcome` reads `completed`: the sequence reached its fencing boundary and the bring-up after it
  ended short of `Live`; an entry that reads `entries.metadata` `foreign-format`, `unsupported`, `format-mismatch`,
  `stale-session`, `slot-unreadable` or `unloadable`, `entries.withdrawal` `suspend`,
  or `entries.ended` `fault`, is routed by step 3 by that label.
  An entry of a device that the owner refused reads `entries.phase` parked, `entries.ended` `refused` and
  `entries.metadata` `other-device` or `blank-device`, and it carries no recovery part, so `entries.recovery.outcome`
  reads nothing beside it (`device_status` in `host/recover.rs`): step 3 routes it by its metadata label alone. The
  warm load that ends
  `unloadable` is part of that bring-up: only the sequence's step 9 builds its source (`Restarted::complete` in
  `failover/restart.rs`). An `unloadable` entry that reads `entries.flip` true is a request to retire: take
  [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request). An entry with no such request has two ends.
  Behind a committed clear of the cold fallback, a bootstrap that an incarnation reaches over the cleared record is cold
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)); every other `unloadable` entry is held.
- **Timeout:** none.
- **Deviation:** with no owner entry for the shard, keep the shard-record read and the host report if read. A report
  that lacks the entry does not by itself show that the host is silent. Compare the evidence in hand for this
  incarnation with [A record read failed or a host-local refusal](#a-record-read-failed-or-a-host-local-refusal). Take
  a case there only if the evidence identifies it; use a kept refused `open` line only if it passes that section's
  line check. Neither the missing entry nor `Rerun::Records` alone identifies the cause. On a shard whose record
  states single reach no standby takes the shard over: take, also where no report can be read,
  [step I1](#step-i1-read-the-owners-instance). To check for silence, read the telemetry route's rows
  (`shard-silent`, `host-silent`) and its guide `RB-route-telemetry`. The owner host reports, its report holds no
  entry for the shard at the record's tenure, and the shard record names a checkpoint at five attempts or more past
  its manifest, by the figure of [a warm load that holds at every start](#a-warm-load-that-holds-at-every-start):
  the owner may stand parked behind a warm
  load that held at every start; go to [step P1](#step-p1-read-the-park-and-rerun-the-owner). On a shard of shared reach where neither that
  evidence nor a telemetry row decides, retain the volume, record the shard record and any report read, or that none was
  read, and escalate to `{escalation_owner}`. The owner host reports and its report holds
  no entry for the shard, on a shard whose record states single reach (`Reach::Instance` or `Reach::Attached`):
  read the exit text of the owner's last incarnation. Where it reads
  `duties: the holder names another volume than the bump committed`, the duties' guard ended the incarnation
  ahead of any entry for the shard (`Duties::turn` in `host/duties.rs`): open
  [Withdrawn with no flip request](#a-tenure-withdrawn-with-no-flip-request-and-no-hold) at its `holder-volume`
  item, which escalates with the fault text, the shard record's `active` volume and the host's mappings file. The
  command that shows an incarnation's exit text reads `TBD - BLOCKS EXECUTION`: where the text is unread, record
  the report with no entry for the shard and escalate to `{escalation_owner}` with it and the shard record.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry's fields and the writer host, writer boot and sequence of the report that carries the entry,
  with that report kept whole; where no entry was read, the shard record and any report read, or the fact that no
  report was read.

### Step 3: Open the section of the check

- **Effect:** READ-ONLY
- **Precondition:** step 2's fields.
- **Target proof:** the check label.
- **Action:** go to the section the check names. Where a wave restarted the entry's host and the owner does not serve on the wave's build, read [the section on such an owner](#an-owner-that-no-rollback-restarts) beside it. No host report of this tree carries an entry of the three rows on `format-mismatch` and `slot-unreadable`: a bring-up that held on either hands over no final status (`ended_short` in `host/serve.rs`), and its owner reads silent, which is step 2's deviation. Those rows say where such an end goes once it is read at the incarnation itself. Read the rows in order and take the first that matches:

  | `entries.recovery.check` | `next` | Section |
  | --- | --- | --- |
  | none, with `entries.withdrawal` `unheld` and `entries.flip` false | | [Nobody holds](#a-restart-that-finds-nobody-holding) |
  | none, with `entries.withdrawal` `recorded-holder` | | [Recorded holder](#a-recorded-holder-hold) |
  | none, with `entries.withdrawal` `unverified` | | [Unverified registrant](#a-tenure-withdrawn-on-an-unverified-registrant) |
  | none, with `entries.withdrawal` `conflict` or `preempt-aborted` and `entries.flip` false | | [Withdrawn with no flip request](#a-tenure-withdrawn-with-no-flip-request-and-no-hold): a deposing command status withdrew the tenure, and `entries.hold` tells its cases apart. |
  | none, with `entries.withdrawal` `holder-volume` | | [Withdrawn with no flip request](#a-tenure-withdrawn-with-no-flip-request-and-no-hold): a record-basis tenure whose holder named another volume than its bump withdrew and ended `fault`. |
  | none, with `entries.withdrawal` `suspend`, no `entries.tenure` and `entries.ended` `held` | | The host slept inside the bring-up: the owner's serving clock detected the suspend and withdrew the tenure with no flip request (`Cause::Suspend` in `failover/serving.rs`), and the bring-up ended held. The entry is that incarnation's final one (`suspended_status` in `host/recover.rs`): it reads phase `withdrawn` and `entries.serving` `withdrawn`, names no tenure and states no `entries.metadata`. The shard's row reads no blocker for it but one: behind one takeover the loop reads the entry as a start short of service and the row reads `MoveBound` (the `moved-unserved` row of [RB-route-standby-capacity](RB-route-standby-capacity.md)). The entry's status leaves the host's health bit as it stood (`healthy` in `host/agent.rs`), and no device step failed: take no act on the device and open no provider case. One report carries the entry: the first that the host's agent seals behind the end, where the entry stands in the place of the next incarnation's entry, which the report behind it carries. Where the next incarnation's status names a tenure ahead of that report, no report carries the entry (`leave` in `host/agent.rs`). The next incarnation reads its role from the record: where the record still names this host owner, it restarts and loads again, from the checkpoint the record names where it names one, and its `Starting` status carries the label `held`. The host's health reads that label only while the agent keeps that row, by the rule of [RB-activation step 1](RB-activation.md#step-1-the-supervisor-backs-off-and-keeps-retrying), so a standby that the record names on another host can take the shard over while the row reads held. A wave halts `withdrawal` while a fresh report of a host at its target build holds the entry ([RB-wave](RB-wave.md#step-5-a-halted-wave)). Where a host's reports carry this entry again and again, escalate to `{escalation_owner}` with the entries. Return to step 2 on the next incarnation's report. |
  | none, with `entries.withdrawal` `suspend` at an `entries.tenure` | | The host slept under a tenure that served: the owner's serving clock detected the suspend, and the tenure withdrew with no flip request and ended as a rerun (`Rerun::Withdrawn`; `withdrawn` in `host/serve.rs`). The entry is that tenure's own, in phase `withdrawn` with `entries.serving` `withdrawn`. No device step failed: take no act on the device and open no provider case. Where the record still names this host owner, the next incarnation runs the same-host restart and loads from the checkpoint the record names where it names one. A wave halts `withdrawal` on this entry as on a bring-up's. Return to step 2 on the next incarnation's report. |
  | none, with `entries.metadata` `foreign-format` | | [Unsupported volume format](#a-volume-whose-stored-format-this-build-refuses): on a shard of shared reach the bring-up requested the volume's retirement where `entries.serving` reads a state other than `withdrawn` or `closed`; on a shard of single reach no bring-up publishes that entry beside such a state: a bring-up whose authority stood ended as a fault with no request, which shows in the shard row, which reads no `RetirementRequested`, and in the exit text where it was read, and the volume is kept; step M1 tells a bring-up that held, on either reach, apart. |
  | none, with `entries.metadata` `unsupported` | | [Unsupported volume format](#a-volume-whose-stored-format-this-build-refuses) |
  | none, with `entries.metadata` `unformatted` in phase `recovering` or `withdrawn` | | [A first format held back](#a-volume-whose-first-format-is-held-back) |
  | none, with `entries.metadata` `other-device` or `blank-device` | | [A single-reach device that is not the recorded one](#a-single-reach-device-that-is-not-the-recorded-one) |
  | none, with `entries.metadata` `format-mismatch` on a shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) | | [A single-reach device that is not the recorded one](#a-single-reach-device-that-is-not-the-recorded-one): that section lists the three causes, which read the same label: a root at another layout's position that carries the label's own ID, a nominal slot that records another layout than the area's, and valid roots of two format IDs, in the two nominal slots, apart from the pair a committed label opens over, or, under a committed label, the label's own in a nominal slot beside another ID's at another layout's position; retain the medium and the record and escalate with the device's persistence unit where read and the `build.digest` of the last report in which an entry read `serving` for the volume, which names the last serving build only behind step M1's check that the two digests are equal and is recorded as unread for that build otherwise. |
  | none, with `entries.metadata` `format-mismatch` | | [Unsupported volume format](#a-volume-whose-stored-format-this-build-refuses): a slot records another block length or prefix than this attach derived, or the slots hold roots of two format IDs; the bring-up holds with no retirement request, and step M1 ends it at an escalation. On a shard of shared reach a cold open resets over one pair of two format IDs and reads no label for it; step M1 states that pair and the holds that remain. |
  | none, with `entries.metadata` `stale-session` | | A cold open found a valid root whose generation stands at or above its session (`MetadataOutcome::StaleSession`) and wrote nothing; the bring-up holds with no retirement request. Under a committed single-reach label this is also the end of the pair of two format IDs that the label takes, where the root of the label's ID stands there ([the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one)). On a shard of shared reach the hold ends by itself: the supervisor starts the process again behind every end, each start's own bump raises `E` by one and its session's activated epoch by two, and the first start whose session stands above the roots' generation resets both roots and serves an empty index (`Decision::Reset` in `storage/recovery/root.rs`). That start reads the delta region ahead of its roots: where a later tenure of the earlier record left a block of the shard at or above its session there, it zeros that block's unit, writes no root and ends, and the start behind it resets both roots. Under the generation of the roots, a record that begins at `E = 0` over a volume whose roots an earlier record's start at `E = n` wrote is held at `n` starts and resets at start `n + 1`; under a higher generation no start is held, and under a lower one every start is. At `n = 1` no entry reads this label: the fresh start ends at its look, and the next start resets. The first of those starts is a fresh acquisition, which reads the roots ahead of its activation write and ends there with no write and the check `activation`; the entry of this row is a restart's. To have the medium read as it stands, stop the owner process ahead of its next start: `TBD - BLOCKS EXECUTION`, as [step T2](#step-t2-stop-the-stalled-owner-process) states that stop (no owner process or supervisor ships on this tree). Retain the medium and the record and escalate to `{escalation_owner}` with the owner entry and the shard record item. |
  | none, with `entries.metadata` `slot-unreadable` | | [Unsupported volume format](#a-volume-whose-stored-format-this-build-refuses): a read of the root area failed, or two reads of one block differed, or on a shard whose record states single reach a root slot is damaged under a committed label; the bring-up holds with no retirement request, and the next attach probes both slots again. A new device that a provider handed out can end so as well: [the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one) states what its first bytes read and what a person does. |
  | none, with `entries.ended` `fault` | | [Unsupported volume format](#a-volume-whose-stored-format-this-build-refuses): step M1 tells a refused root area from the other setup faults. Where the volume is one range of a drive that several owners share, no successor stands behind the entry: [one owner of several](RB-hold-device.md#one-owner-of-several-that-share-a-drive) has the act. |
  | none, with `entries.metadata` `unloadable` and `entries.flip` true | | [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request): the bring-up withdrew on a request to retire and parked on it (`short_of_live` in `host/serve.rs`). The three rows on `unloadable` below are for an entry with no such request. |
  | none, with `entries.metadata` `unloadable` and `entries.load_refusal` `stale-write` | | [Unsupported volume format](#a-volume-whose-stored-format-this-build-refuses): step M1 compares the root version that the last serving build writes on the volume's area with the refusing build's. If the established root versions differ, take M1's different-format warm-load case. List the shard separately in step M2 and escalate to `{escalation_owner}` with the evidence of both steps; do not retire on `unloadable` alone. Equal or unread versions leave the cause open: beside a stale write on a slot, step M1 names a checkpoint unit of a version outside the range that the refusing build reads. Behind a committed clear of the cold fallback, a bootstrap that an incarnation reaches over the cleared record is cold ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)). An entry whose `entries.retention` counts `unread_units` above zero stays held with the checkpoint named, as [the section on a unit or block the device cannot read](#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read) states for a refusal beside an unread unit: read that section first. |
  | none, with `entries.metadata` `unloadable` and `entries.load_refusal` `unreadable` | | [A unit or block the device cannot read](#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read): step K1 tells a unit or block that went unread from a suffix recorded past the delta region, reads whether the next start opened, and escalates a hold that recurs. |
  | none, with `entries.metadata` `unloadable` | | The recovery guide `RB-route-recovery`, row `load-refused`: an entry whose `entries.load_cause` reads `clock`, or that reads `entries.load_refusal` `unrestorable` with its `entries.load_cause` absent or unread, goes to [the section on a warm load refused unrestorable](RB-route-recovery.md#a-warm-load-refused-unrestorable) and its step C1 before the escalation. Escalate to `{escalation_owner}` with `entries.load_refusal`. An entry whose `E` no longer rises while its owner process runs, over a shard record at five attempts or more past its manifest, may be of a parked owner: go to [step P1](#step-p1-read-the-park-and-rerun-the-owner) with it. Behind a committed clear of the cold fallback, a bootstrap that an incarnation reaches over the cleared record is cold ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)). The escalation waits for no later entry of the owner, since none may come; add one that comes to it. |
  | none, with `entries.metadata` `collided` or `metadata-failed`, no `entries.load_refusal` and otherwise the held-load form in the Target proof of [RB-hold-device](RB-hold-device.md) step D1 | | [Unsupported volume format](#a-volume-whose-stored-format-this-build-refuses), its paragraph on the two endings that name no refusal: the final entry of a bring-up held on a warm load that ended so behind its stage's account. It reads no `entries.load_refusal` and carries the account `entries.retention`. Escalate to `{escalation_owner}` with `entries.metadata` and the account. The planner names no `DeviceFailureHold` for this entry. Where the shard's row reads that blocker beside it, also follow [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold) for each other host whose device hold raises it. A cold start whose clear command or root write failed past its retries, or whose zeroed unit read back as a delta block of the shard at or above its session, or whose second reading of the region failed a read, ends `metadata-failed` as well and hands over no final entry, since it carries no warm load's account: the shard reads `producer-missing` and `shard-silent` beside a host whose owner process ended `held`, each later start reads the delta region from its first byte again, and the device fault goes to `{escalation_owner}`. |
  | none, with `entries.phase` held and the blocker `DeviceFailureHold` | | [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold): a bring-up that held after its acquisition, with no device step named. |
  | `unheld` | `hold` | [Nobody holds](#a-restart-that-finds-nobody-holding) |
  | any, with `entries.recovery.store` set and not `unknown` | `hold` | [Store error](#a-restart-held-on-a-store-error) |
  | any, with `entries.recovery.store` `unknown` | any | [RB-unknown-write](RB-unknown-write.md), and `{escalation_store}` where that runbook sent the shard here over the same entry (its step 4) |
  | `release`, beside a shard record of single reach (`Reach::Instance` or `Reach::Attached`) | `hold` | [Single-reach sequence](#a-single-reach-sequence-that-refused): the restart's release of the hold's file failed behind its bump. The file stands where the owner lock's check of the stored host-local record refused ahead of the removal, where a probe of the name behind the failed removal still read it, or where its write-back wrote the file again, and is gone where that probe read the name absent, or could not read it behind the removal's own unlink, and the write-back failed ahead of its rename or its create, or the process ended between the unlink and the write-back. The write-back that creates the file exclusively publishes its entry ahead of its write and its sync, so a file found there can be empty or partial: a visible file shows neither that the write-back completed nor that no unlink ran. While the stored host-local record is absent or cannot be read, or the state directory fails its check, the next restart refuses at its local-record step, ahead of any connect or bump, and a shard record that names nothing does not pass it. Where that step passes, the next restart over a record that names nothing bumps again and removes the file where it stands; over a record that names a checkpoint it parks `named` while the file stands. |
  | any, beside a shard record of single reach (`Reach::Instance` or `Reach::Attached`) | `stop` or `restart` | [Single-reach sequence](#a-single-reach-sequence-that-refused) |
  | `suffix-only` | `stop` | [Suffix-only record](#a-suffix-only-record) |
  | `recorded-holder`, kind `restart` | `hold` | [Recorded holder](#a-recorded-holder-hold) |
  | `unfenced`, kind `restart` | `hold` | [Recorded holder](#a-recorded-holder-hold) |
  | `recorded-holder`, kind `lineage` | `hold` | [RB-hold-device](RB-hold-device.md#the-lineage-arm-refused) |
  | `driver`, `ready`, `host-id`, `first-report`, `not-holding`, `preempt`, `second-report`, `not-sole`, `unobserved`, `geometry-mismatch` | `hold` | [RB-hold-device](RB-hold-device.md#a-device-hold); on a shard whose record states single reach, a `driver` hold is an attach error of the single-reach sequence, which step D1 there reads; the fencer's refusal of a single-reach kind that no serving sequence of this build takes reads `driver` with `next` `stop`, which the single-reach row above takes. |
  | any | `flip` | [RB-retirement](RB-retirement.md) |
  | any, with kind `takeover` | `restart` | A takeover that leaves this host only the same-host restart; the next incarnation reads its role from the record. Return to step 2 on the next report. |
  | any, with kind `fresh` | `stop` or `restart` | [Fresh acquisition](#a-fresh-acquisition-that-refused-with-no-retirement-request) |
  | `records`, `fresh`, `local` | `stop` | [Record read failed](#a-record-read-failed-or-a-host-local-refusal) |
  | `deposed` | `stop` | Read the shard record and the record of the volume it names active ([reading a store record](README.md#reading-a-store-record)). Where the shard record names another owner, another active volume or a later tenure of this host, a later tenure exists: stop once the owner that the record names passes [the serving check](README.md#the-serving-check), and where it does not within `{recovery_wait}`, return to step 1. Where the shard record still names this host at the refused tenure and the volume record's `shard:` line reads `none`, no later tenure exists: the refusal is the missing name, it recurs at every start, and [the fresh acquisition's section](#a-fresh-acquisition-that-refused-with-no-retirement-request) states where that shows and what the act is. Go to [RB-activation step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards), whose naming of the record is the one way out. |
  | `named`, kind `restart`, beside a shard record of shared reach | `stop` | [A record that no host can complete on](#a-record-that-no-host-can-complete-on): the shard record names a checkpoint that the volume record's layout cannot hold, and the entry reads `entries.phase` parked. |
  | `coverage` | `hold` | [Coverage fencing](#a-coverage-fencing-refusal) |
  | outcome `running` with `recovery-stuck` | | [Stuck attempt](#a-recovery-attempt-that-runs-too-long) |
  | outcome `completed` with `recovery-stuck` | | [Stuck attempt](#a-recovery-attempt-that-runs-too-long): the attempt ended after the ticket; check that the owner serves. |

- **Expected invariant:** the table names one section.
- **Timeout:** none.
- **Deviation:** a check not in the table: escalate to `{escalation_owner}` with the report entry.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the section chosen.

## A restart that finds nobody holding

Alarms `hold-no-holder` and `hold-no-holder-serving` (slug `RB-hold-no-holder`). NO-HOLDER-HOLD: Report #1, or Report #2 of the self preempt,
showed nobody holding the reservation beside registrants the restart admits: recorded pairs and registrations
under ended keys. The restart issues no Register or Acquire, and a designated
host's takeover refuses `Holder(Unresolved)`. Behind the refusal the same start tries to finish an interrupted first
acquisition ([what the start tries by itself](#what-the-start-tries-by-itself)). Where a term of that attempt refuses
on what it read, the host exit parks the
process (`Exit::Refused`, `host/recover.rs`), and every rerun ends the same way while its reads return the same.

The park publishes a parked status as it begins and again ahead of each status period (`parked` in
`host/incarnation.rs`; `unheld_status` in `host/recover.rs` builds the status). A report of the host seals one
entry of the shard from that status only while the agent's last receipt of it is at most `STALE_US` (3 s) old:
`entries.phase` `parked`, `entries.ended` `refused`, `entries.role` `owner`, a null tenure, a null serving state,
`entries.flip` false, and a recovery part of kind `restart` that reads outcome `refused`, check `unheld` and next
`hold`. Its `attempts` count reads one more than the restart's alone, since the refused attempt behind the restart
counts too. That receipt is a necessary condition of the entry. Two more causes leave the entry out of a report: a
later status of the volume, as a successor incarnation's `Starting` status, replaces the parked status at the
agent, and a report holds at most 128 entries (`MAX_ENTRIES` in `failover/report.rs`; `Agent::seal` in
`host/agent.rs`). `hold-no-holder` pages on the first report that carries that entry. It pages as well on the entry of
a start that ends for a rerun, and then no park stands. Read `entries.phase` and `entries.ended` ahead of steps U1 and
U2: `parked` with `refused` is the park, and `starting` with `rerun` is a start that the next one follows by itself
([what the start tries by itself](#what-the-start-tries-by-itself)), on which neither step is due. On a park the page
shows that a restart of this host read nobody holding the reservation and parked with no device, and that the agent
received the park's status at most 3 s before the report. It names no holder to wait for and requests nothing: no flip,
no takeover and no replacement follows from it. The page fires under another shard's name too: where the volume
record names another shard while the shard record still names this host owner of the active volume, the park of
a restart that refused `unheld` publishes the same status, with its entry, and that status ages as above. Read
the volume record's shard first (step U1), and take no exit from the hold while that record names another shard.
The shard's row then carries the blocker `ForeignVolume`
([RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard)).

While the role's count of starts has not turned its silence clock
([the health bit of a host](#the-health-bit-of-a-host)), the status renews that clock, so it adds no silence to
the host's health bit while the agent's last receipt of it is at most `RESTART_GRACE_US` (60 s) old;
another process of the host can still turn the bit false. Once that receipt is
older, as after the parked process stops or where a park call and the role read behind it together outlast the
grace, the agent reads the process silent, and the health bit reads false
where the shard record names this host owner and a standby on another host (`healthy` in `host/agent.rs`).
Behind a turned count the status renews nothing: it sets the process aside only while its receipt
is at most `STALE_US` (3 s) old, and past that the agent reads the process silent at once, since the clock then
stands at the first counted start (HOST-HEALTH). The
bit is the host's, so it reads false for every shard of the host. That standby can then be nominated. A takeover
that reaches its first Report while nobody holds refuses `Holder(Unresolved)` behind its shard-record write: the
record then names the standby owner with no standby. The page moves to that host only where its restart reaches
its Report and refuses `unheld`: that restart parks, and the page fires for that host. Where that host's restart
ends another way, read that host's exit and the shard record. Read the shard record again before step U1.

The entry carries a null tenure, so it joins no shard of the zone and adds no class and no blocker to the shard's
row: the row keeps the state its record gives, and reads class `silent` where that state fixes no other class and
the owner's host is not read lost (step 1). No code ends a hold that parked. The park ends on a stop request, on a role read
that returns a standby, an unnamed or the fresh role, on a role read that fails on a withdrawn store client, or on
a role read that unwinds; a read of the restart role or of a retired role keeps it (`wait` and `wait_with` in
`host/serve.rs`). The process's next start refuses again while its Report reads the same. Behind a role read that
unwound (`Rerun(Unwound)`) a lab `run` that ends does so with status 9, and no start follows until an operator has made
the `reset`, which goes behind that observed end. A `run` that keeps its custody has not ended and takes no `reset`
([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) says how it reads).
The `reset` empties the store's records, so no start behind it reads the record that this restart read. It begins a new lab cycle and resumes no hold, and the wipe of the volume and the stop of the clients go ahead of it. Until then the volume stays active and retained, and the shard stays unavailable until an operator acts or the volume is lost (`failover/restart.rs`, `Check::Unheld`).

On the kernel's driver a controller reset, a reboot, and a stop and start of the holder's instance were read to end
in this state; on the cache's own driver the detach of the volume's last attachment was, while a hard reboot of the
guest, a kill and new start of the owner's process, a detach beside another attached host and, in four runs on one
volume, a stop and start of the instance left the holder's row standing
([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). A shard that served has no exit from this
state in the service, by decision
([the entry of 2026-12-25 on a restart that finds nobody holding](../../DECISIONS.md#recovery)).

### What the start tries by itself

A first acquisition can end between its bump and its Acquire with no device event. The shard record then names the
host owner at `E = 1` with nobody holding, its own pair registered or not. The host of a spare that a flip made active
has the same window, and so has a process that ends while it settles a lost reply of its first bump. A stop request
alone ends no process there: the settlement reads none, so a start that is asked to stop inside it can still get its
bump acknowledged, take the reservation and activate before it reads the request. `E = 1` with nobody holding shows
that a bump committed and not whose: this start's, or that of another incarnation of the host.

The host's next start finishes such an acquisition in the same run (`Fresh::resume` in `failover/fresh_resume.rs`):
it bumps `E` once more, registers, acquires and opens the volume cold. It does so only where the shard record names no
checkpoint and no suffix, page 0 of the shard's coverage holds no fence of the record's generation, the volume record
and the attachment listing name this host's one attachment and nothing else, and no refusal marker stands on the host.
No step of this section is due for it: the owner's entry reads kind `fresh`, and then `serving`.

Ahead of its bump the attempt makes its admission's reads: the two store records, the attachment listing, the host-local
record, page 0 and a Report of its own. Where one of these reads gets no answer, or that Report shows a holder, the start
ends for a rerun with no bump by the attempt; the restart ahead of it may have made its own. `hold-no-holder` pages again
at each such end, as a case's five starts did behind backoffs of 1, 2, 4, 8 and 8 status periods. Read repeated pages of
one shard as one state. The entry of that end reads `entries.phase` `starting` and `entries.ended` `rerun`, where a
park's reads `parked` and `refused`. A read that fails behind the attempt's bump ends another way: its entry reads kind
`fresh`, and [the section on a fresh acquisition](#a-fresh-acquisition-that-refused-with-no-retirement-request) takes it.

A `host-id` or a `register` command that the device refuses behind the bump parks its start with a retirement request,
and a park starts no process again. Once the cause is removed, the restart of
[RB-retirement step 5](RB-retirement.md#step-5-exit-a-restart-the-owner-unit) finishes the acquisition.

Each start that bumps takes one attempt of the record's generation, which holds 2,147,483,646 of them (`ATTEMPTS_MAX` in
`failover/records.rs`), one a second for 68 years. In the last one a refused closing write costs the attempt that would
have served, and no start bumps behind it.

The attempt was read over stand-ins and on one kind of shared volume, `io2`, on one host with no IOMMU, with a store of
files in the table's place. A first start that was killed behind any of its steps was finished by the next start with no
act of a person, in 100 of 100 runs, and no write of a killed start showed in what a later one served or wrote. Unread
are a real table, a second host, a boot of the host between the two starts, a `host-id` or `register` command that the
device refuses, and the shipped program.

### The state that waits for a person

A park behind a term that refused waits for a person. One such state can come with no tenure that served and with no
event at the device: page 0 is fenced at the record's generation, the record names no checkpoint, nobody holds, and no
start has a tenure. No code ends it. A person reads it so:

- the entry reads check `unheld` in phase `parked`, which says that nobody held at the start's Report;
- `kestrike-record 'shard#<shard>'` prints `checkpoint: none` and an `owner:` line with this host;
- `kestrike-record 'page#<shard>#<page>'` with 0 for the page prints a `fence:` line whose number, divided by
  4,294,967,296, gives the record's `generation:` as its whole part and an even remainder of 2 or more.

Four roads lead there: a start whose closing write was refused or got no reply, and whose registration then went; a
start that ended between its first page fence and its closing write, and whose registration then went; a start that
fenced page 0 and lost its closing write to a later start's bump, where that later start ended ahead of its Acquire;
and a closing write that landed with its reply lost, behind which the later start's bump failed as well. On a fifth
way a tenure stood: a start won its closing write with its registration gone, and its poll withdrew it. A shard that
served, whose record names no checkpoint yet or no longer, reads the same once its registration goes. The reads do not
tell these apart, and none of them shows that the volume is lost. Take step U1, then step U2.

Two kinds of event end a registration there. A forced detach of the volume's one attachment did on a real volume under
the cache's own driver. A boot of the instance is the second: a reboot from inside the guest and a reboot by the provider
did under the kernel's driver, and under the cache's own driver a hard reboot and a stop and start left the registration
in place. A reboot that stops the owner on its way down is unread there
([the row REGISTRATION-END](../../storage-assumptions.md#the-assumptions)). So behind a boot of the host read this state
as behind a detach.

### What parts two owner processes of one host

Three things stand between an earlier owner process of a host and the host's next start. One process holds the VFIO
group of the device's function while it lives, stopped or not, and another process's open of that group is refused
([the row ONE-GROUP-HOLDER](../../storage-assumptions.md#the-assumptions)); this was read on two shared volumes. The
lock of the state directory refuses a second start over the same directory, which is known from the code alone. Behind a
forced detach and a new attach the volume stands behind another function, and the earlier process's function is gone. On
one shared volume a restart that was stopped ahead of its page fence and woken behind the new attach answered no client
and wrote nothing to the volume, in ten of ten runs. In five of them, stopped behind its last device command, it still
wrote page 0's fence and its closing write into the store, and the next start then waited for a person. A first start
that has not bumped yet holds none of the three but the lock of its own directory: a second start from another directory
then takes the tenure, and the first one's bump is refused behind it, in five of five runs.

### Step U1: Confirm the reservation state

- **Effect:** READ-ONLY
- **Precondition:** `entries.recovery.check` reads `unheld` (a parked restart, whose entry reads
  `entries.phase` `parked` and `entries.ended` `refused` with a null tenure, where `starting` with `rerun` is no park
  and does not meet this step; a report carries that entry only while the agent's last receipt
  of the park's status is at most 3 s old, and this step's Deviation names the two further causes that leave it
  out), or the owner entry reads
  `entries.withdrawal` `unheld` with `entries.flip` false (a tenure that withdrew while serving: no recovery check
  is set, and `hold-no-holder-serving` pages on that entry where its `entries.registrants` reads `not-holder` and its
  phase reads `withdrawn`. A tenure of shared reach stays withdrawn and polling with no exit. A
  record-basis tenure, which a shard of single reach has, does not: the poll that withdraws it ends its
  incarnation as a rerun on the same turn, and the next incarnation reads the records again. A page of
  `hold-no-holder` for the same shard behind it, from the park of that next incarnation, has the same cause:
  go on with the run of this runbook that the first page opened, and open no second one).
- **Target proof:** the volume of the alarm's series is the shard record's active volume (step 2 of
  [RB-unknown-write](RB-unknown-write.md#step-2-read-the-shard-record) shows how to read the record). For the
  parked restart, read that volume's record first: `kestrike-record 'volume#<volume id>'`
  ([reading a store record](README.md#reading-a-store-record)) prints the shard it names in its `shard:` line.
  The page fires where that line names another shard than the entry's too.
- **Action:** for the parked restart, read the shard record and page 0 as
  [the state that waits for a person](#the-state-that-waits-for-a-person) lists them, and keep both as printed. Read
  `entries.registrants` and `entries.own_records` of the entry; read the reservation's
  registrants on the device: `TBD - BLOCKS EXECUTION` (no production command reads a device's reservation). That
  read is a Reservation Report and no other reservation command: a Register from another host leaves a
  registrant that the volume record does not list, and a serving owner whose poll reads one under a key that no
  ended attach carries withdraws, requests the flip and ends `retire` (`NotSole::ForeignRegistrant`,
  `Exit::Retire`). The
  two entry fields carry the judgment of a serving tenure's last Report, so the withdrawn tenure's entry holds
  them; a restart that parks on `unheld` offers an owner entry for that incarnation with both fields null. Do not wait
  for one or record two nulls for a missing entry. If the entry for that restart is in hand, read the fields as
  reported; two nulls do not show that nobody holds the reservation now.
- **Expected invariant:** no holder, and every registrant the own pair, a recorded pair of the volume record, or
  one more kind by path. For the parked restart: a registration under an ended key, an unrecorded pair that does
  not hold and whose key is the spent key of an ended attach. `admit` in `failover/restart.rs` admits such a pair
  (`ended_registrant` in `failover/records.rs`, the class `Registration::Ended`) before its NO-HOLDER-HOLD test,
  so the restart reports `unheld` beside it;
  [step F1 of RB-hold-device](RB-hold-device.md#step-f1-find-the-registration-under-an-ended-key) states the
  tests of such a key. For the withdrawn tenure the kind depends on the judgment that withdrew it, which the
  entry does not name. The serving authority's own Report admits a pair deferred within its window. The
  owner's poll admits a registration under an ended key, as the restart does, and where its read of the volume
  record returned nothing it admits every listed pair, since an unread record is no observation of the
  registrants (`poll` in `failover/poll.rs`). A registrant the poll admitted unread is not yet judged: a later
  poll that reads the record judges it while that poll still reads the withdrawing Report.
- **Timeout:** none.
- **Deviation:** a holder, or a registrant outside those pairs; for a withdrawn tenure whose store reads fail
  (`entries.store.unavailable` rises), a registrant outside them is the unread case of the invariant and no
  deviation until a poll reads the record. For the parked restart, a volume record whose `shard:` line names
  another shard than the entry's, or that the Target proof left unread: record the two records and escalate to
  `{escalation_owner}`; step U2 is not taken while the volume record names another shard. While the entry reads as in the Precondition,
  it shows on the device read of this step's Action alone; a later judgment of each path can read it. A parked
  restart issues only role reads, and its park has four ends: a stop request, a changed role other than a
  retired one, a role read that unwinds, and a role read that fails on a store client that has withdrawn, which
  ends the process as a rerun (`wait` and `wait_with` in `host/serve.rs`). A park's end starts no process. Where a
  next incarnation starts and its restart reaches Report #1, that Report judges the holder, and a later report
  that carries its entry reads its check, which step 3 routes. A report with no entry shows no outcome. A tenure of shared reach that withdrew `unheld`
  keeps its poll's cadence until a poll retires or deposes (POST-WITHDRAWAL-POLL in `failover/poll.rs`). Each poll
  judges by the last listing the owner took while that listing is at most one listing period old, and by no
  listing otherwise (`view` in `host/duties.rs`). Its authority submits no further Report unless a deposing
  command status owes one (the `pending` case below). Its polls read the last Report that completed, for less
  than one serving window from that Report's submission: the Report that withdrew it, the last one ahead of a
  withdrawal by the volume record, or one that was in flight at the withdrawal and completed behind it. Where
  that Report is unreadable, as behind a clock fault, its polls read none. A holder that appears on the device
  behind the last Report of that tenure is judged by no later poll of it, and the read of this step's Action
  alone shows it; the
  rest of this Deviation reads its outcomes. The stop and restart of an owner process is `TBD - BLOCKS EXECUTION`. Escalate to
  `{escalation_owner}` with the read. For the parked restart, read the shard record again while the entry stands
  as well as behind a report that lacks it: the park stays through a role read that returns a retired role, so a
  standing entry does not show what the record names. A later report with no such entry does not show that the
  park ended ([an entry that a report leaves out](README.md#an-entry-that-a-report-leaves-out)). Among its causes are
  three: the agent's last receipt of the park's status is older than 3 s, as where its process stopped or a park
  call and the role read behind it together outlasted that bound; a later status of the volume replaced the parked
  status, as a successor incarnation's does; or the report held 128 entries without it. Keep the report that carried the entry.
  Where the record's owner changed, return to step 2. Where its active volume is no longer the entry's, the entry
  states the earlier hold on that volume: keep it and return to step 1 for the active volume. Otherwise escalate
  with both, the volume retained. For the
  withdrawn tenure: `entries.flip` turns true or `retirement-requested` pages: open [RB-retirement](RB-retirement.md);
  a later tenure appears in the shard record: record it, and stop once the owner it names passes [the serving check](README.md#the-serving-check), since a record can name an owner that does not serve; where it does not pass within `{recovery_wait}`, read the record again and resume this shard's pass at step 1; `entries.hold` reads `pending` or `superseded`: a
  deposing command status followed the hold and the withdrawal keeps `unheld`. With `pending` the Report that
  judges the holder after the status is owed (STATUS-REJUDGE), and `entries.flip` turns true when it shows a foreign
  holder while the flip is open; otherwise the tenure stays withdrawn and polling while its authority is open
  (`withdrawn` in `host/serve.rs`), and this step still applies. With `superseded` a successor observation followed
  the status and no rejudge runs; the process ends `deposed` when the observation named a later tenure, and as a
  rerun at the owner's next poll otherwise.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the report fields; for the parked restart also the shard record and the volume record as printed,
  or that the volume record was not read; behind a report that lacks the entry, the report that carried it and the
  shard record read again; and each escalation's record.

### Step U2: Operator exit of an unheld reservation

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** step U1 holds on two reports in a row, with a Reservation Report of its own behind each, and the
  volume record that step U1 read names the
  entry's shard. The shard record states shared reach, and across the two reports it names this host owner at one
  generation, attempt and active volume. `{approver}` checked these reads.
- **Target proof:** the shard record, read once more right before the act, has not moved since the first report, and
  it names a spare that passes the Target proof of
  [RB-retirement step 6](RB-retirement.md#step-6-exit-b-declare-the-loss). Where it moved, or a later report no longer
  reads the refusal, start again at step U1's first report.
- **Action:** `TBD - BLOCKS EXECUTION`. No code ends this hold, and the act that ends it for a person moves the
  shard off the volume: exit B of [RB-retirement step 6](RB-retirement.md#step-6-exit-b-declare-the-loss), whose
  other reads all stand. It waits for that step's release command and for its release of one checked round. The park
  raised no retirement request, so for this step the command builds the request from the shard record that both
  persons read: its shard, its `(g, owner, E)` and its active volume. It carries those four into every round and
  refuses, ahead of the round's first write, a shard read that differs in one of them, on the first round and on
  every retry: `flip_for` by itself admits a recovering request at `E + 1` too (`Retirement::admit`).
  The ground is that nobody held the reservation at the refused start's one read of the device. Two reports of its
  park carry that read twice and are no second read of the device, so they license no flip: only the Reservation
  Report of step U1 shows who holds, at its own sample, and that read is `TBD - BLOCKS EXECUTION` as this act is. The
  two reports show no more: they end no tenure, they do not
  say that a former owner has stopped answering, and they say nothing of the volume's
  health. What ends a former owner's answers is a wait. On the parked path both reports repeat the one refusal, so the
  wait counts from neither of them. The flip goes out no earlier, counted from the receipt of the second independent
  Reservation Report of step U1, than one serving window of the shard's owner (`window_us` of the owner's file, the
  longer one where that setting changed between two processes of the host) and the margin by which the clock that
  counts this wait can run ahead of the clock that counts that window. The command holds the wait itself. No text of
  this repository bounds that margin, and while it stands unbounded this act stays blocked, also once the command
  exists.
  Behind the wait no former tenure answers a client. A tenure answers only
  inside the window that a Report showing its own pair as the holder opened (WINDOW-IS-AVAILABILITY in
  `failover/serving.rs`), and a former owner on another host was detached before the shard record named this host
  (TAKEOVER-FENCE in `failover/takeover.rs`). A former owner's late write lands on the displaced volume alone: the
  flip gives the shard its next generation on a volume that no tenure wrote, whose owner fences every coverage page
  ahead of its first fill. The shard starts cold there, and what the displaced volume held is given up. A takeover
  that commits ahead of the flip moves the record's version, and the flip then writes nothing: that loss goes back
  to both persons for fresh reads. Behind the flip, retire the displaced volume under the request's shard. It is
  never named a spare again, also where that retirement was interrupted.
  This step covers both roads on which the last attachment ended: a detach of the volume's only attachment by a
  person, and the loss of the shard's only host with no standby enrolled, behind which the host that the loop names
  next moves the shard record to itself, refuses `Holder(Unresolved)` since nobody holds, and parks at its own
  restart. Until the command exists, retain the volume, take this step's evidence and escalate to
  `{escalation_owner}`, with the ask for a spare where the shard record names none. Make no reset, registration or
  detach by hand meanwhile: this procedure names none, and no event that the row REGISTRATION-END reads gives the
  restart a holder.
- **Expected invariant:** the volume stays retained until the flip commits. Behind the flip the shard record names
  the spare active at the next generation.
- **Timeout:** none.
- **Deviation:** the record names no spare, or the shard states single reach: stop and escalate to
  `{escalation_owner}`.
- **Retry or reconcile:** the rule of RB-retirement step 6, behind fresh reads of this step's Target proof.
- **Rollback or roll-forward:** none; a flipped record names the spare active for good.
- **Evidence:** both persons, the two reports' entries, the Reservation Report behind each, the shard record and the
  volume record as printed, the
  volume's attachment listing, and the escalation record.

## A restart held on a store error

Alarm `hold-store` (slug `RB-hold-store`): the restart refused at a check that carries a store error other than
`unknown` and holds (`Check::Bump`, the lineage arm's `Reread` or `Confirm` of a failed read, a coverage fence
that failed on a store error, or the restart's closing write, `Check::Confirm`). The hold retains the volume. A hold whose incarnation ended `Exit::Held` ends at
the rerun after the store answers again. One hold of this section parks and has no rerun: a coverage fence that
failed with store class `codec` or `absent` (`entries.ended` `refused`; `restart_exit` in `host/recover.rs`),
since it would refuse again on every rerun over the same pages. A bump or a closing write that the store client returned
as unknown, as behind a throttle, is no hold of this section: its class is `unknown`, `unknown-recovery-write` pages it,
and the next start sends a bump of its own. A lab `run` that such a write ended with status 9 has no next start ahead of an operator's `reset`, which empties the records. Leave a supervisor that runs as it is, and read the table's throttled writes as
[RB-store-degraded](RB-store-degraded.md#what-the-code-does-during-an-outage) states. The rerun bumps from the same `E` when the refusal
came before the bump, and from the next `E` after a bump the store committed: an acknowledged bump, or a bump
refused `log` or `regression`, which the client returns only after the commit (`bump_target` in
`failover/restart.rs`; NoEpochReuse). Where the host is the target of a planned handoff whose action the deploy
gate still holds, a rerun that bumps from the next `E` leaves the gate no release of the action, unless a tick
of the gate made the reading of condition 6 before the committed bump: after this procedure go to
[RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4, condition 6.

A bring-up held on a refused warm load, or on one that ended `collided` or `metadata-failed` behind its account,
is no hold of this section, and the host code builds its final status when `VolumeEntry::held_load` accepts the
entry (`held_load_status` in `host/recover.rs`; the rows `load-refused` and `retention-damage` of
[RB-route-recovery](RB-route-recovery.md)).

One hold of this section turns its host's health bit by its final status: a restart held on a bump that
was not sent (`Refusal::Unsent` in `storage/store/contract.rs`; class `refused`, check `bump`, next `hold`). The
host code builds that incarnation's final status as it does for the unknown bump (`held_status` in
`host/recover.rs`), the agent latches it, and each report seals its diagnostic entry (`VolumeEntry::held_unsent`
in `failover/report.rs`), but for one that [leaves an entry out](README.md#an-entry-that-a-report-leaves-out), so `hold-store` pages on it. An entry that is missing here, or behind any other hold of this section, shows nothing: record it as not read and take [step 2](#step-2-read-the-owners-recovery-fields) with the shard record alone. While the latch stands the host-health rule reads the
process held, and a standby the record names on another host takes the shard over, as behind the unknown bump
([RB-unknown-write](RB-unknown-write.md)). The entry's tenure is the `(g, 2E)` of the record the restart read,
and the bump reached no record. The record leaves that `E` by another write alone: an earlier restart's bump
of unknown outcome that commits behind the hold moves it to `E + 1`. The reconciler reads the entry as no owner entry,
so the entry gives the shard's row neither a blocker nor a class: the row's `class` is the one its state fixes, then `Fresh` where the loop reads the owner's host lost (`Blocked` under step 1's row of a lost owner whose standby's host the loop does not read), then the class of a successor owner's own entry at the
record's tenure while that owner's report is fresh, then `Silent`. The deploy gate reads the hold all the same:
on a shard it watches an action of, its view reads this entry in the owner's last report as `RestartHeld`
(`observe::ShardRecords::unsent`, read by `owner_hold` in `failover/zone_loop/plan.rs`), and
the gate halts `restart-refused` ([RB-wave](RB-wave.md#step-5-a-halted-wave)) while the row prints no `RestartHeld`.

Every other hold of this section whose incarnation ended `Exit::Held` hands its host a final status
(`held_status` in `host/recover.rs`), three holds apart: a bump for which the store client returned a denial, a
rejection or a failed condition reads class `refused` as the bump that was not sent does, and the host code builds no
final status for it. A bump throttled first and then refused or not sent returns as unknown and is none of the three.
The agent latches each other hold's status and each report seals its entry through the next
incarnation's `Starting` status, but for one that [leaves it out](README.md#an-entry-that-a-report-leaves-out). So
`hold-store` fires once for a fault whose reruns each end inside the restart
grace where every accepted report of that time carries a match for the row. The grace counts from the first `Starting` status labelled held that the agent takes behind the latched
status, and the count ends where the agent takes the next final status, which replaces the latched one. The
supervisor of a lab build also gives its agent a notice of a later incarnation's first status that it refuses
for its link version, and the grace counts from that notice where the agent took no labelled `Starting` status
ahead of it; no default build gives a notice. A rerun
whose final status the agent does not
take, because the cell replaced it untaken or its hand-over was abandoned, leaves the count running through the
rerun behind it. The entry ends where the agent takes no final status for a whole grace behind that first
labelled `Starting` status or that notice: a refused run longer than the grace ends it, and so do reruns that
together outlast
it while the agent takes no final status of them. The row fires again only where an accepted report of the
host holds no match for that shard and volume ahead of one that does: between the latch's end and the next final status the agent takes, or, while the latch stands, in a report that leaves it out. A sync that supports the latch no longer and an agent restart end the entry
as well, and so does, on a lab host, the emptying of the supervisor's record file while its supervisor runs, which a `reset` of the store makes, and every other cut that leaves that file shorter than its supervisor's own appends left it, since that supervisor's agent then reads its record shorter and drops the statuses it holds of the volume; a final held status that reaches that agent behind the emptying can latch anew. So a report without the entry shows neither a rerun nor a cleared fault. The agent leaves
a status row of the held incarnation as it stood. Over an earlier incarnation's row, or with no row of the
volume, it writes a `Starting` row of the held incarnation at the receipt, labelled held where a latch of the
volume stood; where the shard record names a standby on another host, the health bit reads that row as it reads
that incarnation's `Starting` status where the agent took it. The reconciler reads the entry as the
owner's entry at the record's tenure: the blocker of its check (`entry_hold` in `failover/zone_loop/plan.rs`)
and the class `Blocked`. For those three the
host's reports hold no entry of the shard, as for an owner process that stopped publishing: the host part's
`producer.missing` counts the volume (`producer-missing`) and the shard's row reads the class its state fixes, then `Fresh` where the loop reads the owner's host lost (`Blocked` under step 1's row of a lost owner whose standby's host the loop does not read), then the class of a successor owner's own entry at the
record's tenure while that owner's report is fresh, then `Silent` (`shard-silent`), both on the telemetry route.

An entry of the shard that the agent took before the hold leaves the reports first. The agent keeps the last
status it took of a volume, whichever incarnation published it, and seals that status's entry until a later
status of the volume replaces it (`receive` in `host/agent.rs`), until the final status of a bring-up held on a
`collided` or `metadata-failed` load latches for the volume, which `receive` takes with no status row, or until
the status is `STALE_US`, three status
periods, past its arrival (`fresh_at`). A latched entry of an earlier run stands outside that bound: each rerun
held on one of the three bumps publishes a `Starting` status labelled held and hands over no final status, so
the earlier run's entry can stand in the reports for up to the restart grace behind the first of those
statuses, and step S1 then reads the earlier run's class. A second entry stands outside it, and no latch keeps
it: the final entry of a bring-up that held short
of `Live` on a detected suspend, on a first format held back or on a root of an unsupported version is the
volume's one entry in the first report the agent seals behind the end, also behind a later status that names no
tenure, and stands in no report behind that one (`leave` and `seal` in `host/agent.rs`). An incarnation's `Starting` status, which its starter publishes before the
recovery runs (`recover` in `host/recover.rs`), holds no entry for the agent to seal (`Status::idle`;
`own_entry`): the held incarnation's replaces an earlier incarnation's status, and the rerun's replaces a status
the held incarnation published behind its own. While the agent seals the entry, `producer.missing` leaves the
volume uncounted unless the entry credits no owned role (`seal`): an entry of phase `Standby`, a final held
entry, and the final entry of an incarnation that ended ahead of serving, which names no tenure under a phase
other than `standby`, `parked` and `held`, credit none; and the shard's row reads the class of the
owner's entry at the record's tenure (`class` in `failover/report/status/build.rs`). So the producer's gauge
shows the hold once an entry that credits the volume has left the reports, and the shard's row once the entry at
the record's tenure has left them: an entry that credits no owned role masks nothing in the gauge, and one that
names no tenure masks nothing in the row.

For those three holds step S1's precondition has no entry to read, and no report names the hold's class. One cause has a source
outside the report, the read of the writer principal's denied calls, which is `TBD - BLOCKS EXECUTION`. It shows a
write of the restart that the store denied, for a bump a denied write under the shard record's key `shard#<shard>`
(`text` in `storage/store/dynamo.rs`), and that request's class is `refused` (`Refusal::Denied`; `classify`): step S1 admits the hold by that call where that write, the bump or the restart's closing write, sent no other request. A denied call shows its own request alone. Either write, throttled first and then denied, returns as unknown and can have committed, so where an earlier request of the same write stands beside the denied one, or the read does not show whether one does, take the outcome as unknown and open
[RB-unknown-write](RB-unknown-write.md). Escalate to `{escalation_store}` with the denied call in either case. A
denied read shows in the same read and is no evidence of a refused write: the client reads every failed read
`unavailable`, denied or not (`read`). A hold with no denied write of its restart
has no source for its class. The store route's rows do not show it: its report rows read an entry of the shard,
and its status rows read the reconciler's own store reads (`store-unread`). For such a hold the two telemetry rows
are the only signal: follow [RB-route-telemetry](RB-route-telemetry.md) from them, and take no class on a guess.

### Step S1: Check the store

- **Effect:** READ-ONLY
- **Precondition:** `entries.recovery.store` names a class other than `unknown`. A hold with no entry meets it
  by a denied write of its restart in the read of the writer principal's denied calls, which is
  `TBD - BLOCKS EXECUTION`: the class is then `refused`, unless another request of the same write stands beside it or the
  read does not show whether one does (the paragraph ahead of this step).
- **Target proof:** the class and the shard; for a hold with no entry, the denied call's key, which names the
  shard.
- **Action:** read the class (`StoreError` in `storage/store/client.rs`):
  - `unavailable` (a read returned no value): follow [RB-store-degraded](RB-store-degraded.md) from its step 1.
  - `refused` (a write did not commit): the label covers a condition that did not hold, a rejected request, a
    denied principal and a write the client did not send (`Refusal` in `storage/store/contract.rs`), and the
    report does not say which. A lost exact-version race needs no outage: the next rerun reads the record again,
    and its bump settles it. A write the client did not send ended at the host's credential refresh, name lookup,
    connect to the store or TLS handshake, before its first request byte (`Refusal::Unsent`): that write did
    not commit, and the
    rerun reads the record again before its bump. A held restart's entry of this class (`entries.phase` held,
    `entries.ended` `held`, check `bump`, next `hold`) is that hold: the host builds a held final status for no
    other refused bump. Check `confirm` with next `hold` is a restart's closing write: behind its last page fence a
    restart whose shard record named no checkpoint writes that record once more on the version of its own bump
    (`close` in `failover/fresh.rs`). Another writer's commit of the record between the two refuses it: the restart
    took no tenure, and the next start bumps from the next `E`. A first acquisition's closing write that the store
    refused reads kind `fresh`, check `confirm` and next `restart`, and no alarm row reads that entry
    ([a fresh acquisition that refused with no retirement request](#a-fresh-acquisition-that-refused-with-no-retirement-request)).
    A fresh first acquisition whose bump lost its condition or was not sent holds nothing
    and reruns, and the host builds its final status with an entry of this class that reads `entries.phase`
    `starting`, `entries.ended` `rerun`, kind `fresh`, check `bump` and next `stop` (`fresh_rerun_status` in
    `host/recover.rs`). A hold that recurs with `refused` on the rerun, while the shard record's `ver` stands
    still between two reads ([reading a store record](README.md#reading-a-store-record)), is a rejected or denied
    write, or one that still ends before it is sent: check the table as
    [RB-store-degraded](RB-store-degraded.md) step 1 does, the writer principal's permission, and the host's path
    to the store and its instance role's credentials; the read of that principal's denied calls is
    `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_store}` with the record, the class and, for a hold with no
    entry, the denied call.
  - `regression`, `namespace`, `log` and `withdrawn`: the host's store client withdrew; read the host's
    `entries.watermark` and the store route's rows (`store-regression`, `store-instance-change`). Where
    `entries.watermark` names `log`, or a held restart's entry, which reads `entries.watermark` unavailable,
    reads `entries.recovery.store` `log`, follow
    [RB-store-degraded](RB-store-degraded.md#a-host-owners-failed-watermark-log).
  - `absent` (no record under the key), `codec` (the bytes do not decode), `stale` (the record moved off the
    read), `successor` (the value to write breaks a record rule; no request was made), `flip` (the read value admits
    no flip; no request was made) and `attempts-exhausted` (`E` at `ATTEMPTS_MAX`, or a planned transfer at
    `ATTEMPTS_MAX - 1`): read the record the refused check read, which `entries.recovery.check` names, and escalate
    to `{escalation_store}` with it ([reading a store record](README.md#reading-a-store-record)). `bump` read the
    shard record, and a restart's `confirm` writes it. `recorded-holder`, the lineage arm, read the volume record and then the shard record. `coverage`
    read the shard's coverage pages, keys `page#<shard>#<page>`, and the entry does not name the page; with
    `absent` or `codec` it parked, so go on to [a coverage fencing refusal](#a-coverage-fencing-refusal).
- **Expected invariant:** no write by the operator.
- **Timeout:** `{store_wait}`.
- **Deviation:** the store answers and the hold recurs on every rerun: escalate to `{escalation_store}`. The next
  report holds no entry of the owner: that is no evidence that the hold ended. Leave the step open until the owner
  that the shard record names passes [the serving check](README.md#the-serving-check).
- **Retry or reconcile:** the supervisor reruns a process that ended held; nothing for the operator. A parked
  coverage refusal has no rerun and ends at the escalation of
  [a coverage fencing refusal](#a-coverage-fencing-refusal).
- **Rollback or roll-forward:** none.
- **Evidence:** the store class and its source, the entry or, for a hold with no entry, the denied call with its
  key and time; the store route's rows.

## A suffix-only record

Alarm `suffix-only` (slug `RB-suffix-only`). The shard record names suffixes and no checkpoint. The restart
refuses before any write with no flip and no recovery hint; every restart and takeover of the record refuses the
same way, and the shard stays unavailable until an operator rewrites the record or its volume is replaced
(`Check::SuffixOnly`, `failover/restart.rs`). The owner's restart cannot fire the row yet: it parks, publishing
nothing behind its `Starting` status, so it reports no X1 entry. This page comes from the standby host's entry;
the owner host holds no entry for the shard.

That is a shard of shared reach. Read the shard record's `reach:` line first
([reading a store record](README.md#reading-a-store-record)). Where the record states single reach, the page is a
park of `SingleReachCheck::SuffixOnly`, of a restart ahead of its bump or of a fresh acquisition behind it, which no
takeover and no replacement serves: retain the volume and go to
[a single-reach sequence that refused](#a-single-reach-sequence-that-refused). Where the reach cannot be read,
escalate to `{escalation_owner}`.

### Step X1: Confirm the record

- **Effect:** READ-ONLY
- **Precondition:** `entries.recovery.check` reads `suffix-only`, and the shard record states shared reach.
- **Target proof:** the shard record of the alarm's shard.
- **Action:** read the shard record ([reading a store record](README.md#reading-a-store-record)) and confirm it
  names suffixes and no checkpoint.
- **Expected invariant:** the volume stays active and retained.
- **Timeout:** none.
- **Deviation:** the record names a checkpoint: the refusal came from an earlier read; return to step 2.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the decoded record.

### Step X2: Exit of a suffix-only record

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step X1.
- **Target proof:** step X1's record version.
- **Action:** `TBD - BLOCKS EXECUTION`. The exit follows the suffix-damage decision (E-4); no command
  rewrites a shard record.
- **Expected invariant:** no rewrite of the record and no replacement without that decision.
- **Timeout:** none.
- **Deviation:** stop; escalate to `{escalation_owner}`.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.

## A recorded-holder hold

A plain restart refused on a recorded holder reads kind `restart`, check `recorded-holder`, next `hold` and fires no
row; the reconciler shows it as the blocker `RecordedHolderHold` on the shard's row (`zone_loop/plan.rs`). The row that
tickets a shard that stays blocked this way is `shard-blocked`. A restart refuses `unfenced` in its place for a holder
whose latest entry is ended with no mark. That restart ends `Exit::Held` ahead of its bump and hands its host a final
status (`held_status` in `host/recover.rs`), which the agent latches. Each report, but for one that [leaves an entry out](README.md#an-entry-that-a-report-leaves-out), then seals the owner's entry with
phase held, kind `restart`, check `unfenced`, next `hold` and the tenure `(g, 2E)` of the record the restart read, and
the reconciler shows the same blocker for it (`recorded_holder` in `zone_loop/plan.rs`). The active volume's record
shows the holder, by the second item below. Where that status reached no report, the shard's row names no blocker.

The code ends it this way (RECORDED-HOLDER-HOLD in `failover/restart.rs`):

- A restart whose shard record names this host owner and whose Report #1 shows another host's recorded pair
  holding takes the lineage arm with no operator step where the volume record pins that pair to its host's live
  attach or to the ended entry the takeover fence marked (`VolumeRecord::preemptable` in `failover/records.rs`):
  it bumps `E`, registers its own pair when Report #1 listed
  none, rereads the record, preempts the holder's key and confirms with Report #2. A handoff target, a successor
  whose takeover committed with an unknown reply, and a tenure that withdrew under another host's recorded holder
  take this arm over such a pair. A Report #1 that lists no record of the own pair and counts `owner.registrant_max` registrants
  refuses the arm before its bump (`Lineage::Full`, REGISTER-ROOM), consumes no `E` and pages
  `hold-recorded-holder` ([RB-hold-device](RB-hold-device.md#a-full-registrant-table)). The hold remains only when a
  step of the arm fails; that pages `hold-recorded-holder` when the
  Register, the preempt or Report #2 failed ([RB-hold-device](RB-hold-device.md#the-lineage-arm-refused)), and
  shows as this blocker when the arm was superseded or an observed Report #2 refused; a failed reread of the
  arm pages `hold-store` ([the store hold](#a-restart-held-on-a-store-error)). Each refusal of the arm consumed
  one `E`, and the rerun takes the arm again at the next `E` while the recorded holder still holds. A refusal
  behind the arm's preempt and Report #2 recurs with no further `E` in these two cases, among others. Where the
  shard record the arm
  read last names a checkpoint the volume record's layout cannot hold, the arm refuses its confirmation
  (`Lineage::Confirm` of `Check::Named`, LAST-READ-JUDGED), which reads this blocker at the bumped `E`, and the
  rerun over that record refuses `named` with next `stop` ahead of its device and its bump and parks. Where the
  volume record read behind Report #2 shows this host's own entry ended, as an End of the takeover fence leaves it,
  the arm refuses its confirmation (`Lineage::Confirm` of `Check::Local(Local::Ended)`, ENDED-GRANTS-NOTHING), which
  reads this blocker at the bumped `E`, and the rerun refuses `local` with next `stop` at its record checks, ahead
  of its device and its bump, and parks. Either park publishes nothing behind its `Starting` status, so the held
  entry leaves the reports once the restart grace has passed behind that status. Where the host is the target of a planned handoff
  whose action the deploy gate still holds, that consumed `E` leaves the gate no release of the action, unless a
  tick of the gate made the reading of condition 6 before the arm's bump: after this procedure go to
  [RB-handoff](RB-handoff.md#step-4-verify-the-target-serves) step 4, condition 6.
- A recorded holder of another host whose latest entry on the volume, the one that names the pair, reads ended with no mark behind it does not take the arm: the restart
  refuses `unfenced` ahead of its bump, on every rerun, and asks for no flip. The zone loop ends no attach of a
  former owner that holds its pair before the new owner serves (`end_deferred` in `failover/zone_loop/plan.rs`). So the
  state comes from a takeover fence's end that committed while a planned handoff was under way, or from the end the
  plan gives a full volume (`Zone::crowded`, same file) ahead of the new owner's restart. It ends with no operator
  step where the loop names a standby for the shard: that standby's nomination starts the fence of this host, and its
  takeover preempts the former owner's pair. The fence marks the former owner's entry as well, and a rerun of this
  host's restart that starts behind that mark, ahead of the end of its own entry, takes the lineage arm and serves.
  With no further host that can take the role, the shard stays down under
  the tickets `no-standby-past-target`, `attach-closed` and `shard-blocked`, or `shard-silent` in place of
  `shard-blocked` where this host's report holds no entry for the shard, and `shard-unserved` pages once nobody has
  served it for longer than its bound ([RB-shard-unserved](RB-shard-unserved.md)).
- A recorded holder of this host's own earlier attach seen at Report #1 does not take the arm, and neither does
  another host's recorded pair that the volume record pins to any other entry, such as an attach its host
  detached or an entry behind its host's later attach. The restart refuses
  `recorded-holder` at Report #1 with no bump, no Register, no preempt and no retirement request. The hold recurs
  while that holder holds, and ends by the fresh-host attach or by a designated standby's takeover, whose Report #1
  admits a holder the volume record lists for a host other than the standby's own under
  SUPERSEDED-TENURE-PREEMPT (`failover/takeover.rs`).
- A holder seen at Report #2 of the self preempt ends at the rerun, whose Report #1 judges that holder by the three
  entries above while the record names this host owner.

### Step R1: Observe the hold's recovery

- **Effect:** READ-ONLY
- **Precondition:** blocker `RecordedHolderHold`, or `entries.recovery.check` `recorded-holder` or `unfenced` with kind
  `restart`, or an owner with no report entry for the shard while the active volume's record holds another host's pair
  under a latest entry that reads ended with no mark (a restart refused `unfenced` whose final status reached no
  report), or the owner entry reads
  `entries.withdrawal` `recorded-holder` with `entries.flip` false and no
  recovery check (a tenure that withdrew while serving). The plan reads that label as the same hold
  (`recorded_holder` in `zone_loop/plan.rs`), so the shard row can carry the blocker for it, and
  `registrant-foreign` pages on the entry itself.
- **Target proof:** the shard row and the owner entry.
- **Action:** watch the owner entry's `entries.recovery.attempts` and `entries.recovery.kind` across reports, and
  the shard record's `(g, owner, E)` across reads. If this process kept the volume's recovery status from its
  standby wait, the count for this writer boot includes the takeovers that wait started, up to the count's maximum.
  A stopped takeover did not advance `E`. For the withdrawn tenure also read `entries.flip`,
  `entries.hold` and `entries.ended` of its entry on each report.
- **Expected invariant:** either `E` rises with each rerun of the lineage arm, or the shard record moves to its
  standby (a takeover) or to a fresh host. Over a holder whose entry on the active volume's record reads ended with no
  mark, `E` stays while the mark is missing; behind a fence's mark either can come. Behind an arm's confirmation
  that refused a checkpoint the layout cannot hold, `E` stays at the arm's bump: the rerun refuses `named` ahead
  of its own bump and parks. The withdrawn tenure comes to the first of these by a rerun: the
  owner poll that reads a shard record still naming the tenure ends the incarnation (`Rerun::RecordedHolder` in
  `host/exit.rs`, returned by `act` in `host/duties.rs`), the next entry reads `entries.ended` `fault`, the label
  behind each served tenure that ended with no plan, and the next
  incarnation's same-host restart takes the lineage arm where the holder's pair passes the first entry above,
  refuses `unfenced` where the second entry names the pair, and refuses `recorded-holder` again where neither
  does. Until a poll reads such a record the tenure stays
  withdrawn and polling (`withdrawn` in `host/serve.rs`).
- **Timeout:** `{takeover_wait}`: the fence's mark, ahead of which no takeover writes, stands two settle
  periods and two ticks behind the loop's detach at the earliest, 620 s at the default configuration.
  Where the volume's listing already omits the instance the loop requests no detach, and no call starts that count: read the recorded mark and the listing, as [step T2](#step-t2-stop-the-stalled-owner-process) states. `shard-blocked` tickets after three reports of class `blocked`. A firing of
  the row ends at a status that counts no blocked shard, and it fires again only once 30 consecutive statuses
  have counted none (`again` of the row in `failover/report/alarms.json`): a count that returns sooner
  resumes the ended firing and raises no second ticket. The row reads the zone's count, so another shard that
  becomes blocked inside those 30 statuses raises no ticket of its own: read the `shards` rows of the status.
- **Deviation:** no takeover and no fresh attach follows while the hold recurs: the fresh-host attach is a
  reconciler step behind `StandbyGate` (`TBD - BLOCKS EXECUTION` on this tree; see [RB-activation](RB-activation.md)).
  Escalate to `{escalation_owner}`. `E` stays at the arm's bump, the owner's entry leaves the reports and the shard
  record names a checkpoint the volume record's layout cannot hold: every takeover of the record, and every restart of
  it that passes its record checks and its local-record step, refuses `named` until an operator rewrites the record or
  its volume is replaced (`Check::Named` in `failover/restart.rs`); escalate to `{escalation_owner}` with the two
  records. For the withdrawn tenure: `entries.flip` turns true or `retirement-requested`
  pages: open [RB-retirement](RB-retirement.md). `entries.ended` reads `deposed`, or a later tenure appears in the shard record: record it, and stop once the owner it names passes [the serving check](README.md#the-serving-check); where it does not pass within `{recovery_wait}`, read the record again and resume this shard's pass at step 1. `entries.hold` reads `pending` or `superseded`: a deposing command status
  followed the hold, and the withdrawal keeps `recorded-holder`. With `pending` the Report that judges the holder
  after the status is owed (STATUS-REJUDGE). When it comes before the rerun and gives a retirement trigger that
  no hold rule covers (RECORDED-HOLDER-HOLD, NO-HOLDER-HOLD, LAPSE-UNVERIFIED), `entries.flip` turns true while
  the flip is open (`Cause` and `withdraw` in `failover/serving.rs`); a Report that one of those rules covers
  requests no flip, and the tenure ends by the rerun of the invariant. With `superseded` a successor observation
  followed the status and no rejudge runs; the process ends `deposed` when the observation named a later tenure,
  and as a rerun at the owner's next poll otherwise. The entry keeps `recorded-holder` with `entries.flip` false
  and no `entries.ended` past the timeout: no poll read a shard record that names the tenure; read
  `entries.store`, and escalate to `{escalation_owner}` with the entries.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the report sequence and the record reads.

## A tenure withdrawn on an unverified registrant

`registrant-foreign` (page) and `withdrawn-unverified` (ticket), from the ownership guide: a registrant's deferral
lapsed and the owner stopped serving with no flip request (`entries.withdrawal` `unverified`, `entries.flip` false;
LAPSE-UNVERIFIED in `failover/serving.rs`). The owner's process keeps running and keeps its periodic Report, and
the owner's poll judges the lapsed pair (`failover/poll.rs`). The shard is not served while the judgment is open.
It ends in one of three ways (`withdrawn` in `host/serve.rs`):

- The poll retires the volume: a Report inside its window lists the pair and a volume record read after it does
  not admit the pair. The entry reads `entries.flip` true, and `retirement-requested` pages
  ([RB-retirement](RB-retirement.md)).
- The lapse verifies: the shard record names the tenure beside a volume record that admits every deferred pair,
  or a conclusive Report in the window lists none of them. The incarnation ends `Rerun::Withdrawn`, and the next
  one runs the same-host restart.
- A later tenure shows: the process ends `Deposed`, and the pass ends once the owner of that tenure passes [the serving check](README.md#the-serving-check).

### Step L1: Watch the poll's judgment

- **Effect:** READ-ONLY
- **Precondition:** the owner's entry reads `entries.withdrawal` `unverified` with `entries.flip` false.
- **Target proof:** the host, shard and volume of that entry.
- **Action:** read `entries.withdrawal`, `entries.flip`, `entries.registrants`, `entries.serving` and
  `entries.ended` of the entry on each report ([reading a host report](README.md#reading-a-host-report)), and the
  shard record's `(g, owner, E)` across reads ([reading a store record](README.md#reading-a-store-record)):
  `kestrike-record 'shard#<shard>'` prints them in its `generation:`, `owner:` and `attempts:` lines. A later
  tenure in those lines also shows as `entries.ended` `deposed`, or as an entry of the shard in a fresh report,
  this host's own included, that reads `serving` at a later `entries.tenure`.
- **Expected invariant:** the entry requests no flip and serves nothing until one of the three ends above; the
  volume stays, and no step of an operator changes the registrants.
- **Timeout:** 30 reports of `unverified`, the window of `withdrawn-unverified` (an assumed number of the alarm
  catalog).
- **Deviation:** `entries.flip` reads true: follow [RB-retirement](RB-retirement.md). The entry reads a recovery check
  after its rerun: return to step 3. `entries.ended` reads `deposed`, or a later tenure serves: the third end; the
  entry can keep `unverified` and `entries.flip` false, and the poll's judgment is over. Stop when the owner of
  the later tenure passes [the serving check](README.md#the-serving-check); when it does not by the timeout, resume this shard's pass at step 1. The withdrawal stays `unverified` past the timeout with neither: the poll needs a Report inside its
  window and a volume-record read after it, so a store that fails those reads keeps the judgment open
  (`entries.store`); escalate to `{escalation_owner}` with the entries and the record.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the report sequence and the record reads.

## A tenure withdrawn with no flip request and no hold

`registrant-foreign` (page), from the ownership guide, with `entries.flip` false and an `entries.withdrawal` other
than `recorded-holder`, `unheld` and `unverified`. `enumeration-foreign` (page), from the ownership guide, with
`entries.flip` false and an `entries.withdrawal` other than those three, whatever `entries.registrants` reads: the
entry carries the
listing's check whatever the poll decided (`owner_listing` in `failover/poll.rs`), and a listing that reads
`foreign` or `duplicate` requests the flip only while the tenure's flip is open (`Machine::flip_open` in
`failover/serving.rs`), so this tenure closed it first. Step 3 also sends here an entry with no recovery check
whose `entries.withdrawal` reads `conflict` or `preempt-aborted` with `entries.flip` false, whatever its
registrant label. `entries.registrants` is the judgment of the last evaluated
Report, and the entry keeps it across a withdrawal it does not explain (CLOSED-LABELS in `failover/report.rs`).
The tenure holds no flip request: its cause requests none (`requests_flip` in `failover/serving.rs`), or a
successor observation or a planned exit closed the flip first. It ends at its next serving turn by the rows of
`ended` in `host/serve.rs`. `entries.hold` and `entries.withdrawal` tell the cases apart:

- `entries.withdrawal` `conflict` or `preempt-aborted` with `entries.hold` `pending`: a deposing command status
  withdrew the tenure, and the Report that judges its holder is owed (STATUS-REJUDGE). When that Report shows a
  foreign holder while the flip is open, the entry reads `entries.flip` true and `retirement-requested` pages
  ([RB-retirement](RB-retirement.md)). Otherwise the incarnation ends as a rerun, and the first Report of the
  next incarnation's same-host restart judges the holder.
- The same withdrawal with `entries.hold` `superseded`: a successor observation followed the status, and no
  rejudge runs (`SupersededRequestsNoFlip`). The incarnation ends `deposed` when the observation named a later
  tenure, and as a rerun otherwise.
- The same withdrawal with `entries.hold` `held`: the serving loop publishes no such reading. The turn that
  takes the status ends the incarnation as a rerun while the hold reads `pending` or `superseded`, before a
  Report can judge the holder (`withdrawn` in `host/serve.rs`). For a status withdrawal only an outstanding
  planned transfer would keep the tenure past that turn, and a transfer is recorded only under a `planned`
  withdrawal (`transfer_submitted` in `net/owner.rs`), a cause that no later status replaces (`withdraw` in
  `failover/serving.rs`). An entry that reads it is unexplained: escalate to `{escalation_owner}` with the
  entry.
- `flipped`, `newer-fence` or `later-tenure`: the withdrawal itself observed a successor, with the same two ends.
- `holder-volume`: a record-basis tenure read a holder that names another volume than the one its bump committed
  (`Cause::HolderVolume` in `failover/serving.rs`). The cause requests no flip and names no successor, and the
  incarnation ends `fault` with the text `duties: the holder names another volume than the bump committed`
  (`withdrawn` in `host/serve.rs`). In the serving loop the duties' guard reads the same mismatch first and ends the
  incarnation with the same fault text (`Duties::turn` in `host/duties.rs`), publishing an idle status with no
  entry for the shard, so an operator reads either this entry or that fault text with no entry. This label skips
  step W1: escalate to `{escalation_owner}` with the entry or the fault text, the shard record's `active` volume
  and the host's mappings file.
- `planned`: a planned exit withdrew the tenure and keeps the volume for the shard's next tenure; the exit's own
  rows ticket (`exit-restarting`, `exit-stuck`), and [RB-handoff](RB-handoff.md#step-3-watch-the-exit) watches
  it.
- Any other label with `entries.flip` false: the incarnation ends `deposed` when one of its causes named a later
  tenure, and as a rerun otherwise.

### Step W1: Read how the withdrawn tenure ends

- **Effect:** READ-ONLY
- **Precondition:** the owner's entry reads `entries.registrants` `foreign-holder` or `foreign-registrant`,
  `entries.flip` false and an `entries.withdrawal` other than `recorded-holder`, `unheld` and `unverified`; or
  the entry reads `entries.enumeration` `foreign` or `duplicate`, `entries.flip` false and an
  `entries.withdrawal` other than those three; or step 3 sent the
  entry here: no recovery check, `entries.withdrawal` `conflict` or `preempt-aborted`, and `entries.flip` false.
  In each case `entries.withdrawal` reads no `holder-volume`: the section's `holder-volume` item escalates that
  entry and skips this step.
- **Target proof:** the host, shard and volume of that entry.
- **Action:** read `entries.hold`, `entries.withdrawal`, `entries.flip`, `entries.ended` and `entries.recovery`
  of the entry on each report ([reading a host report](README.md#reading-a-host-report)), and whether a fresh
  report, this host's own included, holds an entry of the shard that reads `entries.serving` `serving` at a later
  `entries.tenure`: a flip can name this host's spare, so the successor's entry can stand in the same report.
- **Expected invariant:** one of four holds within the timeout. The entry reads `entries.flip` true. Or
  `entries.ended` reads `deposed`, and the owner of a later tenure passes
  [the serving check](README.md#the-serving-check). Or `entries.ended` reads `fault` or `rerun` and `entries.recovery.kind` reads `restart` or `lineage`: the
  next incarnation runs the same-host restart, whose first Report judges the holder. The attempt starts as kind
  `restart`. It reads `lineage` once the restart completed through the lineage arm, or refused at the arm's
  full-table check, its Register, its preempt, its Report #2 command or a Report #2 it could not read
  (`RecoveryStatus::lineage` and `refuse` in `failover/report/recovery.rs`). Or `entries.ended` reads
  `stopped`, which only an entry whose withdrawal reads `planned` reaches: its submitted transfer committed and the
  shard record names another host owner, or a stop request ended the process while that transfer was
  outstanding. Every other withdrawal of this section ends the serving tenure on the turn that takes it, ahead
  of the stop flag (`serve` and `withdrawn` in `host/serve.rs`).
- **Timeout:** `{takeover_wait}`: where a standby takes the shard over, the fence's mark, ahead of which no takeover
  writes, stands two settle periods and two ticks behind the loop's detach at the earliest, 620 s at the default
  configuration.
  Where the volume's listing already omits the instance the loop requests no detach, and no call starts that count: read the recorded mark and the listing, as [step T2](#step-t2-stop-the-stalled-owner-process) states.
- **Deviation:** `entries.flip` reads true: follow [RB-retirement](RB-retirement.md). The restart refuses:
  return to step 2 and take its check through step 3. `entries.withdrawal` reads `planned`: follow
  [RB-handoff](RB-handoff.md#step-3-watch-the-exit). `entries.ended` reads `stopped`: read the shard record.
  Where it names another host owner, resume this shard's pass at step 1 and follow its route, or watch
  the exit through [RB-handoff](RB-handoff.md#step-3-watch-the-exit) with that step's target proof. Where it still names this host, a stop request ended the
  process, and the next incarnation's restart judges the holder. `entries.ended` reads `deposed` and no
  owner of a later tenure passes the serving check by the timeout: resume this shard's pass at step 1. Where the pass reaches step 2, read the entry of the owner the shard
  record names. The entry keeps the withdrawal with `entries.flip` false and no `entries.ended`
  past the timeout: escalate to `{escalation_owner}` with the entries.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the report sequence.

## A held owner on a live host

While a restart holds (`Exit::Held`), the host agent's health bit reads false where the held shard's record names
this host owner and a standby on another host (HOST-HEALTH in `host/agent.rs`). A shard whose role the agent marked as taken over, and that has not served since, is the exception: its hold leaves the bit as it is, and so opens no takeover by itself ([the health bit of a host](#the-health-bit-of-a-host) states which sync sets the mark and what ends it). The bit reads false the same way
through the park of a warm load that held at every start, behind the held final status of a load that ended
`unloadable`; [a warm load that holds at every start](#a-warm-load-that-holds-at-every-start) states how it reads
behind every other end. The standby's detector reads the
declared failure and its arbiter nominates on the ordinary quorum while its counted votes read silent or declared
and fewer than `self_suspect` declarations stand (DECLARED-BRAKE in `failover/detect/host.rs`). The standby's own
health bit bars no nomination and a prober's own bit bars no DEAD vote, against a host that reads declared and
against one that reads silent; a host that suspects its own link, or whose clock is untrusted, does neither. The
standby's own declaration counts as one toward the brake, and a fault that a host does not declare is outside the
brake. A declaration counts from its first declared reading until the host's healthy heartbeat, and a record that
names the standby for one more shard of the declaring host leaves it counted. `D` windows in a row with no
heartbeat of the host leave it out until the host's next heartbeat. The host's next boot, a directory that replaces
its heartbeat key or moves it to another partition, and records that name the host no more end it. A DEAD vote that
reads declared counts toward no quorum beside a silent reading: a standby that stops hearing the declaring host
nominates no shard of it until its own reading turns declared again. The declaration
nominates the held shard and each other shard of the host whose tenure the host's unhealthy heartbeat leaves
out. That heartbeat lists each tenure whose last Report is younger than the restart grace, and a shard whose
tenure it lists on an active volume keeps its owner (`Watch::kept` in the same file). The takeover's
compare-and-swap clears the standby's name, so one nomination yields at most one takeover (NAMED-STANDBY in
`failover/takeover.rs`).

The brake counts a host's declaration whatever the host still owns. A host's agent sets its health bit from the
roles of its last accepted sync (`Agent::healthy` in `host/agent.rs`), so a host whose restart holds and that then
reads no record keeps declaring after its standby has taken the held shard over, and every host that tracks it
goes on counting the declaration. At the threshold of three (`SELF_SUSPECT` in `host/agent.rs`), while two such
hosts declare, each later owner that holds is the third declaration at its own standby: that standby nominates
nothing on declared evidence, and the later shard stays with its held owner for as long as the two read no record.
The later hold pages as a hold does where no brake stands: at once by the row that reads its cause, on the first
report that carries its entry (`hold-store`, `hold-device`, `hold-no-holder`, `hold-recorded-holder` and
`unknown-recovery-write` in `failover/report/alarms.json`), and through `shard-unserved` once nobody has served
the shard for longer than its bound. Either of two acts ends the count. Restore the two hosts' reads of the store
([RB-store-degraded](RB-store-degraded.md)): each then accepts a sync whose records name another owner for the
shard it lost, and its bit turns true where none of its other roles holds. Or start the two hosts' agents again:
an agent that has accepted no sync sends no heartbeat (`Agent::beat` in `host/agent.rs`), and `D` windows in a row
with no heartbeat of a host leave its declaration out of the count, so one host so restarted takes the count below
three. The command that starts a host's agent again reads `TBD - BLOCKS EXECUTION`.

### Step H1: Read the hold's cause and the standby's readiness

- **Effect:** READ-ONLY
- **Precondition:** the owner entry reads `entries.phase` held or `entries.ended` `held`.
- **Target proof:** the shard record names a standby on another host, and the host part's `health` reads
  `unhealthy`, or, where the owner entry matches the held-load form in the Target proof of
  [RB-hold-device](RB-hold-device.md) step D1, reads as
  [the paragraph on the health bit](#a-volume-whose-stored-format-this-build-refuses) states. With no standby
  named the bit stays `healthy` and no takeover ends the hold; it ends at a rerun, the
  fresh-host attach or a replacement on control-plane evidence of volume loss.
- **Action:** read the hold's cause in the owner's report (`entries.recovery.check`, `.store`); read the standby
  host's report entry for the shard (its role and phase) and the shard's row in `status.json` (`state`,
  `blocker`, `target`).
- **Expected invariant:** the standby takes the shard over once: the record then names the standby owner at a later `E`
  with no standby.
- **Timeout:** `{takeover_wait}`.
- **Deviation:** the standby suspects itself (`self-suspect-host`) or at least `self_suspect` hosts declare at
  once, the standby's own host among them: the brake holds, and a correlated declaration nominates only with a
  second observer class; the only
  production observer class is the host agents' (`PROBER_CLASS`, `host/agent.rs`). Escalate to
  `{escalation_owner}`, and name in the escalation each declaring host whose held shard the record shows moved:
  the section's second paragraph gives the two acts that end such a host's count. The record names no standby: no takeover ends the hold. The shard's need reads standby, not
  fresh, while the owner's host reads live with a live attach of the active volume (`need_of` in
  `zone_loop/plan.rs`), so `need-fresh` stays quiet. The shard's row reads `Enrolling` while the loop plans a
  standby's enrollment, or `OwnerUnknown`, `NoCandidate` or `Closed` with the blocker that withholds it; the
  enrollment's steps run only behind the standby gate ([RB-activation](RB-activation.md)).
  `no-standby-past-target` tickets a shard that stays without a standby past its target (the standby-capacity
  route). The need reads fresh, and `need-fresh` fires, once the owner's host reads lost or its attach of the
  active volume ends. The standby took the shard over and its own entry reads
  `entries.metadata` `foreign-format` or `unsupported`, or `entries.metadata` `unloadable` with
  `entries.load_refusal` `stale-write` or `unreadable`: return to step 2 for the successor's entry, which the shard
  record now names owner, and route it through step 3 by its own labels. A successor whose warm load of the same
  checkpoint ends short of `Live` is rerun while the record counts fewer than five attempts, its takeover write
  among them, and parks at the end that reaches five, which behind an owner that parked is its first, unless that
  end's cold fallback attempted a drop; the
  record then names no standby: go to
  [step P1](#step-p1-read-the-park-and-rerun-the-owner) with the successor's entry. Where the record names the former standby owner
  and its entry holds under a label that this Deviation does not list, escalate to `{escalation_owner}` with the record
  and the entry. Where the hold stands past the Timeout and the shard record still names this host owner, at whatever
  attempt, escalate to `{escalation_owner}` with the record and the entries read. At each `{held_owner_review}` read the
  shard record again and take this step's Action, with no standby's entry where the record names no standby, and add each
  reading to that escalation.
- **Retry or reconcile:** none for the operator.
- **Rollback or roll-forward:** none.
- **Evidence:** the health bit, the record before and after.

## The cold fallback behind an unloadable warm load

Read `entries.flip` of the load's entry first: true, it is a request to retire, which
[RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request) takes, and neither the hold nor the drop below
applies.

A warm load that ends `entries.metadata` `unloadable` with no such request holds in its bring-up on every kind: the
bring-up writes nothing and the shard record still names the checkpoint. Behind that hold the owner's composition can
drop the checkpoint with no operator. Where the next incarnation then reaches its bootstrap over the cleared record,
that bootstrap is cold. It can still refuse, ahead of its bootstrap, as at the attempt limit (`exhausted` in
`failover/restart.rs`), or at it: the clear does not ensure that it opens. The open's reason prints the load's
recorded cause behind the refusal's code, as in `LoadRefusal::StaleWrite cause=Saved`, but for a warm plan past
the engine budget, whose line reads `OpenReason::Unfit`.

The drop is issued exactly when all of these hold (`decide` and `fall_back`, module `host::fallback`):

- the recorded cause is `Saved` (the build and configuration that wrote the state can produce the refusal on a
  healthy device) or `Limit` (the state passes a limit of the reader's storage or stands in a form the reader
  does not restore: another build or a changed limit of this storage can produce it, and so can one build on one
  storage, under one engine budget once the warm plan outgrows it:
  [a warm plan that the engine budget cannot hold](#a-warm-plan-that-the-engine-budget-cannot-hold)); the code
  `units` ends with no cause on sound saved state, where the restored units pass the capacity and fit it once
  the entries are left out that the load's own clock reading keeps as members that read expired (`Volume::mark`
  in `storage/volume/warm.rs`); the cause
  `Clock`, the cause `Later` of a slot whose unit 0 states a later version than the build reads
  ([RB-rollback](RB-rollback.md#what-the-code-does)), and an
  end with no cause, the code `Limits` included, hold;
- no slot unit and no suffix block went unread: a read that the device fails, a short read and a read that a stop
  ended are no verification refusal and hold. The start issues no such read again, and one failed read of several
  units leaves each of them unread, save the first read of a slot window that the item on a lost data unit takes;
  a data unit that this read loses counts as unread here
  ([a unit or block that went unread](#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read)). The load
  refuses `unreadable` with no cause, the verdict reads `Hold(Cause)`, and `unread_units` or `suffix_unread` counts
  the unit or block. A load that refuses for another cause beside an unread unit or block holds as well, with
  `Hold(Unread)` beside a refusal of cause `Saved` or `Limit`, and so does one behind a failed slot command whose units
  each then read alone, with no unit counted;
- the load confirmed each failure it counts. It judges every unit and block by its first read. It then issues once
  more, whole, each read that the judgment rests on: the window of a failed slot unit, or that unit alone where one
  command read each unit of the window, and for a suffix the read of
  its first hole, of a block that verifies under the other block-write encoding, of each block that a failed record
  check read, of the block whose passed checks first class a first hole at or above the certified end as damage,
  and, where no read of a block failed, of each block behind a tail up to the suffix's recorded end or, for a
  suffix recorded longer than the delta region, the region's end. Where the replay withholds an entry of a suffix,
  two entries of one tenure on one unit or slot with no removal between them, it issues once more each read of that
  suffix's blocks. A suffix that another session's
  suffix follows in the shard record is read below its certified end alone, at this start and at every later one:
  its stop takes no second read, and a block at or above that end holds no start, whether it reads whole, fails a
  check or cannot be read. A block below that end holds as every other block does. It compares the two reads of every
  unit and block in them, one that passed its checks among them: both by a crc32c over all their bytes, whose equality
  does not prove the bytes the same, and a unit by the result of its checks as well. Where all
  agree, the judgment stands. A unit or block whose two reads differ, or whose second read failed or came back
  short, counts as unread and holds
  ([a unit or block that went unread](#a-warm-load-held-on-a-unit-or-block-the-device-cannot-read)). So one wrong read that fails a check ends the start held with the checkpoint
  named, and the next
  start reads anew; a drop for a failed check needs two equal failing reads, and a drop for a withheld suffix
  entry two equal reads of its suffix. A contradiction between decoded units, a
  refusal of the load guard or of the warm install and a slot entry withheld for its session rest on images that
  passed their checks, and no second read confirms them. The same wrong bytes on both reads pass the comparison:
  a first hole at or above the certified end that fails alike twice reads as the tail where no later block shows it
  as damage, and a REPLACE or an eviction in it is lost. Behind a suffix read below its certified end alone, the
  records at or above that end stay out at every later start of a build with this rule, an acknowledged fill,
  REPLACE or eviction among them; a replaced key can answer its earlier publication, and an acknowledged INVALIDATE
  stays held by its coverage page, the one holder of it there. The load's `WarmReport` counts such a suffix in
  `suffix_closed`, apart from `suffix_tails`, where that end is the suffix's first hole; a suffix with an earlier
  hole counts by that one. The host report's `entries.retention` carries `suffix_tails`, the
  owner's recovery line carries the same count under its label `suffix-tails`, and neither carries a count of
  closed suffixes. Behind that count the line names under `suffix-ends` what the block at each tail held:
  `blank`, or the check that a block of bytes failed. A closed suffix has no word there. Where the REMOVE of a covered entry stands at or above such an end, each later load of a build
  that holds its unit total to the entries it restores omits that entry again by its coverage and counts no unit
  for it ([RB-rollback](RB-rollback.md#what-the-code-does) states what a build without that rule does over such a
  history). An evicted or replaced entry whose removal stands there and that no coverage excludes is omitted by
  its pair alone: a load omits it where the pair's deadline lies at or below the earliest bound of the load's
  reading, less one second on a stepped scale, and a later load whose bound so taken lies below that deadline
  restores it as a member that reads expired and holds its units. Where fills that hold none of those units stand
  beside it and the restored units pass the capacity, that load refuses `Units`: with no cause where the restored
  units fit the capacity once each member that reads expired is left out, and with the cause `Limit` where they
  pass it also then. It holds as every refused load does, and under no cause the fallback drops nothing: the
  storage is sound, and the member is kept, since its value may still be in force while the reading's latest
  bound alone is past its deadline. The hold ends at a start whose reading omits the entry again, one whose
  earliest bound has reached the entry's deadline, one second later on a stepped scale. A start that reads the
  clock later than the deadline by the clock contract's maximum uncertainty, and on a stepped scale by that
  second as well, takes such a reading, and it opens where the load's other checks pass. The owner's supervisor starts the next incarnation
  behind a held end, after a backoff of 1 s that doubles to 8 s, with no count of ends (the rule
  EVERY-END-RESTARTS of the supervisor's policy); it runs in the lab build of `kestrike-owner` alone
  ([RB-activation](RB-activation.md) states that build), so on a host with no supervisor the hold stands until
  the deployment starts the owner again. There a person or the deployment starts the owner again, and no other
  act on the storage is needed: one start suffices where it reads the clock later than the entry's deadline by
  that much, and a start that ends in the same refusal is repeated later. A start behind a drop that reaches its
  bootstrap finds it cold, where this section's fallback drops the checkpoint: the record
  leaves an LSN for a suffix of the refusing tenure, the drop's write commits, and the owner's composition calls
  the fallback. At this head no deployed composition calls it, as the end of this section states;
- the tenure's authority neither withdrew nor closed;
- the device's identity stands: the volume the sequence checked on `ebs`, and on single reach a committed label
  that the valid roots carry;
- the tenure holds its complete coverage fencing;
- no turn of the owner, no `drain` or `resume` of the owner in its loss query, and no tick, close, housekeeping
  call or loss query of its volume unwound;
- the cold root decision over the root pair this bootstrap probed would reset or format. On a sealed area the
  warm gate judges each slot on the 4096 bytes of its first read; where that pair would reset or format, or slot
  A's first block records a longer unit that a cold bootstrap reads whole and the gate's read of slot B returned
  a block, a bootstrap whose load ends refused with the cause `Saved` or `Limit` and nothing unread reads the
  root pair as a cold bootstrap does (slot A at its recorded length, slot B, then each longer layout's slot B
  candidate) before it ends with that refusal, and stores the cold decision over those reads; a decision that
  permits is stored when one confirming read of slot A's first block behind them completes whole, the tenure's
  serving machine still admits a checkpoint-root command, the volume reads no device loss behind that admission,
  and the bootstrap's own step withholds the storage's readiness. A confirming read that fails or completes
  short, one that completes whole while the serving machine denies that command, a pair that decision refuses, a
  whole root at a candidate and a failed read of one each hold. On an atomic area under a record of shared reach
  the gate stores that decision over two valid roots. Beside a slot that decoded no valid root, where the pair
  would reset or format, a bootstrap whose load ends refused the same way reads both slots again, each compared
  with its first read, and makes the same confirming read before it stores a decision that permits; a read that
  fails or returns other bytes than the slot's first read holds. The verdict asks for the device's loss ahead
  of a decision to drop and holds for the root where it reads one; a tick, a close, a housekeeping call or a loss
  query of the volume that unwound reads as a loss there. Behind that it holds for the authority where the owner
  is poisoned: a turn of the owner unwound, or a `drain` or a `resume` of the owner unwound in its loss query,
  which the volume reads as a loss as well. Behind a verdict of drop the fallback's store
  call checks five things again, in this order, and each holds: an authority that withdrew or closed, an owner
  whose close began, a close that unwound included, a tenure whose coverage lapsed, a device loss, which holds
  for the root, and a poisoned owner, one of whose turns unwound or whose `drain` or `resume` unwound in its loss
  query, which holds for the authority. The loss
  check reads a tick, a close, a housekeeping call or a loss query of the volume that unwound as a loss, answers
  from a loss the volume consumed earlier and otherwise asks the command table, which reads its
  admission and its record and, while it is open, the driver's report; the first loss read there clears the
  stored answer. A hold ahead of the loss check asks nothing of the table. A hold for the root behind a call
  that unwound, and a hold for the authority behind a poisoned owner, show an interrupted call. They leave the
  device's state unread, since the call that unwound returned no answer on it. A `drain` or a `resume` whose
  loss query unwound poisons the owner and reads as a loss, so its hold reads the root. A slot the gate's own
  read left
  unread holds with no further root read;
- the shard record leaves an LSN for a suffix of the refusing tenure (`suffix_spent`, module
  `storage::checkpoint`, the test the tenure's suffix open applies): its last suffix is of the tenure's own
  session, or its next LSN, the `end` of its last suffix or its cut where it holds none, lies at or below
  `LSN_LIMIT`. A record whose next LSN reads `LSN_LIMIT + 1` with no suffix of the tenure's session is spent. The
  decision holds on it (`Held::Spent`) where each stored condition above stands, with no loss query and no poison
  check behind it, and the drop's writer refuses such a record before any request.

A refused warm load over a spent record clears nothing. The record keeps its checkpoint, its cut and its chain,
so no tenure of its generation opens cold over it and issues an LSN of the spent sequence again. The held final
status is handed over as a held load's is: the owner entry reads `entries.metadata` `unloadable` with its
`entries.load_refusal` and `entries.load_cause`, and `entries.spent` false, since only the serving duties of a
tenure that reached `Live` set that flag. No report names the condition that held the fallback. The shard record
shows that the sequence is spent for the held tenure: `kestrike-record 'shard#<shard>'`
([reading a store record](README.md#reading-a-store-record)) prints the entry's tenure in its `generation:`,
`owner:` and `attempts:` lines and a next LSN of `LSN_LIMIT + 1`, the `end` of its last `suffix:` line, whatever
that suffix certifies, or its `cut:` line where the record has no suffix. Two ends stand apart. The load's hold
lasts while its refusal stands: a refusal of saved state repeats at each incarnation whose load keeps what
decided it, and a load that later opens
restores hits alone, behind a suffix open that stops. The spent sequence lasts until the shard's replacement under
a new generation, whose record names no checkpoint and starts the next LSN at 0. Nothing in this tree starts a
replacement because a record is spent; a retirement request, the attempt bound or a lost volume follows its own
route. Where none applies, the procedure that replaces a volume no host asked to retire reads
`TBD - BLOCKS EXECUTION`: escalate to `{escalation_owner}` with the owner entry and the shard record, and keep the
volume and the record as they are.

The drop is one exact-version write of the refusing tenure's own record, on the read that the tenure keeps
(`Client::drop_checkpoint`). Where that read names another checkpoint than the one the load was given, the writer
refuses ahead of any request and the record stands. The write clears checkpoint, cut and ancestry together, keeps
`(g, owner, E)` and every
other field, and writes no coverage page. A record any writer moved since that read, a designation or a takeover
included, refuses the write and nothing changes. A record whose named checkpoint carries a capturing epoch of zero
or an odd number, an epoch that belongs to no session, refuses the write before any request: each incarnation of
such a record bumps `E`, refuses its load and holds until the record is repaired, and single reach refuses it
ahead of its bump. A named checkpoint whose capturing session is of the reserved generation `2^32 - 1`, which no
session activates, or whose capturing epoch is above the largest activated epoch, refuses the write the same way;
a restart of a record at that generation refuses ahead of its bump. Over the cleared record a plain replacement
names only a checkpoint of the record's current
session. The dropping incarnation ends held; the next one bumps `E`,
fences every coverage page again and opens cold, where its own checks pass and its bootstrap refuses nothing, so the
record then reads the same `g`, `E` two higher than before the refused restart, and no checkpoint. An incarnation whose
fallback unwinds behind the commit ends `Rerun(Unwound)` in the place of the hold (`settle`, module
`host::incarnation`), and no next start follows by itself on a lab host: where the `run` ends, it ends with status 9, and its end line
says whether its store cycle ended or is not proven. Behind that status the supervisor starts no child and the unit stays down until an operator
has made the `reset` ([RB-activation](RB-activation.md) states what follows status 9). A `run` that cannot show its
device out of reach ends by itself only on a host that is listed to run with no IOMMU. On every other host it keeps
its process: `status` prints
`phase=KeepsCustody`, the supervisor still waits for it, and no `reset` goes ahead of its end
([RB-activation](RB-activation.md) states that stop). An unanswered write ends a lab
`run` in the same two ways. The `reset` empties the store's records, so no start behind it reads the cleared record or
the named checkpoint. [RB-activation](RB-activation.md) states the wipe of the volume and the stop of the clients that
go ahead of it. After a crash with no `reset` behind it the next start reads either record, and where it
acquires its tenure its bootstrap follows the record that it read: cold over the cleared one, and over one that still
names the checkpoint a warm load that is judged anew. A clear that commits between that read and the start's bump
refuses the bump, and the start ends held. A store client that adopted the dropped
checkpoint reads the cleared record with no `Checkpoint` regression and keeps the adopted checkpoint as its floor,
in a build whose `Watermark::check_checkpoint` asks `cleared`; a client of an earlier artifact withdraws on it,
and [RB-rollback](RB-rollback.md) states the order of builds that follows. A record that names a checkpoint of
an even epoch above the record's `2E` keeps it at that incarnation and is cleared by a later one whose `E` has
passed the capture's.
The cleared record a client admits is the one the drop writes: no checkpoint, cut 0 and no suffix, at the
generation of the adopted checkpoint's capturing session, where that session is one a tenure activates (a
generation below `2^32 - 1` and a nonzero even epoch `2E`) and the record's `E` is above that `E`. Every other
record that names no checkpoint there is a `Checkpoint` regression. A client whose last observed record named a
checkpoint of that generation holds a later record that names none to that checkpoint's clear as well, and to its
version: every commit raises the version by one and `E` by at most one, and the drop keeps `E`, so a clear whose
version rose over the client's mark by no more than its `E` did is a `Checkpoint` regression. The client's
watermark log holds that last observed checkpoint with the mark, so a client that reopens on its log holds a
record to the same rule (`Watermark::check_presence`). A build that reads format 3 and writes format 2 records
the log without that observation at its open, and a build that reads format 2 alone refuses the log whole: the
floor of a rollback behind a build that writes watermark format 3 is an artifact whose declared row for the
watermark log reads format 3, and [RB-rollback](RB-rollback.md) states when a build that writes format 2 is below
it as well.

What an operator reads: the fallback's verdict is taken in the bring-up, ahead of the held load's final status
(DECIDE-BEFORE-HAND-OVER in `host/serve.rs`). A refusal the fallback covers hands over no held final status where
its clear commits, so the host agent latches no held entry for the refusing incarnation and its health bit does not
read the process held; the refusal, its cause and its retention account stay with the bring-up's result
(`Unbrought::refused_load`). Where the fallback's one attempt ends with the clear not committed (the drop writer's
refusal before any request, a write the store denies, a hold behind the verdict), the held final status comes back
in `Unbrought::unpublished` for the supervisor's hand-over, and its entry reads `unloadable` as a held load's does;
an unanswered write, a log write that failed behind the commit and a regression put no held status out. Where the
attempt itself unwinds, `settle` (module `host::incarnation`) ends the incarnation `Rerun(Unwound)` and puts no held
status out either, and the gated owner of the cell rig names the fallback `unknown` in its open record; the attempt
records no drop, also where its clear committed. On a lab host a `run` that ends there ends with status 9, and no start follows it until an
operator has made the `reset`; one that keeps its custody has not ended, as above. The `reset` empties the store's records, so no start behind it reads the cleared record
or the named checkpoint. [RB-activation](RB-activation.md) states the wipe of the volume and the stop of the clients
that go ahead of it. A next incarnation with no `reset` ahead of it that passes its restart's own checks takes the
cold bootstrap where the clear committed, and the warm load again where the record still names the checkpoint. The entry
of an incarnation that opens cold behind the drop, at a higher `E` of the dropping tenure's generation and owner,
reads no `unloadable`, serves an empty index, which refills from the origin, and reads the dropped load's
`entries.load_refusal` and `entries.load_cause` beside its cold open while the volume's recovery status holds the
drop's record. The record leaves in two ways. The start that follows the supervisor's acknowledgment of such an
entry retires it, and the supervisor acknowledges an entry behind the seal of a host report that carries it:
`RecoveryStatus::acknowledge` takes the value `Writer::carried` returns for that report, with the entry's own
tenure and host. A later recorded drop replaces the record with its own refusal, cause and tenure, also where no
entry reported the earlier one. The row `load-refused` fires on a sealed report that carries such an entry, so a
rollout's grade reads the refusal on the tenure it grades; an owner's status that a later status replaced in the
agent's kept row before a seal reaches no report and acknowledges nothing. The record stands in the recovery status
of the process that cleared the checkpoint, and an incarnation holds it only where its caller hands it that
status (`Composition::recovery` in `host/incarnation.rs`). An incarnation that starts as a process of its own is
handed none on this tree: its entry reads `entries.metadata` `open` with no `entries.retention` and neither of
the two fields, and the row `load-refused` does not fire for it. A rollout's grade can halt such a tenure
`load-damage` from that entry with no refusal in it: where the entry is that of the action's serving host at the
renewed tenure, the shard record named a checkpoint at the action's admission
(`Action::saved`; [RB-wave](RB-wave.md) step 5) and no reason graded ahead of it stands, which are a takeover, a
refused restart or a hold, and a withdrawal. And
[RB-activation](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)
step 9 holds the carrier of the status as its sixth condition. A sequence that completes with no
acknowledged entry keeps the record, and an attach that loads a checkpoint warm reports neither field. At this head
the cases of the crate's test build alone call `RecoveryStatus::acknowledge`. A refusal the fallback does not cover
hands over the held final status as before, and its entry reads `unloadable` with its `entries.load_refusal` and
`entries.load_cause`. An
entry that reads `unloadable` again on the next incarnation is held: the fallback did not cover it, or its one
attempt ended with the clear not committed. A composition that calls `bring_up` and not `fall_back` publishes no
held final status for a refusal the fallback covers: the bring-up keeps that status for the fallback, so no entry
of that incarnation reads `unloadable`, and the refusal stays with the bring-up's result. Outside test code
`settle` (module `host::incarnation`) alone calls the fallback, for a composition that holds a `HostGate`. A lab
build of `kestrike-owner` is one, by its word `run`: a lab owner whose refused load meets every condition above
drops the checkpoint. No deployed composition is one (the production gates stay closed), so a deployed owner
holds as the sections above and below state.
The change that opens a gate for a composition that drops states the order of builds first: every store client
that can hold a checkpoint as adopted runs the admission of the cleared record before any composition drops,
and every build that can start warm on a shard of the zone orders the refusals of a warm load's conversion,
so that a pair the clock withholds holds the load whatever else the conversion refuses
([RB-rollback](RB-rollback.md)).
[RB-activation](RB-activation.md#step-9-serving-duties-hold-a-capture-policy-a-roll-cap-and-the-request-intake)
step 9 holds that change to this order and to the other conditions of a composition that drops.

Beside the refusal, a count of unread markers above 0 by itself shows no failed device read.
`entries.retention.suffix_unread` also counts the region end of each suffix recorded longer than its region and the
first position that a replay which refused its limits leaves unread (`Retention` in `failover/report.rs`). It and
`entries.retention.unread_units` also take a block and a unit whose two reads completed and differ, which
`disputed_blocks` and `disputed_units` count. Record what was observed apart from what the verdict predicts: the
checkpoint that the shard record names at a read, or that it names none, with the read's `ver:`, and the successor's own
load as its own entry shows it. A record that names none does not say which write cleared it, and one that still names
the checkpoint settles no write that is still out. Neither count authorizes a clear by hand or a retry.

A build that introduces an incompatibility of cause `Limit`, one that is no numeric limit among them, costs each device
whose saved state it cannot take, and whose refusal meets every condition above, its warm set, so such a build
is rolled out in steps, each sized by the origin's load and the refill. Ahead of each `Start` of such a build read the
step size and who set it in the operator file, and hold the color's hosts against it: without the value, or where the
color passes it, send no `Start`. A wave of such a build halts
`load-damage` at its first restart that reopens cold over a shard record that named a checkpoint at the
restart's admission, where the restart's own host reports that open at the renewed tenure and no reason graded
ahead of it stands ([RB-wave](RB-wave.md) step 5). A device whose shard record is spent holds
in its place. The table of parameters of [README](README.md) names no step size: the operator file has to state it and
who sets it. The step size is a working value, and no measurement sets it. Two bounds on an origin's load stand in this
repository for this device kind, and neither is this step's nor stands for the other. `ebs.origin-load` of
`verification/measurement/targets/targets-ebs.json` is the measurement frame's: a count of requests in the span of one
restart, beside `ebs.refill-time` in seconds. `origin-load` of `verification/readiness/gamedays.json` is the game day's:
a rate in requests a second, whose value is not set.

The fallback also bounds the reruns of a load it does not drop. Where its verdict holds the drop, or it is given
none to make, it reads the shard record its tenure named: at five attempts or more past the
manifest, the bring-up's end parks where it held
(`HELD_WARM_ENDS` in `host/fallback.rs`;
[a warm load that holds at every start](#a-warm-load-that-holds-at-every-start)). A drop it attempted parks
nothing, whatever came of it: one that committed leaves
no checkpoint to load, and one of unknown outcome, one the store refused and one that was never sent leave the next
start to read the record again and to try its own. Whether a next start follows is the supervisor's: a lab owner
whose store call ended unknown ends its run with status 9, and none starts until a `reset`
([RB-activation](RB-activation.md#step-1-the-supervisor-backs-off-and-keeps-retrying) step 1).

## A planned restart held on the next start's composition

An owner whose duties were handed the composition of its next start checks that composition before a planned
restart stops the tenure (`Duties::composing` and `Duties::start_refused`, module `host::duties`;
`Volume::admit_start`, module `storage::volume`). The check asks the next start's own functions where they can
be asked with no device command: its configuration validation, its storage's and its arena's checks ahead of
their first mapping (the page size and the node masks against this host's platform, and the budget sums), the
attach shape that the host gate selects from the device's grant, its attach admission, the restart's checks of
the shard record, the limits its reserving fencer asks of its driver over a record of shared reach, the
single-reach restart's rule that its driver reports none over a record of single reach and its ceiling of 10 s on
the serving window of the next bounds, the incarnation's rule on a storage with a
sequence arena, and the first outcome and the clock
verdict of its warm load. It then compares the next
composition's plan with the serving storage's. The composition carries the next placement, the next driver's
queue depth and reservation limits, the next fencer's limits, the next authority's bounds and the next coverage
interval bound, so the table's checks,
the reservation reserve and the interval bound are asked with the next start's own values; the device's
largest transfer, its capacity and its attach facts are the serving driver's. It runs before the
first drain stage of a requested restart and of a roll at the tenure's bound, and again on the turn of the
withdrawal. Over a record that names no checkpoint yet, on a volume whose authority bound a layout, the first
check asks the warm load's first outcome and its clock verdict as well: a planned restart withdraws only once
its drain's Publish names a checkpoint, so its start loads. The warm plan against the engine budget needs the
named checkpoint and is first asked at the withdrawal. The check reads the serving volume and issues no device command, no reservation command and no store
request. On Linux each run reads this host's page size, clock resolution and node topology again on the
owner's thread, the topology from files under `/sys/devices/system/node` and by `get_mempolicy`
(`LinuxPlatform::topology`, module `storage::os`). The composition carries one reading of the clock reader that its composer opened for the next
start, under that start's own paths and settings, with the monotonic sample taken ahead of it and the word
whether that start's own wait for its first trusted reading still runs, and the scale and the size of the
reader that start opens (`StartClock`, module
`storage::portable`; the wait's rule is that of `SegmentV2::open_waiting`: at most 30 s, and only while the
segment is written and, on AArch64, an admitted writer stands). The check asks the load's clock verdict over
that reading under the next clock contract. The serving volume's own reader is not asked: it can trust, up to
its snapshot's void-after instant, a snapshot that a reader opened now refuses, and behind a segment made anew
it can read untrusted for its life. An incarnation whose serving inputs hold a request intake and no
composition ends ahead of its first store request (`Exit::Fault`
`next start: a request intake with no composition`, `unserved`, module `host::incarnation`); duties that hold a
roll cap and no composition roll at the tenure's bound with no check over a record that names a standby, and
start no roll over a record that names none.

The wait that the check takes as the next start's own is that start's own only where the start behind the
composer opens its reader through `SegmentV2::open_waiting`, with the same segment path, marker path,
attempt count, bracket limit and bound as the composer's `StartClock`, and with the scale and the maximum
uncertainty of the next clock contract, which that `StartClock` takes as its scale and as the width its wait ends at. A start that opens its reader
through `SegmentV2::open` makes no wait: a check that waited through a wide part of the daemon's interval
passes at a narrow moment, and that start's load can take its one reading at a wide moment and hold
`Unrestorable` with no owner for the shard. A composer that hands a bound of 0 for such a start has nearly
every ask refused on a sound clock, since a reader's first reading stands ahead of the daemon's next write.
In this tree the soak's start alone opens its reader through `SegmentV2::open_waiting` (module `soak::bound`).

The owner that the start plan builds composes its own next start (`Plan::serving` and `Next`, module
`host::plan`): the plan of the configuration that its process loaded, again, on the same host, volume and
state directory, over one reading of its host's clock for each ask and the budget its own incarnation was
handed, with the serving owner's bytes, which the duties state ahead of each ask (`Composes::owner_charged`,
module `host::duties`). So its roll at the bound runs this check over a record that names a standby and over
one that names none, and over a record that names none the roll starts 50 s or more behind the tenure's open, or sooner behind a failed write of the tenure's metadata area where the supervisor started the incarnation 50 s or more behind the one before
(`roll_starts`, module `host::duties`). The lab owner program hands its duties that composition over the lab
clock, whose every reading is the same trusted interval, so its clock verdict turns only where the host's
tick sample fails. Over a record that names no standby the program also has the configuration file that the
next start loads read again ahead of the restart, and judged as that start judges it: the loader, then the
plan (`judged`, module `host::plan`). A thread on the recovery CPUs reads the file (`Reader::run`). The duties
ask for the judgment on the owner's thread with no wait (`Composes::filed`, module `host::duties`) and ask
again every 100 ms until it arrives, and the judgment that let a restart begin stands at that restart's
withdrawal. A file that the loader or the plan refuses holds the restart at the stage `configuration`, and
the program's line for that stage holds the start's own words for the file. The roll asks again one view
period later, behind a new read. A file that loads and plans lets the restart go on, also where it differs
from the file the process loaded. The judgment compares the file with no volume, so a change of three keys
passes it and can be refused behind the exit: another `keys_max` plans another layout, which the start refuses
against the volume record (`Plan::vet`), and a lower `object_bytes` or a smaller `volume_bytes` can make the
warm load meet a stored object that it refuses, where the start holds or the cold fallback drops the
checkpoint and the cache. The judgment covers the file alone. The
executable at the unit's path is not judged: the next start runs what stands there. The key file, the
admission of the file's places, the endpoint's caps and a file written between the read and the start are
that start's as well. A start that refuses one of them ends with status 2, its supervisor ends with it, and
the unit does not start again: with no standby named the shard then stays down until a person corrects the
file and starts the unit. So write that file only with the restart that takes it. Over a record that names a
standby the file is not read ahead of the exit. The program's supervisor starts the next incarnation by its
rule for a planned end (`POLICY`, module `bind::supervise`), and that start loads the configuration file
anew. Every stage but `configuration` is asked of the plan the process loaded, and how a deployment hands a
changed configuration to a running owner is `TBD - BLOCKS EXECUTION`. Outside the plan's owner, nothing but
the crate's cases implements `Composes`.

The check judges by the serving build's rules. Its verdict equals the next start's own where both run one
build; across a build change, a rule that differs between the two builds is judged by the serving one.

Whoever composes the next start gives the duties an implementation of `Composes` that returns values it
already holds, one reading of the next start's clock reader and that reader's scale and size
(`StartClock::read` and `StartClock::provider`). The duties call it on the owner's thread
inside a serving turn, at each of the points above, once per view period while a due roll stays refused and
once per 100 ms while an action waits for the clock. Where the next caps take a unit from the largest record,
the first check calls it once ahead of the count and once behind it, and no turn of the walk calls it. So it makes no blocking call, performs no I/O beyond that
reader's bounded reads and opens of memory-backed files and its clock samples, and changes no serving state, and the
drop of a payload its unwind carries follows the same rule. The composer opens the reader for the next start
under that start's own segment path, marker path, attempt count, bracket limit and wait bound, and under the
next clock contract (`StartClock::new`): the reader reads on the contract's scale and its wait ends at a trusted
reading inside the contract's maximum uncertainty, the width the load's verdict takes. A reader makes at most
16 attempts a reading, each three positioned reads of the segment (`READ_ATTEMPTS_MAX`, module
`storage::portable`), and its construction refuses a higher count.
`StartClock::read` keeps it while it waits or reads trusted inside the contract's width over a snapshot that
the daemon stamped within the last second, and opens another in four cases: behind a reader whose wait ended
with no such reading; behind a kept reader whose snapshot is older; where an open of the segment's path or of
the marker's path gives another file than the one the reader holds, or fails; and behind a reader that last
read untrusted more than a second ago. A reader that was opened earlier can go on trusting the last snapshot
of a daemon that stopped behind it, or the file of a path that was removed behind it, and its wait runs on
between two requests; a reader opened now does none of the three. A kept reader also answers from that
snapshot, for the same second, on a turn whose reads of the segment tear or fall short
(`Reader::read`, module `storage::portable`), where a reader opened on that turn reads untrusted, and, on
AArch64, on a turn within 100 ms of its last sample, with no read of the segment: the check
takes the kept reader's answer, and the next start's own reader meets the segment as it then stands.

A refusal holds the restart and the tenure serves on. For a requested restart the owner's entry reads
`entries.exit.status` `resumed-store` under the request's id, with admission open and the same tenure. The label
is the one a failed store request reads, and the entry holds no word for the stage or the cause: do not conclude
from it that the store failed. A resume that follows a drain reads the same label where the composition
changed, the next start's clock reading turned, or a member above a lowered cap joined the pool, between the first check and the withdrawal. A roll at the bound that the check refuses starts no drain and
checks again one view period later; its entry keeps `entries.roll_due` set. Nothing ends that hold by itself:
the tenure stays at its bound and serves hits, its log refuses a mutation only at the log's own bound, which a
flag raised by a capture start with no free checkpoint slot or by a stage refused for placement can stand ahead
of (`Duties::roll_due`, module `host::duties`), `entries.roll_due`
stays true with `entries.roll_active` false, and the deploy gate refuses the restart of its standby's host
with `roll` ([RB-wave](RB-wave.md#step-4-a-held-wave)). Neither the flag nor the refusal shows that writes
stopped. The ticket that fires is `handoff-due`, whose row in
[RB-route-deploy](RB-route-deploy.md) says that an owner with a capture policy and a roll cap starts its roll
by itself: under a refused admission it does not. The hold ends when a composition passes or the tenure ends
another way. The refusing owner process keeps the
refusal with its stage, and no report field carries it; reading it from a deployed owner is
`TBD - BLOCKS EXECUTION`. The deploy gate reads the resumed action, sends its one retry and halts
`resumed-twice` where the retry resumes as well ([RB-wave](RB-wave.md)). The gate alone sends a wave restart's
retry, whether or not the configuration was corrected in between, and a second resume goes to
[RB-wave](RB-wave.md). A roll at the bound checks again by itself and needs no request. Any other send of a
restart request is `TBD - BLOCKS EXECUTION`.

A clock reading that the next start's own wait still covers is no refusal. The next start waits up to 30 s for
its first trusted reading inside the contract's width, so while the composition's reader reports that wait as
running, the check answers that it waits: a requested restart stays accepted ahead of its first drain stage,
with its attempt count unchanged and under its capped deadline, and a roll at the bound starts no drain. The
tenure serves, and the owner asks again every 100 ms. The wait ends with the reader's: at a trusted reading
inside the width the action goes on, and where the reader's wait ends with none (a second with no write of the
segment or, on AArch64, with no admitted writer; a cause that no wait changes; 30 s) the check refuses with the
load's reason. At the withdrawal's check, behind the drain, a reading that still waits resumes the restart as
a refusal does: the tenure reopens in place, and the next request waits ahead of its drain. A request whose
capped deadline passes while it waits for the clock ends `resumed-deadline`, before any drain stage and with
its attempt count unchanged: the entry then reads as it does for a request that waited past its deadline for
its first view or for an idle capture pass, so take the first act below behind that label as well. That act's
probe reads the clock at the probe's own minute and does not show what the clock read while the request waited.

The stage table below cannot be entered from a deployed owner, since no report field carries the stage. With
the stage unread, the acts are these, in this order:

- First run the clock probe on the host (`kestrike-inspect clock-probe`;
  [reading the clock probe](README.md#reading-the-clock-probe) states its words, its lines and its exit
  statuses). Run it as the user the serving owner's process runs under, with the two paths, the scale, the
  read attempts and the suspend-bracket limit that the serving owner passes to its reader, the maximum
  uncertainty of the serving owner's clock contract, and the wait bound of
  [RB-activation](RB-activation.md) step 12 as `--wait-ms`. The shell on the owner's host as that user, and the
  read of the values that the serving owner passes to its reader and of its clock contract, are
  `TBD - BLOCKS EXECUTION` in this runbook's Required access row, as the reads of step 12 are in that
  runbook's row. A run whose values are not shown to be the serving owner's shows nothing of that owner's reader: read
  it as the blocked outcome below. Judge the probe's own four lines and its exit
  status, and nothing more of that step's checks 12.2 and 12.3: their pass also asks an owner reader's own
  reading, which the word `clock-reading` of the owner's executable prints, and the objects that the paths
  resolve to, which no command of this tree reads, so by their rule read 3 reads blocked on a sound clock.
  The probe opens its files afresh, as the reader of the next start does. It shows the clock at the probe's
  own minute and names no cause of a refusal that stood before it: a clock that refused both checks and
  recovered ahead of the probe reads good, and a clock that turned behind a refusal for the configuration
  reads failing. Three outcomes, judged in this order:
  - The run is blocked: it exits with another status than 0 or 1, a signal ends it, its report lacks one of
    the four lines, it was given no wait bound and prints `read=3 blocked`, or its `time-ns` link is not
    shown equal to the clock daemon's and the owner's. A blocked run can exit 1 and print a third line whose
    members read untrusted: it is blocked all the same and names no cause. Change neither the
    clock nor the configuration, and
    escalate to `{escalation_owner}` with the run's whole output, its exit status and the owner's entry.
  - A line fails: the run is not blocked, exits 1 and prints `read=1` with another word than `readable`, `read=2` with
    another word than `equal`, or `read=3` with a reading that is not `trust=trusted` with `width=inside`
    inside the bound. The
    clock fails now, under the serving owner's own paths and bound. Where the serving volume's authority
    bound a records layout and the next start names the serving owner's paths and reader settings, a restart
    sent now is refused on it whatever else the configuration holds; with no layout bound the check asks no
    clock. In both cases
    leave the configuration and the release as they are. The repair changes the host and is no step of this
    runbook: `TBD - BLOCKS EXECUTION`. Escalate to `{escalation_owner}` with the run's whole output, its exit
    status and the owner's entry; the deployment's change procedure makes the repair, by the table of
    `crates/kestrike/clock-daemon/README.md`, and a restart of the daemon turns the serving owner's readings
    untrusted. A roll at the bound asks again by itself. A wave's action that
    already halted `resumed-twice` ends by
    [RB-wave](RB-wave.md#step-7-abandon-an-action-that-will-not-produce-evidence) step 7 with no rollback of
    the release; the way on behind that abandon stands below this list. The failing probe does not show the
    configuration sound: a refusal that recurs once the three lines read good takes the next act.
  - The three lines are good and the run exits 0: a reader opened now, under the serving owner's paths,
    settings and bound, reads trusted inside that bound. That is the clock now. It does not show that the
    clock read trusted at either check, so it rules the clock out of no earlier refusal. Go on to the act
    below that names the action. A next start that names
    another segment path or marker path, other reader settings or a lower maximum uncertainty than the
    serving owner's is refused under its own values, which this run did not take: each of them is a line of
    the configuration like any other, as the `load` row states.
- A requested restart that resumed with a healthy store (`resumed-store`), or a wave that halted
  `resumed-twice`: read the `attempts:` and `generation:` lines of the shard's record first. At an attempt
  counter of 2,147,483,646 (`ATTEMPTS_MAX`), or at a generation of 4,294,967,295, the record has no room for the
  restart's bump and that is the cause: leave the owner's process running, end a
  retry that halted the gate by
  [RB-wave](RB-wave.md#step-7-abandon-an-action-that-will-not-produce-evidence) step 7 with no rollback, and
  escalate to `{escalation_owner}` with the record. Below both, compare the next start's configuration with the
  serving configuration line by line. A rollback needs a differing line that evidence other than the probe
  shows refused: a line whose two values a row of the stage table below names as refused, or the stage where
  a deployment reads it. For such a line, put it back, end the retry that halted the gate by
  [RB-wave](RB-wave.md#step-7-abandon-an-action-that-will-not-produce-evidence) step 7 under its
  `resumed-twice` proof, and then roll the release back by [RB-rollback](RB-rollback.md): the gate refuses a
  rollback `busy` while the retry stands. Where no line differs, or no differing line is shown refused, the
  cause is not shown: keep the release, change neither the clock nor the configuration, end a retry that
  halted the gate by that step 7, and escalate to `{escalation_owner}` with the probe's whole output, its
  exit status, the owner's entry and both configurations.
- A requested restart that ended `resumed-deadline`: where the owner's line names the stage `replay`, take that
  row of the table below and no act of this list. Otherwise no line of the configuration refused it. The clock
  verdict is the check's last, so a request that waited for the clock had passed every other check on each
  turn it waited, and a request that waited for its first view or for an idle capture pass met no check.
  Where the next clock contract's maximum uncertainty lies below the serving one, that line can hold each
  request in the wait: compare it first and put it back. Compare no other line and roll nothing back for this
  label. The probe of the first act is its one act then: a failing
  line takes the clock's repair, and with three good lines the request can be sent again, which is
  `TBD - BLOCKS EXECUTION` outside a wave, as stated above.
- A roll at the bound that stays refused: this runbook holds no act for it. Escalate to `{escalation_owner}`
  with the owner's entry (`entries.roll_due`, `entries.roll_active`, `entries.tenure` and
  `entries.checkpoint`) and the shard's row, and say that the bound roll is held on the next start's
  composition, with the probe's four lines and its exit status.
- A refusal of the plan's owner at the stage `configuration` ends by itself once the file at the owner's
  configuration path loads and plans: each ask reads the file again. For every other stage, how a corrected
  line reaches the running owner process is `TBD - BLOCKS EXECUTION`: the composition of the plan's owner
  holds the plan its process loaded, so a corrected line is read by that owner's next start and by no check
  ahead of the exit.

Behind the abandon of a retry that halted `resumed-twice` while the probe read the clock failing, or with no
cause shown, the release stands and the wave does
not go on by itself. The gate proposes the abandoned shard again only once its record moves to a new `(g, E)`
(`Gate::candidates`), and an abandoned canary stays its release's canary, so that release admits no further
action in the zone (`Command::Abandon`, module `failover::rollout::gate`). The way on, once the probe's three
lines are good:

- The abandoned action was the release's canary: a `Start` of another release id, sent through
  [RB-wave](RB-wave.md#step-2-start-the-wave) step 2 behind the installed release's `Resume`, as
  [RB-wave](RB-wave.md#step-7-abandon-an-action-that-will-not-produce-evidence) step 7's Deviation states.
  How the same artifact comes to stand under another release id is `TBD - BLOCKS EXECUTION`: this runbook
  names no command that makes a release entry.
- The abandoned action was of any other shard: an approved `Resume` by
  [RB-wave](RB-wave.md#step-6-resume) step 6 lets the wave go on with its other shards. The abandoned shard's
  record moves at its owner's next restart, which a roll at its tenure's bound brings with no request; an act
  that restarts that shard under the installed release sooner is `TBD - BLOCKS EXECUTION`.

Where the stage is read, it says which line to put back:

| Stage | What refused | The act |
| --- | --- | --- |
| `validate` | The next start's storage, index or buffer configuration fails its own validation. | Correct the named field of the next start's configuration. |
| `initialize` | The next start's storage or arena initialization refuses ahead of its first mapping: a configured page size other than this host's, a control home, a volume node mask or a buffer node mask that names a node this host lacks, a node with no memory or a node the owner's cpuset withholds, a root or control image past its layout, or an engine budget below the storage's charges or the arena's backing and pool metadata. The check asks the serving storage's and the serving arena's platform, as each initialization asks its own. The nodes it reads as allowed are those of the serving process's cpuset, so its answer holds for a next start in that cpuset: under a narrower one that start can refuse a node the check passed, and under a wider one the check refuses a node that start would take. The refusal is the initialization's own error. | Correct the named page size, node or budget, or the plan that outgrew it. |
| `attach` | The attach shape that the host gate selects from the device's grant refuses a member, the next driver's queue depth or the record chunk length, or the next start's attach admission refuses, as the same composition's own start would: read commands against the table's depth, a table deeper than the next driver's queue, a Report of the next registrant bound that outgrows the reservation buffers, reservation limits that disagree with the next bounds, a chunk length that divides no receive buffer, bursts above the depth, recovery limits, the engine budget where it holds neither plan of a warm attach nor the one plan of a cold one, each with the owner's start share and the capture policy's side list, or metadata units that differ from the record's layout. An unwind of the composition's, the driver's or the clock's code inside the check, a command table at its stop and a record that names a checkpoint beside a fencing that is incomplete or withdrawn read this stage as well. | Correct the named value. An unwind or a stopped table names no value: escalate to `{escalation_owner}` with the owner entry. |
| `load` | The record names a checkpoint, or names none yet on a volume whose authority bound a layout, and the next composition has no index or an index with no enabled shard, so its warm load ends before its first read. Or the next start's engine budget holds the attach's cold plan and not its warm plan, so that start would refuse its load as [a warm plan that the engine budget cannot hold](#a-warm-plan-that-the-engine-budget-cannot-hold) states; the check counts the owner's start share and the capture policy's side list in both plans, as the composition states them. Or the warm load's clock verdict refuses, under the next clock contract, the reading of the next start's own clock reader that the composition carries, and that reader's wait for a first trusted reading has ended: the reading is untrusted, has no monotonic sample, or is wider than the next contract's maximum uncertainty. The refusal names the load's reason, the reading's width and the bound. An unchanged composition is refused this way while a reader opened now for the next start reads untrusted or wider than the bound: the serving tenure has its load behind it and serves on, where a start would hold. The serving tenure's own reader is not asked, so a clock daemon that stopped behind it refuses the restart and a segment made anew behind it does not. Over a record that names no checkpoint yet the check asks the index and the clock, and neither the warm plan, its budget nor its metadata units against the record's layout: a planned restart withdraws only over the checkpoint that its drain publishes, so the start behind it loads, and those three are asked at the withdrawal, behind the drain. | Put the index of the serving configuration back. For the engine budget: install a build whose `BUDGET` holds the warm plan. For the clock: put the maximum uncertainty back to the serving value where the refusal's width is above the new bound and at or below the serving one; a width above the serving value is refused under either bound and names the clock, as the next sentence states. An untrusted reading, or one wider than an unchanged bound, is no line of the configuration where the next start names the serving owner's segment path, marker path and reader settings: the reader behind a refused reading holds the files that its paths name on that turn and was last read within the second before it, or was opened on that turn, so the refusal read at this stage names the clock by itself. Leave the tenure serving, and take the clock probe as the first act above states to read whether the clock still fails. A next start that names another segment path, marker path or reader setting is refused under its own values: put that line back. |
| `plan` | The next composition holds fewer object slots, fewer payload units or a larger clean reserve than the serving storage, or a record chunk length or a clock scale that differs from the serving storage's, or a coverage interval bound below the serving fencing's, or a slot count that newly passes the layout's entry cap, or, over a record of shared reach, a registrant bound below the serving authority's: the check reads no Report, and the next restart refuses a table above its bound (`Check::Unobserved`, or `NotSole::Excess` with a retirement request where the count stands two above it). Or, over a record of `Instance` or `Attached` reach, the next bounds hold a serving window above 10,000,000 us: the single-reach restart refuses such a window in its record step and parks (`SingleReachCheck::Window`, `WINDOW_MAX_US`, module `failover::single_reach`), a record of single reach names no standby, and the check asks the same comparison; the refusal names the window. Or its index gives an enabled shard a visible limit below the serving storage's slot count and either enables another shard count than the serving index or gives a shard a limit below the serving one at its position. Or its index leaves a bucket's chain less room than the serving index: a configured base load above the serving one, an overflow reserve below it or a chain depth below it. The refusal names the member, the serving value and the new one; for the clock scale it names both scales, for the entry cap the slot count and the cap, and for the chain room both ratios. | Put the named line of the configuration back to the serving value; for the serving window of a single-reach start, to 10,000,000 us or less. The check admits some plans above the serving one, and its pass does not make such a plan safe: the row ONE-SLOT-COUNT of `docs/storage-assumptions.md` asks one slot count, at or below the layout's entry cap, of every composition that can read or write the volume, with at least the writer's payload units and at most its reserve, and this check reads the next start's composition alone. An index whose every enabled shard holds at least the serving slot count is admitted whatever its shard count, and so is an index that enables the serving shard count and gives each shard at least the serving limit at its position, where the base load, overflow reserve and chain depth leave no less chain room than the serving index's. Every other change of the shard shape stays refused, and equal shard limits below that count, like equal chain room, do not show that the retained set fits: each storage draws its own hasher key, so a start can route more of the pool into a shard than its limit holds, and its load then refuses `Limits` before any table write with the record kept, or more keys into a bucket than its chain holds, and its load then ends `MetadataFailed`. The record chunk length is a constant of the build and no line of the configuration, so a refusal that names it comes from a release that changed it: put the release back. A chunk length, a clock scale, an interval bound, a registrant bound, a shard shape or a chain room that is changed on purpose has no procedure in this runbook: `TBD - BLOCKS EXECUTION`. Stop no owner by a signal to pass this check. |
| `record` | The next composition's metadata cap or body cap admits a largest record of fewer units than the serving storage's, and the owner counted its members against it. `Record` names the count of members whose extent holds more units than the new largest record, the units and the payload bytes of the largest of them, and the units and the payload cap in bytes of the new largest record. `Uncounted` names the units of the new largest record alone: at the withdrawal no whole count of the present pool stood for those units, or the live table could not be read whole. | For `Record`: put the cap back at once, since a crash under the changed file meets no check and takes the cold road that the last paragraph of this section states. A cap whose largest record holds the units of the largest counted member is admitted. A person who means to keep the lower cap and give the counted members up with the pool reads that paragraph for the cold start: this runbook holds no command that orders it (`TBD - BLOCKS EXECUTION`). For `Uncounted` behind a drain: the composition changed between the first check and the withdrawal, and the next check counts again. For `Uncounted` on every check under an unchanged composition: the table cannot be read whole and no line of the configuration repairs it; escalate to `{escalation_owner}` with the owner entry. |
| `shard-record` | The shard record names a checkpoint that the bound layout cannot hold, or a page cap below one empty coverage page, which an owner with a fencing reads as the next refusal since that comparison stands first. Or it names a page count or a page cap other than the pair the serving tenure's fencing was built over; the refusal names both pairs. Or it states `Instance` or `Attached` reach and names a checkpoint that no session of the record can have captured: a capture of zero, a session of another generation, or an epoch that is odd or outside 2 to twice the record's attempts. The layout, the empty page and the capturing session are checks the restart itself makes of the record, asked ahead of the stop (`restart::layout_holds`, `Fencing::page_bytes`, and `possible`, module `failover::single_reach`); the comparison with the serving fencing is this check's own, since each write of a record keeps both values. The restart asks three more of the record that this check leaves: a record that names suffixes and no checkpoint, which the planned machine never withdraws over, since it resumes `cut` where the record names no checkpoint; the LSN limit, which a tenure's own writes end under; and the attempts, which the planned machine's budget and the roll's start rule read. | No line of the configuration repairs it. Retain the record and escalate to `{escalation_owner}` with the shard record item. |
| `ready` | The shard record states shared reach, and the next driver reports no reservation limits or other limits than the next start's reserving fencer takes. That fencer's ready step refuses such a driver ahead of its first reservation command (`Fencer::ready`, module `host::fencer`), and the check asks the same predicate (`ReservationLimits::reported_by`). The refusal names the driver's limits and the fencer's. Or the shard record states `Instance` or `Attached` reach, and the next driver reports reservation limits: the single-reach restart takes a driver whose statement is single reach alone and refuses this one at its statement (`SingleReachCheck::Statement`, module `failover::single_reach`). The refusal names the driver's limits. | For a record of shared reach: put the reservation limits of the next driver and of the next start's inputs to one value. For a record of single reach: put the next start's device back to the one the record's reach names, whose driver reports no reservation limits. |
| `capture` | The next start's storage carries a sequence arena (`block_roots` above 0). An incarnation over such a storage ends ahead of its `Starting` status with the fault `capture SequenceArena`, with or without a capture policy (`unserved`, module `host::incarnation`), and the check asks the same rule (`CaptureRefusal::of_arena`, module `host::duties`). | Put `block_roots` back to 0, as [RB-activation](RB-activation.md) step 3 holds every host. |
| `register` | The next composition's reader limit is 0, and the owner's start registers one reader behind its attach. | Put the reader limit back to at least 1. |
| `geometry` | The volume grew behind its bind while the owner served, and the driver saw the new capacity behind an admin poll for its statistics page. The serving owner goes on over the capacity its attach accepted. The next start's attach would refuse with `SpdkAttachError::Geometry`, since the bind's record keeps the size the bind read, so the check refuses the planned restart ahead of any drain. The refusal names both capacities in bytes: `Grown { bound: <recorded>, now: <present> }`. The owner program also prints one line that begins `the volume grew from`. A crash or a stop of the owner meets no check, and its next start holds at that refusal. | Plan a release and a new bind on each host that attaches the volume, by the item on `SpdkAttachError::Geometry` in the Deviation of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind), ahead of the owner's next stop. No edit of the next start's configuration lifts this refusal. |
| `configuration` | The record names no standby, and the plan's owner holds no judgment that admits the configuration file its next start loads. Either the loader or the plan refused the file, and the owner program's line holds that start's words for it; the program prints a line for each change of the stage or of those words, so a second fault in the file has a line of its own. The line reads `a planned restart is held: the next start is refused at its stage configuration: File: ` and then the words, which name no path: the file is the one at the owner's configuration path. The plan's words are a sentence. The loader's words are short. `Unknown(n)` is a key outside the format on line `n` of the file, counted from 1, and `Line(n)` is a line `n` that holds no `=`, a comment line among them. `Missing(Field("k"))`, `Repeated(Field("k"))` and `Value(Field("k"))` name a key `k` that has no line, that has two, or whose value is outside its type, and `Missing(Field("format"))` reads for an empty file as well. `Format` is a first line of another format. `File(Open)` is a file that cannot be opened, and reads the same for a file that is absent and for one that the owner's user cannot read; `File(Kind)` is a path that names no regular file. The loader stops at the first fault it finds, a line of the wrong form ahead of a missing key or a value outside its type, so a second fault shows only once the first is corrected. Or the reader gave no judgment, and the line says so: its thread ended, or was not placed on the recovery CPUs, or its judgment unwound. An unwound judgment holds the ask it answered and no later one: the reader stays, and the next ask, one view period later, has the file read again. A read of the file that has not answered leaves no refusal and no line: the duties ask again every 100 ms, and until the judgment arrives a due roll (`entries.roll_due` true, `entries.roll_active` false) that prints no line for any stage can be such a read. | For a refused file: correct the file at the owner's configuration path. The next ask, one view period later, reads it again, and the roll starts by itself once the file loads and plans. The serving build's loader refuses a key that only the installed executable knows, and it refuses that file at every ask: take the key's line out, let the roll pass, then add it for the start behind that one. For a reader whose thread ended or was not placed: no line of the configuration repairs it, and the tenure serves at its bound until a standby is named or its process ends; escalate to `{escalation_owner}` with the owner's line. For a judgment that unwound: the roll asks again by itself; where the same line is printed again, escalate the same way. For a due roll with no line: this runbook holds no act for an unanswered read, and the tenure serves at its bound while it lasts; escalate to `{escalation_owner}` with the owner's entry. |
| `replay` | No line of the configuration. A requested restart found no capture pass under way and the journal further above the tenure's checkpoint than a restart leaves to its next start: that start is planned for a replay of the whole delta region, and its own first pass needs the room that is left, the blocks that one pass lets in or a quarter of the region. A pass of the restart's own, behind its stop of fills, would have outlasted the deadline, since the tenure's last pass took longer than the request had left. So the request ended `resumed-deadline` with no fill stopped (`outlasts` in `host/duties_roll.rs`). The line gives the blocks above the checkpoint, the most that a restart leaves, and the seconds that the last pass took. | The tenure's next capture pass starts with the request gone and ends the hold. Send the restart again once `entries.checkpoint` names a later capture, about that many seconds on; a wave's gate sends its one retry by itself, and a retry inside that pass waits for it to the retry's own deadline. That pass begins with less than a quarter of the region left and lets in no more, so a restart behind it ends planned at the same load. |

The `record` stage counts members. A next composition whose largest record holds at least the units of the
serving storage's passes with no count, since the serving caps admitted every member. Below that, the owner walks
its live table on its own thread, a bounded count of slots in one serving turn (`MEMBER_VISITS`, module
`storage::volume::next_start`), each batch under one try of the capture mutex and of the pool gate, with no
device command, no store request and no stop of fills. It asks of each member the warm load's own question
(`fits_largest`, module `storage::volume::warm`): the units of its extent against the units of the new largest
record. It compares no bytes, so a member whose payload bytes stand above the new payload cap passes where both
hold the same units, as it loads. A length that names no payload is another fault, which a load refuses with
the same cause `Limit`, and the count leaves it out. A request stays accepted and a due roll stays due while
the walk runs. The refusal is the admission's own: no load ran, the record names what it named, and the entry
reads no load damage and no refused recovery.

The count can be too high. It takes a member that the next load would omit, one whose deadline passes before
that load, one that an acknowledged INVALIDATE covers or one bound with no portable deadline, and a member that
leaves the pool behind the visit of its slot. The serving tenure goes on admitting under its own caps, so the
count ahead of the stop of fills decides the start of the drain and nothing more. From the stop of fills on no
member joins the pool. The withdrawal takes a count only where it is whole and the pool's capture epoch and
insert step read what the count's first batch read; a whole count that an admission has passed since is walked
again from the first slot, and the acknowledged certify waits for it inside the action's deadline. A member
above the new cap that was admitted between the first check and the stop of fills therefore resumes the
restart at the withdrawal with `Record`.

The count can also be too low where the next start differs from what the serving tenure read. A next start of
another build computes its largest record and asks the load's question by its own code, and a next start under
other caps than the composition named on the turn of the withdrawal meets members that were counted against
another record.

The check holds the planned road alone: a requested same-host restart and a roll at the tenure's bound. A plan
or a cap that is changed by hand while no tenure serves meets no planned action, and neither does a crash
restart, a host-loss takeover, the target of a handoff, or the source of a transfer whose write is refused, of
unknown outcome or never issued and which then restarts on its own host. The check leaves to the next start
what only that start can ask: its mappings and the placement of their pages, the CPUs of its recovery helpers,
which the attach plan asks to be named and the load's helpers refuse where none lies in their thread's cpuset, the
driver's own attach to the device
with the queue depth the device grants it, over a record of single reach that driver's statement of its
connected pair and the reach it maps (the check asks only that it reports no reservation limits; a driver
that states neither reach or maps another is refused behind the withdrawal, `SingleReachCheck::Statement`
and `Mapped`), the owner's other start checks and its configuration (for the owner program's start: the
host's available memory against the plan's budgets and the entry in the host's table of owner budgets, both
of which the exit gives up, the owner lock, the mark of the boot, the mappings held to the host's instance
and boot, and the assignment's admission; each is asked behind the exit, where a refusal leaves the shard
with no owner until a start passes), the
incarnation's other rules on its serving inputs (the suffix bounds, a request intake with no composition, and
the capture policy's side list, budget and index; `unserved`, module `host::incarnation`), the serving
periods against the bounds, the fence and the acquisition, and the warm load of the stored bytes. The clock
it asks is one reading of a reader opened for the next start, taken on the check's own turn: a clock that
turns untrusted or widens between the withdrawal and the next start's load meets that load, and so does a
next start that opens its reader under other paths or settings than the composition's reader, or under
another build. The check refuses for the clock where the load would not: a load whose stored pairs are all
absent, on a slot that lost no data unit, opens under any reading, and the check counts no pair. It counts no
byte for the shard's coverage: a start reads that table through its fencing's own pointer and charges its
budget nothing for it. The first
start under such a change loads warm where the retained history fits the changed values. Where its load
refuses with the cause `Limit`, the start holds with the checkpoint named, unless the fallback above commits
its clear behind its gates. Behind a committed clear a bootstrap that an incarnation reaches over the cleared record
takes the cold path with no operator, whose own checks of the roots and commands can still end it short of `Live`,
and putting the line back afterwards does not return what the cleared record named. A rollout halts at its
canary where its grading reads the refusal; a start outside a rollout has no such halt. An operator who means
to give the pool up for a smaller plan or a lower cap has no procedure for it in this runbook
(`TBD - BLOCKS EXECUTION`): no command of this runbook drops a checkpoint.

## A warm plan that the engine budget cannot hold

An owner entry that reads `entries.metadata` `unloadable` with `entries.load_refusal` `memory` and
`entries.load_cause` `limit`. No other end writes that pair: a load refused `memory` for its own bytes carries no
cause. A label of its own goes in with the report's next change of form. The open's line reads
`refused OpenReason::Unfit warm plan past the engine budget, cold plan attached`: its code, the first word of
the cause, is `OpenReason::Unfit`, and the words behind it are the end's text.

**What happened.** The attach judged two plans on the engine budget (`plan`, module `storage::volume::attach`). The
warm plan is the attach's arrays over the warm count of cells, the warm envelope less the bytes of its held
windows that the recovery limits' window charges also hold, the command table, the owner's start share
(`Owner::charges`) and the capture policy's side list. The cold plan is the arrays over the cold
count of cells, the command table and the same two shares. The warm plan did not fit and the cold plan did, so
the volume attached over the cold plan. The bootstrap passed the attach gate and read the root slots as
[the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) states, and it refused the load ahead of
the first read of a checkpoint slot or a suffix block. The entry carries no retention account: the slot and the
suffix were not read, and nothing in the entry says they are clean. The tenure reached no `Live`, served nothing
and wrote nothing to the device.

**What the next incarnation does by itself.** Where every condition of
[the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) holds, the refusing incarnation clears the
checkpoint, the cut and the ancestry in one exact-version write. Where that write commits, a bootstrap that an
incarnation reaches over the cleared record takes the cold path and, where that opens the volume, refills from the
origin. Each INVALIDATE the predecessor acknowledged stays held by its coverage page, which the clear
does not write. Where a condition holds the drop (a root read that failed, a root pair the cold decision refuses,
a spent record, a lost device, an authority that withdrew), the checkpoint stays named and the entry reads
`unloadable` again at the next start that reaches its load. Once the record counts five attempts past its manifest,
the owner parks at that start's end
([a warm load that holds at every start](#a-warm-load-that-holds-at-every-start)). On a device of shared reach the warm gate passes a root pair
of two format
IDs that the cold decision refuses ([step M1](#step-m1-recognise-the-refusal) names the holds that remain), a tied
pair and a root at or above the session, so such a pair under a warm plan past the budget shows as
this end, held for the root at every start: the entry names the budget and no report names the root. Under a
committed label the root's own finding decides first and keeps its label. A clear whose reply was lost reads
`Refused(Unknown)`: the next incarnation decides from its own read of the record, and its bump refuses where the clear
commits behind that read.

**What stays a fault.** Where neither plan fits, the attach refuses and the process ends
`volume attach: Envelope`, with the checkpoint named, at every start. Where the warm plan fits without the two
later shares and neither plan fits beside them, the attach passes over the warm plan and the same budget refusal
shows behind it: the start ends `owner start: Budget(…)`, or the load installs the whole warm set, the tenure
reaches `Live` and ends `capture Memory(…)`, each with the checkpoint named. `capture Memory` ahead of the
sequence means the side list alone passes the budget. `owner start:` with `Capacity` or `Borrowed` is no budget
refusal: the endpoint's request slots pass the read buffers, or a read holds a buffer. A warm source whose layout
or recovery limits the attach refuses (`NamedSlot`, `RecoveryLimits`) ends as that refusal at every start, and no
fallback clears behind it.

**What ends it.** No setting of a running volume does. The budget is the plan's (`Plan::allowance`,
module `host::plan`): 1,073,741,824 bytes or, where they are more, a warm start's charges for the plan's entries, and no key sets it apart from the sizing, so another budget for one sizing is another build. The layout's entries, the pool's slots and the delta
region's reserved blocks follow from the sizing that the volume record's layout holds, and a start refuses a volume of another layout
than its plan's (`Plan::vet`, same module), so another value of these asks for another configuration and a new
volume.
The acknowledged invalidation intervals that the coverage holds are a term of neither plan: a start reads the
coverage's table through its fencing's own pointer and charges its budget nothing for it, so the intervals that
a shard gathers take no warm plan past the budget. Install a build of another budget ahead of a restart and not behind it: a budget lowered by mistake empties each
host that restarts under it, where a refused attach kept every checkpoint. A standby judges the plans on its own
budget at its takeover, so a standby with a smaller budget drops a warm set that the owner could have loaded.

## A plan with no room for the tables of shared pages

An owner entry that reads `entries.metadata` `unloadable` with `entries.load_refusal` `memory` and no
`entries.load_cause`. A load refused `memory` for its own bytes reads the same, so the report cannot tell the two
apart. The start's line does: it reads `refused OpenReason::SharedPages lacks_bytes=N`, and behind that the words of
this end.

**What happened.** The volume holds objects whose last bytes lie on a page that several objects share. The plan of an
owner on `nvme` or `hdd` holds the tables that read such pages where its `engine_bytes` has room for them
([tail pages that objects share](../../sizing.md#tail-pages-that-objects-share)). This plan had none: its
`engine_bytes` is smaller, or its `keys_max` larger, than those of the start before. The load met the first such
object and ended. It installed nothing, and the checkpoint stands.

**What the next start does by itself.** The same again. The refusal carries no cause, so
[the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) holds (`decide`, module `host::fallback`) and
drops no checkpoint. The supervisor reruns such a start while the shard record counts fewer than five attempts
past its manifest; the start that reaches five parks the owner
([a warm load that holds at every start](#a-warm-load-that-holds-at-every-start)), which then starts no more by
itself: [step P1](#step-p1-read-the-park-and-rerun-the-owner) makes no rerun for a refusal for memory and
escalates. The shard serves nothing until the act below. A standby judges the tables on its own
`engine_bytes` at its takeover.

**What ends it.** Every host that owns the volume or stands by for it states one `engine_bytes`: that of the start
before, or one larger by N at the least. Then the unit starts, and each object is served. With N = 0 the plan has no
figure, so take the file of the start before. The volume's contents are given up only where the volume itself is
replaced, and no step of this runbook replaces it for this end.

## A warm load held on a unit or block the device cannot read

`shard-blocked` (ticket, this slug) through step 3, for an owner entry that reads `entries.metadata` `unloadable`
with `entries.load_refusal` `unreadable`. The load ends with that refusal for a unit or block that went unread,
which has four sources (`stage_warm` in `storage/volume/warm.rs`):

- The device failed a read, or a read ended short or with a count above its request, or a stop ended it. The load
  issues no such read again in the same start, and each unit or block the read spans is unread. One read is an
  exception: the first read of a slot window that ends in an unrecovered read error, at a tenure that runs capture
  passes and over a slot of two or more data units, which the item on a lost data unit below states.
- A second read that the load issued to confirm a failed check or a withheld suffix entry failed or came back
  short, whatever its length and the status it ended in.
- Two completed reads of one unit or block returned other bytes
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) states which reads the load issues
  twice). One misread anywhere in those reads is enough.
- The shard record names a suffix longer than this build's delta region, and the replay lists the region's end
  unread, whether or not a device read failed
  ([a volume whose stored format this build refuses](#a-volume-whose-stored-format-this-build-refuses)). The load
  records the cause `Saved`, so where every unit and block inside the region was read and the other conditions of
  [the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) stand, the fallback drops the checkpoint
  and a bootstrap that an incarnation reaches over the cleared record is cold. A spent record is one of the holds that
  section names.

Step K1 tells the last from the others. For the first three the bring-up holds with the checkpoint named, the row
`load-refused` fires, and the fallback drops nothing: its verdict reads `Hold(Cause)`, or `Hold(Unread)` beside a
refusal of cause `Saved` or `Limit` (`decide`, module `host::fallback`). Each next start of the owner or of the
standby behind a takeover reads everything anew. It opens warm by itself where each read returns and passes its
checks. While the agent's row of the volume reads held, the host reads unhealthy where the shard record names a standby on another host: the agent reads the phase `Held`, and the exit label `Held` in every phase other than `Serving` (HOST-HEALTH in `host/agent.rs`). The next start's first status carries that label, and a start that ends on a record rerun hands its successor another one, so the bit follows the row the agent holds now. A standby that nominates while the bit reads false takes the shard over although the retry would have served. A hold of a volume whose role the agent marked as taken over leaves the bit as it is ([the health bit of a host](#the-health-bit-of-a-host)). Where a check fails and the second read returns the same bytes, the two equal reads confirm the first
read's judgment, whatever it is: a first hole that reads as the unflushed tail stays the tail and the load can
open warm, a failed slot unit that leaves whole entries installs the rest with a loss record, and a failure that
refuses the load stands confirmed, so the cold fallback can drop the checkpoint where its other conditions hold
([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)). The start holds the same way while the
device fails the read, save for a data unit that the item on a lost data unit below takes at a tenure that runs
capture passes, and a unit or block that returns other bytes at
each read holds every start, warm and cold alike. A warm start that holds so is rerun only while the shard record
counts fewer than five attempts past its manifest: the start that reaches
five parks its owner with the checkpoint named, and
[a warm load that holds at every start](#a-warm-load-that-holds-at-every-start) holds the act that reruns it once
the device may read whole again.

Which unread unit or block holds (`Fold::apply` in `storage/recovery/delta_replay.rs`; the corruption table's rows
`unit-unread`, `block-unread` and `suffix-damage`):

- A unit of the named slot holds: unit 0, which carries the counts, and each data unit that the next item does
  not take.
- A data unit of the named slot is lost, and holds no start, where each of these stands (row `unit-unread`): the
  tenure runs capture passes; the slot holds two or more data units; the first read of the window that covered the unit
  ended in the NVMe status Unrecovered Read Error; one read of the unit alone and each of `metadata_retries`
  further ones ended in that status; the load has classed fewer units lost than the lesser of 4 and the units of one read window; and the
  slot's decoded units hold a whole entry. Where another unit of the window fails a check, the load reads that
  unit once more by a command over it alone. Where its two reads agree, the start goes on with the rows of both
  units lost; where they differ or that command fails, the unit is unread and the start holds. Four units may be lost in a load, and no more than one read window holds; above that the units
  stay unread and the start holds. A device that fails many units at once is no device with a bad unit. The
  number is assumed (`LOST_UNITS` in `storage/checkpoint.rs`), and behind the first read that leaves a unit unread, or the loss of
  unit 0, the load reads no further unit alone. The load reads the units of at most four windows alone
  (`SPLIT_WINDOWS` there); a further window whose command fails stays unread and the start holds. The count of
  reads alone is assumed as well: `metadata_retries` is the setting that bounds the retries of a RESET root's
  write, and no reading of a real failing disk stands behind it. At 64 units a window and four retries a load
  reads one unit by itself at most 528 times. Behind failed commands over several units that is 524: each of 256
  units once, each of four units whose own read failed four times more, and each other unit once more where it
  fails its check. A window of one unit at either end of the slot adds its first and its confirming read, and as an
  ordinary window it is read behind an unread unit as well. A fifth unit whose own read fails is unread
  at that read. The reads alone of a start share one deadline, 600 s behind the attempt's begin, at which the
  serving loop also ends the start's progress statuses (`PROGRESS_US` in `host/agent.rs`): a unit whose read is due
  or under way then stays unread, and the start holds with its checkpoint named once its remaining ordinary reads
  end, which can be past the agent's silence grace of 60 s. A device on which the reads alone do not fit in that
  deadline holds each start, and the report does not tell this end from a failed read. The held incarnation's open
  line reads `first_unit_read=Late` where the lowest unread unit is one that this deadline left unread with no failed
  read of it alone. The load installs the other
  entries. The owner's entry reads `serving`, `entries.retention` counts the unit in `unread_units`, in units and not in the rows lost with it (`omitted` counts none of those rows), and names an
  unread unit as its first damage, also where another unit of the slot failed a check, and the row `retention-damage` fires. A GET of a restored entry answers
  `Contended` until the tenure's Publish names another slot, and a FILL is refused meanwhile, with the status
  that a FILL below `Live` takes; the entry reads a
  publication due until then, and the row `publication-stuck` fires where that Publish stays away, as behind a
  store that does not answer. The hold lasts one whole capture pass at the least: the Publish follows a pass that
  walks every slot of the pool at the capture policy's pace, one run of units a command with a read-back of each
  unit, and for that time the shard answers no hit from the pool and takes no fill. The hits are held as well as
  the fills because a start that ends before the Publish reads the slot again, and the rows of a unit that then
  reads may return only where no start served a row beside them. A tenure whose capture start is refused for every later turn, or for want of a free
  checkpoint slot, while that Publish is owed and no roll or accepted restart runs ends with a rerun (the duties' capture start): the next
  incarnation reads the slot again and holds no slot quarantined. The row `replacement-refused` pages a capture start
  that is refused while the Publish is owed, also where another unit of the slot failed a check
  ([RB-route-recovery](RB-route-recovery.md)). No rule of this tree bounds the count of such
  reruns in a row; each spends one attempt of the shard record and its tenure fires `retention-damage` again. Each
  such tenure reserves a suffix in the record's chain, which only a Publish shortens: once the chain holds
  `MAX_CHAIN` (4) suffixes, the next tenure's suffix reservation is refused, its log stays closed, and it refuses
  every INVALIDATE as well as every FILL until a Publish commits (the row `chain-at-cap` of
  [RB-route-recovery](RB-route-recovery.md), whose row `retention-damage` names the escalation for such tenures in
  a row). A
  start that is refused for memory or for the entry bound is tried again each view period and ends no tenure. A
  start that ends before that Publish leaves the record naming the slot, and the
  next start reads it again: where the unit then reads, its rows load. Behind the Publish no start reads the slot,
  and no row of the unit returns. A unit is judged by the reads of it alone: a failed command over several units
  spends nothing of a unit's count, and a unit, unit 0 among them, whose first read alone returns it whole is read
  and installs where it passes its checks. A unit whose own read alone returned bytes behind a failed one, came back
  short or ended in another status stays unread and holds, and so does every unit at a tenure with no capture policy.
  A start in which a slot command failed clears no checkpoint: where each unit of the command then read alone, no
  unit counts as unread, and a later refusal of that start with the cause `Saved` or `Limit` still holds, with the
  verdict `Hold(Unread)` (`failed_reads` below). A device behind a
  kernel driver reports no such status, so its units hold.
- A suffix block below its suffix's certified end holds. So does a block that a block of its suffix behind it
  follows with its identity and crc checks passed. Both stand for the blocks a start reads: of a suffix that a
  later suffix of another session follows in the record's ancestry, a start reads the blocks below the certified
  end and no other.
- A block of the record's last suffix holds where its read failed: the suffix's first hole and each block behind
  it. There a block that the tenure wrote and the store has not certified and a block that the tenure left
  unwritten read alike. A delta block names no later block, and the shard record holds a suffix's `start`,
  `certified` and `end` alone, so nothing on the medium or in the record tells the two apart, and the block may
  hold acknowledged records. A first hole that a completed read returned and that failed its identity or crc
  check is a block the tenure left unwritten or a block that landed and was damaged later, and behind a block
  that landed the tenure may have written the blocks that follow, so a block behind such a hole holds as well.
- A block of a suffix that a later suffix of another session follows in the record's ancestry holds only below
  that suffix's certified end. The later suffix's tenure certified the earlier suffix to the first hole that its
  own load read, ahead of its own reservation, and that end closes the earlier suffix: a start reads it below the
  end alone, its commands end there, and a block at or above the end takes no read, holds no start and counts in
  neither `suffix_unread` nor `suffix_missed`. Such a block can be the last block the earlier tenure wrote, with
  acknowledged records, and no start applies them, also once the block reads whole. The end stands in the shard
  record the start loads under: once the later suffix follows, a write raises it no higher than that write's cut. This
  holds for the starts of a build with this rule; [RB-rollback](RB-rollback.md) stops a rollback on a build that is
  not shown to carry it.

The cost of the hold is the shard's warmth and its service together, for the length of a restart where the cause
was one read. `entries.retention` counts the units and blocks in `unread_units` and `suffix_unread`, and it tells a
failed read from two reads that differ: `disputed_units` and `disputed_blocks` count the unread units and blocks
whose two completed reads returned other bytes, and each other unread unit or block had a read that failed or came
back short. A count of 65,534 reads that many or more, and a count that reads null is unknown. The rows
`unit-disputed` and `block-disputed` fire on a count above zero and go to the device route
([RB-route-device](RB-route-device.md)). The open line of
the held incarnation prints the same two counts beside what the report does not carry: behind the
refusal's code it prints `unread_units`, `first_unread_unit`, `unread_blocks`, `first_unread_lsn`,
`disputed_units`, `disputed_blocks`, `second_reads`, `first_unit_read` and `first_lsn_read` (the type `Unread` of
the storage's open reason). The line
carries these fields only where the load is refused, and it counted a unit or a block unread, or a failed command whose units each then
read alone. Such a command adds `failed_reads`, the count of them, and `failed_read_units`, the first unit of each. They are no damage. An owner that goes on to serve counts each
in `entries.read_failed`, and `read-failed` fires on the rise ([RB-route-device](RB-route-device.md)). The recovery line of an owner that served a hit prints the count under `failed-reads` and the
first unit of each such command under `failed-read-units`, with `-` where there is none. The open line of a start that
a command past its 30 s bound ended prints `failed_reads` and `failed_read_units` alone, behind
`MetadataOutcome::Bootstrapping`, where such a command came first. A load that lost
a unit it can install around opens warm, and its line carries none of these fields. Neither does the line of a load
that a suffix past its region alone refuses. Where a unit or block went unread beside such a suffix the line carries
them behind `cause=Saved`, and the read they name need not have caused the refusal. `unread_blocks` counts the blocks a
read left unread, where `suffix_unread` also counts the region end of each suffix recorded past its region and
the first LSN of a replay that refused its limits. `unread_units` counts a lost data unit of the item above as
well, where another unit or block holds the load beside it. `first_unread_unit`
is the lowest unread unit of the named slot, a lost one among them, and `first_unread_lsn` the lowest unread LSN that a read of the load
covered, each `-` where none is unread. The line's `disputed_units` and `disputed_blocks` are the account's two
counts without the account's limit of 65,534.
`second_reads` counts the second reads the load's decode asked for, one a slot window or suffix read. Of the reads
of one unit alone behind an unrecovered read error the first reads and the retries are none of them, and the
confirming reads of one window's units count once.
`first_unit_read` says what left `first_unread_unit` unread, and `first_lsn_read` the same for `first_unread_lsn`.
Each is one word: how the read ended that left the place unread, or for a unit one of the two words `Late` and
`Unconfirmed`. Where the load read the unit alone and that read failed, it is the unit's own read. Otherwise
the read can span other units or blocks as well, and the place that failed can be one of those. The words:

- `Nvme(<n>)`: the device failed the read with the NVMe status `<n>`, as the driver returned it: bits 31:16 of
  the completion's dword 3, printed in decimal. Its status code is `(n >> 1) & 255` and its status code type
  `(n >> 9) & 7`; bit 15 is do-not-retry. Bit 0 is the completion queue's phase bit and no part of the answer,
  so one bad sector can read 1282 at one start and 1283 at the next. The Unrecovered Read Error is type 2 with
  code 129 (`0x81`): 1282 or 1283 with no other bit set, and 34050 or 34051 with do-not-retry.
- `Kernel(<r>)`: a kernel driver's result that is no whole transfer, a negated `errno` such as `-5` or a byte
  count above the request.
- `Short(<bytes>)`: the read came back short, with that many bytes moved.
- `Stopped`: a proven stop of the device or a cancel ended the read, or the read's submission met a command
  table that was closed or stopped.
- `Refused(<reason>)`: the read's submission was refused for good, so the read reached no device. `<reason>`
  is the driver's reason by its name, such as `InvalidRange`, or `Table` where the command table's own check
  of the request refused it.
- `Late`: the first command over the unit's window ended in the Unrecovered Read Error, the load read the window's
  units one by one, and the deadline of those reads passed ahead of the end of this unit's own, its first or its
  confirming one. No read of the unit alone had failed by then.
- `Unconfirmed`: the first command over the unit's window ended in the Unrecovered Read Error, and the unit's read
  alone returned it whole and failed its check. The load already held on another unit or on that deadline, so it
  read the unit no second time.
- `-`: no unit, or no block, is unread; or the two completed reads of the lowest one returned other bytes, which
  `disputed_units` or `disputed_blocks` counts, also where a wider read over it failed on another unit.

The line names one read for the lowest unit and one for the lowest LSN. How the reads of the other unread units
and blocks ended stands in no line and in no report.

### Step K1: Read the hold and escalate

- **Effect:** READ-ONLY
- **Precondition:** the owner entry reads `entries.metadata` `unloadable` and `entries.load_refusal`
  `unreadable`.
- **Target proof:** the shard record of the entry's shard, the volume record of the volume that record names
  active, and the entry's `entries.retention`. The shard record describes the held load only where its
  `generation` line reads the `g` of the entry's `entries.tenure`, its `active` line the entry's `entries.volume`,
  its `owner` line the `writer.host` of the entry's report, and its `attempts` line the `E` of that tenure or a
  higher one (`entries.tenure` carries `2E`, and each restart raises `attempts` by one). Where one of the four
  reads otherwise or is unread, another tenure wrote the record or the match is unshown: record both readings,
  take nothing about this hold from the record's `checkpoint`, `cut` and `suffix` lines, and return to step 2
  for the shard's current owner. A takeover changes the `owner` line and keeps the volume, the generation, the
  checkpoint and the ancestry, and it goes the same way, to the successor's entry.
- **Action:** read the shard record with the commands of
  [reading a store record](README.md#reading-a-store-record) under the key `shard#<shard>` and note the
  named checkpoint, the cut and each suffix's `start`, `certified` and `end`:
  `kestrike-record 'shard#<shard>'` prints them in its `checkpoint:` and `cut:` lines and in one `suffix:`
  line for each suffix. While the record is unread those fields are unread, and so is the test of a suffix past
  the delta region. The record is read now and the load came earlier. The held entry's `entries.tenure` is a
  generation and an epoch, and the record stands at that tenure where its `generation:` line reads the
  generation and twice the value of its `attempts:` line is the epoch: a load held at `E = 2` prints
  `attempts: 2` beside an epoch of 4. Where either differs, or the entry prints no tenure, the record
  moved since that load or the step cannot tell, so say in the escalation that the fields are the present
  record's and may not be the load's. Read `entries.retention`: `unread_units` counts the slot's unread
  units and `suffix_unread` the unread suffix blocks and the replay's unread markers, and `disputed_units` and
  `disputed_blocks` count those of them whose two completed reads returned other bytes. A disputed count above
  zero is a device that returned two answers to one read. An unread unit beyond the disputed count had a read that
  failed or came back short. An unread marker beyond it had one only where the open line below names what the device
  answered for it: `suffix_unread` also counts the region end of an overlong suffix and the first position that a limits
  refusal leaves unread, and neither is a read. The account names neither the unit nor the LSN; the open
  line of the held incarnation names the lowest of each and, in `first_unit_read` and `first_lsn_read`, what
  the device answered for the read that left each one unread, as the list ahead of this step reads them. Where
  one unit or block failed its read and another differs, the line does not say by its counts alone which of the
  two the lowest is: a field that reads `-` beside a unit or an LSN is a unit or block whose two completed reads
  returned other bytes. The command that shows the line is a lab build's alone, for an owner under
  `kestrike-owner supervise` over a mappings record of format 5: over one of format 4 it has no line to show
  ([the line check](#a-record-read-failed-or-a-host-local-refusal) states why). On
  the owner's host, as the owner's user, run `kestrike-owner status --config <file>`, `cat <state>/open`, the
  same `status` again and `cat /proc/uptime`,
  with `<file>` the volume's configuration file and `<state>` the directory its `state` line names. The open file
  holds one line, `open volume=<id> incarnation=<n> refused LoadRefusal::Unreadable` with the fields. It is the
  held incarnation's line where each of these stands: `<id>` is the volume of the entry and of the `end` line that
  `status` prints; `<n>` is that line's `incarnation=`; the refusal reads `LoadRefusal::Unreadable`; the second
  `status` prints the same `end` line; and the line check reads that `end` as a held one and finds it of no
  earlier boot. Record the line whole, with both readings of `status`, the uptime and, where that check leaves it
  so, that the line's boot is unknown. Where one of them fails, the line is another run's and says nothing of this
  hold; an empty or an absent file is no
  reading. The entry names no incarnation, so the match does not show that the line is of the run the entry
  reports: a later start that held matches as well. Say so in the escalation. With
  no such line the lowest unit, the lowest LSN and the device's answer are unread. On every other build the
  command that shows an incarnation's open line reads `TBD - BLOCKS EXECUTION`, and so does the read of the
  device's error for a warm load's read: the report counts the failed command in `entries.read_failed` and
  carries no status of it. A disputed count above zero fires
  `unit-disputed` or `block-disputed`, and [RB-route-device](RB-route-device.md) takes it with the volume's
  status. Where a suffix's
  `end - start` is above the delta region's `M - (9 + K*S)` blocks (`delta_blocks` in `failover/records.rs`), the
  suffix past its region gives the refusal, and a unit or block can be unread beside it, so the length does not
  show that no device read failed. `M`, `K` and `S` stand on the `layout` line of the volume record, as its
  `units`, `slots` and `slot_units`; `kestrike-record` prints the line under the key `volume#<volume id>` of the
  shard record's `active` volume. While that record is unread the three are unread, and so is the test of a suffix
  past the delta region. With such a suffix or without, read the
  owner's next entry within the Timeout: one failed read, or one wrong read that fails a check, ends one start
  alone, and the next start reads
  anew; the first read of a slot window that the item on a lost data unit above takes ends no start by itself. A held entry rises by one `E` each incarnation and reads the same refusal while a read fails or differs. Escalate to `{escalation_owner}` with the entries, the record items as
  read and the words that name each fact above that is unread.
- **Expected invariant:** the shard record names the same checkpoint, cut and ancestry before and after. No step
  of this section clears the checkpoint, rewrites the record, formats the volume or releases a hold.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** the owner passes [the serving check](README.md#the-serving-check): a start's reads completed and the hold
  ended; record both entries and stop. Where the record matches the entry as the Target proof states and names no
  checkpoint now, or that entry reads `entries.metadata`
  `open` with no `entries.retention`, the start opened cold: record that the shard lost its warm set
  as well. A later entry that reads neither `serving` nor `unloadable` with `unreadable`: return to step 3.
  The record matches the entry, names no checkpoint, and no later entry
  reads `serving`: `checkpoint: none` is the record's state at this read, and a fallback clear is one write that
  leaves it
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)); return to step 2. The record matches
  the entry, names a
  suffix past the delta region, and the owner's next entry within the timeout still reads `unreadable` with the
  checkpoint named: a unit or block stayed unread, or the fallback held on another condition
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) names each); escalate from this step
  with the entries and the record items as read. The open file's line names the incarnation of the `start`
  line that `status` prints, a later one than the held end's: the held incarnation's line is gone, and this
  line is that start's own. That `start` is the last one on record and no proof that it runs, and the line check
  reads its boot as it reads an end's. Where the line reads `refused LoadRefusal::Unreadable`, record it as that
  incarnation's reading of the hold, with its `incarnation=`. Compare its two read fields with an earlier recorded
  line only where the shard record's `checkpoint:`, `cut:` and `suffix:` lines, read beside each, are the same: a
  unit's number counts from the named slot, and a Publish takes another slot. Of two `Nvme(<n>)` words compare
  `(n >> 1) & 2047`, the status code with its type, and no other bit. The same unit or LSN with the same `Nvme`,
  `Kernel` or `Short` answer says that a read from this place failed at each start. The line names the lowest place
  that read left unread, and another sector of the read can be the bad one. A difference says nothing. Neither
  proves a bad medium or is a ground to replace or to keep the volume: this step stays a read and an escalation.
  `Refused` at two starts shows no failure
  of the device, since neither read reached it, and `Stopped` shows none either. `Late` or `Unconfirmed` at two
  starts says that a command over the unit's window failed at each, and of the unit's own reads only that none failed. Where it reads `opened warm` or
  `opened cold`, that start opened; go on with this
  Deviation's first sentences. The open file is absent, is empty, or names any other incarnation or volume, or
  the owner runs under no lab supervisor: the line is unread; escalate with the entries and the record items
  and say that the lowest unit, the lowest LSN and the device's answer are unread. A held entry with no later incarnation of its owner
  within the timeout, over a
  shard record that counts five attempts or more past its manifest:
  the owner may stand parked at the count; go to [step P1](#step-p1-read-the-park-and-rerun-the-owner). A held entry with
  no later incarnation or report of its owner within the timeout, over a record that counts fewer:
  the rerun is the supervisor's ([RB-activation](RB-activation.md)), and one incarnation shows no recurrence;
  escalate with the one entry and say so.
- **Retry or reconcile:** none. Each restart reads every unit and block again.
- **Rollback or roll-forward:** none. The retirement of a volume is
  [RB-retirement](RB-retirement.md#step-6-exit-b-declare-the-loss)'s, under its approvals.
- **Evidence:** the entries, the record items as read and the escalation record.

## A warm load that holds at every start

A warm bring-up that ends short of `Live` with the shard record still naming its checkpoint, held or with a turn
that unwound, ends its process, and the supervisor reruns it
([RB-activation](RB-activation.md#step-1-the-supervisor-backs-off-and-keeps-retrying) step 1). On a lab host
that holds for a held end alone: a `run` whose turn unwound, as one whose store cycle ended for another cause,
ends with status 9, and behind that status the supervisor starts none until an operator has made the `reset`. Each rerun spends
one epoch and one fence of every coverage page, and on a shard of shared reach one Preempt-and-Abort, before it
loads the same checkpoint. The
cold fallback bounds those reruns by one count, read from the shard record alone (`fall_back` and
`HELD_WARM_ENDS` in `host/fallback.rs`): where the record the tenure named counts five attempts or more past its
manifest, the end parks. An end whose fallback attempted a drop does not: a drop that committed, one of unknown
outcome, one the store refused and one that was never sent each leave the end as the bring-up returned it. A drop
that its own writer refuses ahead of the request, for a load that was given no checkpoint or a record that names
another one, is no attempt.

**The figure.** It is `attempts:` less the attempt of the newest session among the `checkpoint:` line's and the
`suffix:` lines' of the record. A session prints as one number `g*2^32 + a`, of generation `g` and attempt
`a / 2`. Only a session whose `g` is the record's, whose `a` is even and above zero and whose attempt is at or
below `attempts:` is read; where none is,
the figure is `attempts:` itself. The
count judges every such end alike, whatever the load's refusal, cause and unread counts read, and
no field and no store write is added for it. The figure rises by one with each committed bump and takeover write
since that tenure, so it is a ceiling on the held warm ends in a row. A session whose attempt lies above
`attempts:` is one that no writer of the record leaves: it is not read, so a record that holds one counts from its
newest other session or from `attempts:` itself, and its park comes sooner and never later. Four held ends
of a plain restart are rerun and the fifth parks; the supervisor's backoffs behind its first four ends are 1, 2, 4
and 8 s where each of those starts ends inside 60 s of its start, and each later one is 8 s; behind a start that
runs longer the backoff is 1 s again. Behind a transfer, a takeover, a
start that died inside its load, a start that ended on a fault or a tenure that served and left neither a
checkpoint nor a suffix of its own session, the park comes sooner.

The park is the exit `Exit::Refused` with the refusal `WarmLoad`, which names the parked tenure's `(g, owner, E)`
(`host/exit.rs`). The process keeps running with no device, rereads its role once per view period and writes
nothing to the store: no epoch, no fence and no device command follow the start that parked. No timer and no load
ends the park. It ends when the role changes, which a standby's takeover of the same active volume brings, when a
role read fails on a withdrawn store client or unwinds, or on a stop request, and the process that follows runs a
whole next start. A role read that finds the volume retired, or no longer the shard's active volume, keeps the
process parked (`wait` in `host/serve.rs`). The park behind a turn that unwound is of another kind: a store call
can stand behind that unwinding that nobody proved ended, so this park reads no role and sends the store nothing
(UNPROVEN-PARK-READS-NOTHING in `host/incarnation.rs`). It ends at its stop request alone: no changed role and
no takeover of its shard ends it, and the process stays, with no device, until it is stopped.

The park publishes nothing, so what the host reports through it is what the start handed over ahead of it. The
reports carry an entry of that start only once the host agent took its status, while that agent keeps running and
its syncs list the shard's record, since the agent holds the entry in memory alone, and while the report has room
for it (`MAX_ENTRIES`). So a report with no entry of the shard does not show how the load ended.

- A load that ended with a refusal, ahead of its stage's account or behind it, handed over its held final status:
  a unit or block whose content the load could not establish, since a read failed or came back short or two
  completed reads of it differed,
  a recovery clock that did not read trusted or a pair it withholds, a refusal for memory, or a saved state the
  load refuses whose drop the cold fallback held. Its entry reads
  `entries.phase` held, `entries.ended` `held`
  and `entries.metadata` `unloadable` with its `entries.load_refusal`, and `entries.load_cause` and
  `entries.retention` where the load recorded them. The label of the
  park itself reaches no report. Where the record names a standby on another host, the health bit reads false
  at any age of that status, but for a role under the agent's takeover mark
  ([the health bit of a host](#the-health-bit-of-a-host)), and the standby takes the shard over as
  [step H1](#step-h1-read-the-holds-cause-and-the-standbys-readiness) states.
- A load that ended `collided` or `metadata-failed` behind its stage's account handed over a held final status
  as well (`held_load_status` in `host/recover.rs`), which names no refusal. Its entry reads
  `entries.phase` held, `entries.ended` `held` and `entries.metadata` `collided` or
  `metadata-failed`, with no `entries.load_refusal` and with the account `entries.retention`. The host agent
  gives that status no row of its own (`receive` in `host/agent.rs`), so the health bit reads by the agent's
  last status of the process ahead of it, as the next item states for a start that handed nothing over.
- A load that failed ahead of its stage's account with no refusal, for a slot job that panicked or the read's
  helpers that did
  not start, handed nothing over, and neither did a bring-up whose turn unwound; a held final status that the
  host agent took on no try of its hand-over reads the same. The host's reports carry no
  entry of that start's load. An entry they do carry is of another tenure or role, the held entry of the start before it
  for up to `RESTART_GRACE_US` or a waiting standby's while it is fresh, or it is the entry the agent seals for a
  process that entered no tenure (`Agent::began_short` in `host/agent.rs`): `entries.phase` `starting` or
  `recovering` with no tenure, the label of the process's last end and nothing observed of the load, where that
  label reads `held` or the agent counted an earlier start of the role since it last served. None of them says
  anything of this load. The agent's
  last status of the process reads `Starting`, `Recovering` where the
  load published its progress, or `Standby` behind a takeover: where the record names a
  standby on another host, the health bit reads false once the silence clock of that status's row is more than
  `RESTART_GRACE_US` (60 s) old, which [the health bit of a host](#the-health-bit-of-a-host) states and which a
  count of starts that did not serve turns back to the first of them,
  and from the agent's first turn where that status carries the label `held` of the process's last end.

After a restart of the host agent no status of the process stands, and with a standby named the bit reads false
once the role has had none for `RESTART_GRACE_US`.

With no standby named this shard turns the health bit false in none of the three cases and no takeover follows:
the park lasts until
step P1's act, until a role read fails on a withdrawn store client or unwinds, or until a standby is enrolled
and takes the shard over. A successor that takes the shard over from a parked owner loads the same checkpoint;
the owner's park ends at its next role read, but for the park behind a turn that unwound, which stays until its
process is stopped.
Where the cause lay in the first host,
it loads warm and serves. Where the cause lies in the volume or in its saved state, or another one meets its load,
its first end short of `Live` parks it, at a figure above the count, unless its own fallback attempted a drop.

The count judges every hold of a warm bring-up at its tenure, so it also parks a hold that is no refusal of the
load. A root slot the attach refused or left unread, an authority that withdrew ahead of `Live` and, on a shard of
single reach, a root of a version this build refuses are examples; a stop request inside such a bring-up ends
through the park at once. An unsupported root hands over a status of its own, whose entry reads
`entries.metadata` `unsupported`, and so does a hold whose authority withdrew for a suspend that the owner's
serving clock detected (`suspended_status` in `host/recover.rs`), whose entry reads `entries.withdrawal` `suspend`
and `entries.ended` `held` with no `entries.tenure`, in the phase of the authority's state; no latch keeps
either, and such an entry can be a parked owner's last. The agent seals the entry of such a status only
while its receipt of that status is at most `STALE_US` (3 s) old (`fresh` in `host/agent.rs`), so a later report
carries none of it. No next
incarnation follows while the park stands. Step 3 sends an entry that still reads by its own label to its section,
step 2's Deviation takes a report with none, and step P1 makes no rerun for any of them.

The count does not cover these: a process that dies inside its load returns no exit, and its next start counts
its bump; an owner that serves and then dies at every start raises the same figure, where those tenures leave no
session of their own in the record, and parks nowhere; a cold
start, whose record names no checkpoint, holds at every start as before; a hold of the start-up ahead of an
owner, an unwinding of it that returns its driver or its volume, and an unwinding of the fallback end the
process; behind a stop of the custody that is not proven, a release of it that unwound, or an unwinding that
leaves the incarnation itself, no park runs: the owner ends, and removes neither its files nor the mark of the
boot, where its configuration lists its host as one that may run with no IOMMU and its start read no IOMMU
that contains its devices, and on every other host it keeps its
process and its custody ([RB-hold-device](RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of));
behind tenures that served and left no session of their own,
the first warm
end can park with fewer than five such ends in a row; and a start that ends on a fault, a refused setup step
among them, is no hold: the supervisor reruns it, and its bump raises the figure all the same.

### Step P1: Read the park and rerun the owner

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED
- **Precondition:** the shard record names this host owner of the active volume and a checkpoint, and no standby
  on another host. With a standby named, wait for its takeover as step H1 states and make no stop.
  `{approver}`, not the requester, agrees to the stop on the reads of the target proof, and knows ahead of it that
  the start behind the stop spends one epoch and one fence of every coverage page, and that this start's own cold
  fallback can clear the checkpoint, so that the shard loses its warm set.
- **Target proof:** two reads of the shard record with `kestrike-record 'shard#<shard>'`
  ([reading a store record](README.md#reading-a-store-record)), `{recovery_wait}` apart and the second right
  before the stop, print the same `owner:`, `attempts:`, `checkpoint:`, `cut:` and `suffix:` lines and
  `standby: none`. A process that ended held under the count is rerun inside the supervisor's longest backoff,
  8 s, and its next start's bump raises `attempts:`; where `{recovery_wait}` is shorter than that backoff and
  one start's bump, wait that long instead. The record counts five attempts or more past its manifest, by
  [the figure](#a-warm-load-that-holds-at-every-start) this section states. The end of the
  start is read: from the owner's held entry on the host's reports, in role `owner` at the record's tenure,
  `entries.metadata` `unloadable` with its `entries.load_refusal` and `entries.load_cause`, or `entries.metadata`
  `collided` or `metadata-failed` with no `entries.load_refusal`, the entry of
  [step 3](#step-3-open-the-section-of-the-check)'s row for those two labels; or, where the reports carry no such
  entry, from the refused open the owner process offered at its start (`Composition::opens`, module
  `host::incarnation`). An entry at another tenure or in role `standby` is no entry of this end. The read of that
  open reads `TBD - BLOCKS EXECUTION`. A kept line of it is read only where it passes the line check of
  [the section on a failed record read](#a-record-read-failed-or-a-host-local-refusal) for the owner host, its
  boot, the volume and the run of the process that stands now, whose incarnation number comes from another source
  than the line; a line that fails the check, or a run whose number no other source gives, leaves the open unread.
  Where the reports carry no such entry
  and the open is unread, the end is not shown, since a start still inside its load reads
  the same; escalate to `{escalation_owner}` with the record and the fact
  that the reports carry no entry, and make no stop.
  These reads show that a bring-up ended at the count and not that its process parked: the entry and the open are
  handed over ahead of the stop of the start's custody, and behind a stop that is not proven no park runs: the
  process ends, and removes neither its files nor the mark of the boot, where its configuration lists its host
  as one that may run with no IOMMU and its start read no IOMMU that contains its devices, and on every other
  host it keeps its process and its custody. The line that shows this
  process's custody stopped and its park entered is
  `line=held-warm-park shard=<s> volume=<id> pid=<pid> incarnation=<n>`, which ends ` cycle=unproven` behind a
  turn that unwound: the process writes it once to its standard
  error, behind the stop of its custody that was proven and ahead of the park's first role read
  (`Composition::sink`, module `host::incarnation`), and the journal of the owner's unit holds it beside each line
  that the run wrote to standard error. The line is this process's where its `shard=` and `volume=` are the
  record's, its `pid=` is the process that stands now and its `incarnation=` is that of the newest `start` line
  that `kestrike-owner status` prints, with no `end` line of that incarnation. The access of that read on the
  owner's host: `TBD - BLOCKS EXECUTION`. While no such line of this process is read, make no stop and escalate to
  `{escalation_owner}`. No longer wait,
  no further read of the record and no missing line on standard error stands for it. A process whose standard error
  says that it keeps its custody, or that it ends and removes nothing more, is not
  parked: this step makes no stop for it, and its act is that line's, in
  [RB-hold-device](RB-hold-device.md#an-owner-that-prints-no-stop-is-shown-of). A record that cannot be read or decoded: escalate and make
  no stop. Where the two reads differ or the record counts fewer than five attempts, the owner is not shown
  parked: make no stop and return to step 2.
- **Action:** decide by the park's line first and then by the end read, in this order. A line that ends
  ` cycle=unproven`: the bring-up's turn unwound, the process's store cycle is not proven, and its park reads no
  role, so no takeover and no changed record ends it. Make no rerun under this step: a lab `run` that is stopped
  there ends with status 9, and behind that status the supervisor starts none until an operator has made the
  `reset`, which empties the store's records ([RB-activation](RB-activation.md) states what follows status 9).
  Escalate with the line and the refused open. An entry that step C1 of
  [RB-route-recovery](RB-route-recovery.md#a-warm-load-refused-unrestorable) names an inconsistent report: make no
  rerun and escalate with the fields that differ. An end whose entry reads `collided` or `metadata-failed` is
  read from that entry and not from its open: it is escalated by
  [step 3](#step-3-open-the-section-of-the-check)'s row for that entry, with `entries.metadata` and the account,
  and this step makes no rerun for it. An open refused with a failed metadata outcome beside no entry of this end:
  the open reads the same for a load that failed ahead of its stage's account and for one that failed behind it,
  and a missing entry tells neither; make no rerun and escalate with the open. A refusal for memory, whatever its
  `entries.load_cause`, and a saved state the load refuses, an `unreadable` end whose
  `entries.load_cause` reads `saved` among them: make no rerun and escalate. Memory with the cause `limit` is
  [a warm plan the engine budget cannot hold](#a-warm-plan-that-the-engine-budget-cannot-hold); memory with no
  cause is of the volume's budget for the load,
  which refuses again at every start of one build, configuration and checkpoint, of the host's allocator, or of a
  plan with no room for the tables of shared pages, which refuses again at every start of that plan
  ([a plan with no room for the tables of shared pages](#a-plan-with-no-room-for-the-tables-of-shared-pages)).
  The entry does not tell the three apart; the start's line names the third. A saved state is refused again at every start of one
  build, configuration and checkpoint, and behind a rerun the start's own fallback can clear the checkpoint
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)). An end that read `unreadable` with no
  `entries.load_cause` is of a unit or block whose content the
  load could not establish ([step K1](#step-k1-read-the-hold-and-escalate)), and the device may read whole again:
  rerun. An end whose `entries.load_cause` reads `clock` beside `entries.load_refusal` `unrestorable`:
  rerun only behind step C1 of [RB-route-recovery](RB-route-recovery.md#a-warm-load-refused-unrestorable) that
  reads the recovery clock trusted. That reading is the condition of one trial and does not show that the refusal
  has passed: a pair the clock withholds can refuse the next load under a trusted reading as well; where the start
  parks again, escalate with `entries.clock_class` and the candidates step C1 leaves. Any other end: make no rerun and escalate. Each escalation is to
  `{escalation_owner}`. To rerun the owner, stop the parked owner
  process and start it again. The command reads `TBD - BLOCKS EXECUTION`; it would set the stop request that
  ends the park `Exit::Stopped` (`wait` in `host/serve.rs`) and start the next incarnation. That start runs a
  whole restart, with its bump and its page fences and, on a shard of shared reach, its two Reports and its
  Preempt-and-Abort, and
  loads the same checkpoint.
- **Expected invariant:** the start behind the stop loads warm and the owner's entry reads `serving` at `E + 1`;
  or its load ends short of `Live` again and it parks at once, at a figure above the count, with `E + 1` and the
  same checkpoint, cut and ancestry; or its load reads a saved state that its own cold fallback drops, which an
  end that read `unreadable` or named no cause does not rule out: that start ends held with no park, a drop that
  committed leaves `checkpoint: none`, and the start behind it opens cold. Behind a drop of unknown outcome, one the
  store refused or one that was never sent that start parks as little, and the record says whether the checkpoint
  is still named. No step of this section clears the checkpoint, rewrites the record, formats
  the volume or retires it.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** the rerun parked again, with `attempts:` at `E + 1` and the same checkpoint: the cause stands;
  escalate to `{escalation_owner}` with the entries and the record item as read. The stop command returned no
  result: read the record; `attempts:` at `E + 1` under this owner shows that the rerun ran, so make no second
  stop. `attempts:` still at `E` behind the stop: no next start ran; where the run of a lab owner ended with
  status 9, the supervisor starts none until a `reset`
  ([RB-activation](RB-activation.md#step-1-the-supervisor-backs-off-and-keeps-retrying) step 1); escalate. The
  record names another owner of the same active volume: a takeover ended the park; return to step 2 for the
  successor's entry. The record names another active volume: the process stays parked on the old one; return to
  step 2.
  The record names no checkpoint: a start's own fallback cleared it
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)); record that the shard lost its warm
  set and return to step 2. Any other reading
  at the timeout, an `attempts:` above `E + 1` or another refusal among them: return to step 2.
- **Retry or reconcile:** one rerun an execution of this step. Each rerun spends one epoch and one fence of every
  coverage page, and a second rerun is a new execution, with its own reads and its own approval.
- **Rollback or roll-forward:** none. The bump of the rerun's start stands. The retirement of a volume whose
  checkpoint no start can load is [RB-retirement](RB-retirement.md#step-6-exit-b-declare-the-loss)'s, under its
  approvals.
- **Evidence:** the requester and the approver, the two record reads with their times, the entries or the fact
  that the reports carry none, the end read, the time of the stop, and the record after the rerun with its
  `checkpoint:` line.

## A volume whose stored format this build refuses

`shard-blocked` (ticket, this slug) through step 3, for an owner entry that reads `entries.metadata`
`foreign-format`, `unsupported`, `format-mismatch` or `slot-unreadable`, or `entries.metadata` `unloadable` with
`entries.load_refusal` `stale-write` on a volume an earlier build formatted, and the blocker `RetirementRequested`
in `status.json` for a shard whose owner entry reads `foreign-format` (index id `RB-unsupported-volume`, which no
alarm row names). `metadata-unsupported` (ticket, this slug) fires on an entry that reads `entries.metadata`
`unsupported` in phase `recovering` or `withdrawn`. The row reads the host's entry, and the shard's class is apart
from it. Where the owner's entry at the shard record's tenure decides the shard's class, that entry
classes it `recovering` or `withdrawn`, which `shard-blocked` does not count; a hold on the entry, or a survey
state of the shard such as an impaired volume, can still class it `blocked`, and step 1 then routes it by that
state first. An entry that names no tenure, as the one the host code builds for a hold over a root of an
unsupported version, joins no shard and sets no class. `owner-ended-fault` (ticket, this slug) fires on an owner
entry that reads
`entries.ended` `fault`; step 3 sends both here. On this tree the host code builds a final status with an entry
for a bring-up that held or faulted at the ends the list below states, and the
supervisor that hands such a status to a host agent ships on no tree, so neither row fires on such a bring-up's
own entry in a deployment until a build seals it. A bring-up that parked on a retirement request stands apart from
that limit: its park publishes the parked status with the entry of its request, and neither of the two rows reads
that entry. No production binary runs an owner process or a host agent on this tree. The label `fault` reaches one
more entry: the next incarnation carries its
predecessor's exit label on every status but a final one that states its own exit (a held status, a parked one
and the final status of an end ahead of serving, EARLY-END in `host/recover.rs`), the serving duties
publish it
and the host agent seals it. The supervisor gives the label to the successor of a signal's death and of a served tenure that
ended with no plan as well. `owner-ended-fault` reads the label and no phase, so where a starter runs a
successor behind such an incarnation, the row fires on the first report that carries the successor's entry.
The row reads no tenure: it fires once on a run of consecutive reports of the host whose owner entry for the shard
and the volume reads the label. A report of the host that omits the entry, or carries it under another role or
with another exit label or none, ends the run, so the label on a later report of the same tenure fires the row
again, and that second ticket reports the same fault. The entry of a second successor that reads the label on
the report behind the first successor's last continues the run and raises nothing more, so a later
`entries.tenure` under the label on the reports of an open ticket is a second fault that the row did not
ticket. A ticket of the row on a serving entry reports a fault that a rerun cured, and step M1's Deviation ends
it where the entry reads `serving`; the section [An owner that ended by a fault or a signal](#an-owner-that-ended-by-a-fault-or-a-signal) takes it first; it is no alarm for a bring-up that keeps faulting, whose own entry no
deployment of this tree seals.
The section rests on the root encoding `VERSION` of `storage/recovery/block.rs` (`0x8004` on
this tree), on the sealed root's encoding `SECTORED` beside it (`0x8005`), and on the root area of `failover/records.rs` (`ROOT_UNITS`, `MAX_ROOT_UNIT`): a build that changes
any of them changes what step M1 reads.

What it means: the volume was formatted by a build of another root encoding, its device reports a persistence unit
this build does not admit, a slot records another layout than this attach derived, a root
block's version field is damaged, or the read of a root slot failed. The host
will not format the volume, and no rerun, retry or takeover changes a stored format, a unit or a damaged field; a
failed read is probed again at the next attach. The remedy for a volume of another format is its retirement to the
spare through [RB-retirement](RB-retirement.md), and the build raises that request itself.
[Step M1](#step-m1-recognise-the-refusal) holds the `foreign-format` entries its rule names, with the request
standing and the volume retained, and escalates them.

The code tells a volume of another format from a damaged one by the root pair:

- Every attach probes root slot A and then slot B before it reads anything else from the medium (a reservation
  command is no medium I/O, and a due reservation Report may go out during the bootstrap): a cold attach (the tenure's shard
  record names no checkpoint) before it decides the RESET, and a warm one (a restart or takeover whose record names a
  checkpoint) before its first slot or suffix read (ROOT-GATE in `storage/volume/metadata.rs`, READ-ONLY-PREFIX in
  `storage/volume/warm.rs`). Neither probe writes.
- A root whose magic and role match, whose version differs from `VERSION` and whose crc checks over the whole block
  is a whole root another build wrote (`Undecodable::Foreign`). When a slot holds one and neither slot holds a valid
  root of this build's version, the bootstrap ends `MetadataOutcome::ForeignFormat { slot, version }` (FOREIGN-FORMAT
  in `storage/recovery/root.rs`), cold or warm, with no other read and no write; the sealed items below state
  the one root a cold attach refuses and a warm one reads as invalid. The owner's entry reads
  `entries.metadata` `foreign-format`, and while the tenure's authority stands,
  neither withdrawn nor closed, the bring-up parks with `Exit::Retire` at the tenure's `(g, owner, E)`
  (STORED-FORMAT-RETIRES in `host/serve.rs`): the retirement request a restart refused on `Check::Volume` raises.
  The parked entry of that request carries no readiness: `entries.readiness` reads null on it, since `ended_short`
  in `host/serve.rs` builds the entry from the owner in the bring-up's custody (`short_request_status` in
  `host/recover.rs`), with its recovery part dated at the rise's last reading of its turn clock, at no new clock
  sample and under no serving duties; `Status::parked` keeps the entry, and the park publishes it.
  A bring-up whose authority withdrew with no flip request, or closed, by the turn that reads the refusal holds
  (`Exit::Held`), and on a shard of shared reach the tenure that next attaches the volume raises the request. A single-reach tenure (the shard record's `reach:` line reads `instance` or `attached`) whose authority stands raises no retirement request: its record names no spare and the
  reconciler flips shared records alone, so the bring-up ends the process as `Exit::Fault` with the text
  `serve: a single-reach tenure found a foreign format and requests no flip` (`SINGLE_REACH_FOREIGN` in
  `host/serve.rs`). For that fault the owner hands over no final status, as for every bring-up that held or
  faulted at an end the item on the report below does not list, so no entry of a host report reads
  `entries.ended` `fault` for that end; the supervisor sets which exit label the next incarnation's
  first status carries, and it sets no entry for that end. Escalate to `{escalation_owner}` with the shard row, and with that exit text where it was read; step M3 serves
  no request for it. The zone loop reads an owner
  entry of `foreign-format` as a retirement request only on a shard of shared reach, and there only while the entry carries an `entries.serving` state other
  than `withdrawn` or `closed`: the shard's state and blocker then read `RetirementRequested`, and the loop plans no
  step for it (`requests_retirement` in `failover/zone_loop/plan.rs`). An entry of `foreign-format` that carries no
  `entries.serving` state reads no request by that label. The owner writes the serving state beside the label in
  each entry it builds (`Owner::report_entry_at` in `net/owner.rs`). A volume of the layout before the root area
  carries root version `0x8003`.
- A root whose version differs and whose crc does not check, the mark a damaged version field leaves, decodes
  `Unsupported`. A cold attach refuses `MetadataOutcome::Unsupported { slot, version }`, and so does a cold attach
  that finds a whole root of another version beside a valid root of this one; the owner's entry reads `unsupported`
  and the bring-up holds (`Exit::Held`, HOST-LOSS-KEEPS-VOLUME), with no request. On a shard of shared reach a warm
  attach goes on to its load
  over such a root pair, over an invalid root, and over a slot whose probe read failed beside any peer but a whole
  root of another version, which the next item covers; so a damaged root area alone holds no warm volume of shared
  reach. On a shard of single reach the labeled gate decides the pair (`warm_gate_under` in
  `storage/recovery/root.rs`): under no label or a pending label the warm attach ends with the pair's validation
  refusal, `unsupported` and `slot-unreadable` among them, or `other-device` where validation passes; under a
  committed label it goes on to its load only beside a valid root that carries the label's format ID and with no
  valid root of another ID, apart from one that stands strictly below the label's root ([the single-reach
  section](#a-single-reach-device-that-is-not-the-recorded-one) states that pair). Every other pair ends with its
  validation refusal where validation has one, `format-mismatch` for the label's own root beside a root of another
  ID that ties it or stands higher among them. Past validation it ends
  `blank-device` where every byte of both slots is zero, `other-device` where a slot holds a valid root of another
  ID and the other holds a root of that same ID or zeros alone, and `slot-unreadable` at a damaged slot (`unowned` in
  `storage/recovery/root.rs`). Behind the gate and ahead of the load come the check of the other
  root positions, over an atomic metadata area, and the reads of the wider roots, over a sealed area whose two
  slots read invalid, as [the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one) and
  the sealed item on the warm attach below state.
- A root slot whose probe read failed shows nothing about its contents. A cold attach ends
  `MetadataOutcome::SlotUnreadable { slot }` at the first slot whose read failed, slot A first, whatever the other
  slot holds: slot A's failed read ends the bootstrap before slot B is read (`apply_metadata` in
  `storage/volume/metadata.rs`). A warm attach records the failed probe as unread. On a shard of shared reach it
  ends the same way only where
  the other slot holds a whole root of another version (`warm_gate` in `storage/recovery/root.rs`): that pair is
  undecided, since the unread slot may hold a valid root of this version. On a shard of single reach it ends the
  same way under no label or a pending label whatever the other slot holds, and under a committed label unless
  the other slot holds a valid root that carries the label's format ID, beside which it goes on to its load
  (`warm_gate_under`). A load that goes on beside an unread slot is decided by the slot that was read, and in
  two cases a clean read of the other slot ends the attach. On a shard of shared reach whose read slot holds
  zeros or an invalid block, a whole root of another version in the unread slot ends the clean attach
  `foreign-format`, and with that read failed the attach opens; that takes a volume which another root version
  formatted, a second root block that is zeros or damaged, and the failed read. Under a committed label on a
  sealed area, a root of another format ID that ties or stands above the label's root in the unread slot ends
  the clean attach `format-mismatch`, and with that read failed the attach opens beside the label's root; no
  tenure of the label's record writes such a root, since a cold open under no label or under a label of another
  ID ends `other-device` with no write over the label's roots. In both cases the load checks each unit and a
  GET each record, and the attach serves no byte that fails them: the first opens in place a volume that the
  clean attach asks to retire, and the second serves the label's checkpoint on a device that a writer outside
  the record has touched. On an atomic area that load waits for the
  label's check of the other root positions, and the attach ends `slot-unreadable` as well where the check needs
  a byte that no read returned and no whole candidate of the same check verifies, whose typed refusal comes
  first. Over a sealed area whose two slots read invalid it ends so as well where a read of a wider root fails
  or would end past the device's usable capacity.
  On a shard of single reach under a committed label the same code also ends an attach, cold or warm, whose reads
  succeeded: a slot that holds neither a valid root nor zeros alone is damaged, its bytes can be the label's own
  root, and beside no valid root of the label's ID the attach ends `slot-unreadable` at that slot, slot A first.
  Where the attach ends on the unread slot, on a damaged one or on such a read, it
  writes nothing,
  the owner's entry reads `entries.metadata` `slot-unreadable` and `entries.readiness` `withheld`, and the bring-up
  holds (`Exit::Held`): the refusal raises no request, under an authority that stands included. The next attach
  probes both slots again and decides by what it reads. On a shard of shared reach it raises the request once both
  reads succeed over a root pair of another format. On a shard of single reach such a pair raises no request: the
  bring-up ends the process as `Exit::Fault` with no `entries.ended`, and the entry is escalated as the `Foreign`
  item above states.
- The sealed items below state what the bootstrap does on a device the driver admitted. On a device of kind `nvme`
  or `hdd` no host sequence reaches the bootstrap outside the crate's test build and a lab build of the measuring program (the feature `measure` and the lab cfg together): outside those two no attach authority of a host sequence is admitted for a single-reach kind (`serves_kind`), whether or not the device table accepts the kind, as it accepts `nvme` and `hdd` on `1d0f:8061` in every build, so the single-reach fencer refuses `SingleReachCheck::Unsupplied` before its connect (`Fencer::single_reach`), each single-reach attach entry refuses before the device lock (`single_entry` of the SPDK driver), and the host gate refuses a driver of such a kind ahead of the volume's attach (`AttachShape::admit_serving`); the `measure` build without the lab cfg, whose `kinds-*` subcommands select such a kind through `assume_label`, runs no host sequence, and the owner program `kestrike-owner` selects no such kind in any build. The host forms no device acceptance record on that path, and no root read,
  RESET or format runs. One shipped program reaches the bootstrap on such a device, and it is no host sequence: `kestrike-soak` on an instance's NVMe disk, kind `nvme` on the controller `1d0f:cd01`, and on an `st1` volume, kind `hdd` on the controller `1d0f:8061`. Its attach admits the authority of such a mapping by the soak's own rule (`soaks_kind`, which `SpdkDisk::attach_mapped` asks where `serves_kind` refuses), and it formats the device under its own tenure. It refuses a mapping of kind `hdd` on a directly attached disk (`1d0f:cd02`) ahead of its store, it publishes no report entry, and no step of this runbook reads its run. The incarnation parks on the fencer's refusal ahead of its sequence, and its entry reads
  `entries.recovery.check` `driver` with `next` `stop` (`begin` in `host/incarnation.rs`). No shipped composition
  constructs that fencer, so no deployment's report holds that entry. Under the test build's assumed supplies the attach connects and forms
  the record: a namespace whose Identify data sets NMIC bit 0, sharing, reads `SupplyRefusal::SharedNamespace` in
  the S3 slot, and the attach returns `SpdkAttachError::Unsupplied` with the record before any root read, RESET or
  format. Where such a device's atomic unit is below 4096 bytes the record's S2 slot
  reads `Mechanism::Sealed`.
- On a device of kind `nvme` or `hdd` whose atomic unit is below 4096 bytes the metadata area is admitted as
  sealed blocks (`Area::new` in `storage/recovery/persisted.rs`), and a root write can tear in 512-byte sectors. On
  such an area a root whose magic matches, whose version or recorded layout differs from this build's and whose crc
  fails is a torn landing: it reads as an invalid root, the slot holds no root, and the cold attach decides over
  the other slot, so the entry reads neither `unsupported` nor the mismatch of another recorded layout for it. Two
  slots that both read so end the attach `MetadataOutcome::Unformatted` with no write only after every candidate
  read has completed and none found a whole root: the blocks at bytes 8192, 12288 and 16384 and, behind a torn
  slot A whose header records a unit `U` above 16,384 bytes that the read at the recorded length admits, the
  block at byte `U` (the items that begin "Before a sealed cold attach writes" and "Beside a torn slot A"). A candidate read that fails or comes short ends
  `MetadataOutcome::SlotUnreadable { slot }` at slot B with no write. After an unformatted end the host bring-up
  and the soak format the volume (`turn_up` in `host/serve.rs`). A whole root of another version or of another
  recorded layout, whose crc checks, refuses with no write: as the `Foreign` and `Unsupported` items above state
  for another version, and `MetadataOutcome::FormatMismatch` for another recorded layout. Rows
  `root-invalid`, `root-unsupported` and `root-format` of the corruption table in `storage/recovery/mod.rs` state
  the rule.
- On such a sealed area every 512-byte sector of a root slot, a checkpoint unit and a delta block carries the
  write identity of its block, and the reader checks it beside the crc (the rule SECTOR-IDENTITY of the recovery
  module). A root whose sectors carry two identities is a torn landing whatever its crc
  reads: it reads as an invalid root and the cold attach decides over the other slot, as the item above states. A
  checkpoint unit or a delta block whose sectors carry two identities reads as a failed chunk check (rows
  `unit-chunk` and `block-chunk` of the corruption table), so a unit loses the entries with a row on it and a
  block is a hole of its suffix. The sealed root has encoding version `0x8005`, and the sealed unit and block have
  keys of their own. A device whose verdict changes between attaches so reads as follows: an area admitted as
  atomic refuses a sealed root as a root of another version (`foreign-format`, or `unsupported` beside a valid
  root), a sealed area reads a root of the atomic encoding by its crc and resets over it, and each area reads a
  checkpoint unit or a delta block of the other encoding as a failed header (row `header-identity` of the
  corruption table). The warm load then does what rows `unit-header` and `block-header` state: it refuses
  `Unloadable(StaleWrite)` when the failed data units leave no whole entry of the slot, or when the first failed block of a suffix
  lies below the certified end or before a block of its suffix that passed its identity and crc checks and that the replay takes for a later
  command's, by the command start that the block names, or by its own LSN where its content does not decode, and the bring-up holds
  with the checkpoint still named; the cold fallback covers that refusal
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)). Its cause follows the source: failed
  checkpoint units read `stale-write` with the cause `Limit` where every failed unit verifies under the other
  encoding and with the cause `Saved` otherwise (`Damage::cause`); a failed
  suffix block takes its class from its first failure (`SuffixReport::damage_cause`): `Limit` where that failure is
  a header key mismatch on a block that verifies under the other encoding, or an insert of a session the reader
  admits and of an incarnation above 0 that this build's load limits refuse while its expiry pair is absent or
  well-formed, and `Saved` for every other first failure, an insert of the incarnation 0 or of an expiry pair that
  is neither absent nor well-formed among them. The load reads the cause `Limit` where the first failed block of each damaged suffix whose
  block was read has the class `Limit` and no earlier refusal ended the load, and `Saved` otherwise. So a suffix
  whose first failed block is of the other encoding reads `Limit`, a block of this build's encoding whose first
  failed record is an insert that fails only this build's load limits reads `Limit` as well, and a block whose
  checksum fails reads `Saved`. A block at or above the certified end that the start reads and that passes every identity and checksum
  check of the other encoding, the sealed sector identities among them, ends the warm load
  `Unloadable(OtherEncoding)` before any install (row `attach-other-encoding`). The attach takes the first
  refusal that applies, in the corruption table's order: the slot's verdict, `Unreadable`, `OtherEncoding`,
  `StaleWrite`, then `Unrestorable`, with one exception: a slot's verdict of `Entries` by the rule of
  the final set, the slot's entries and its suffix's together, yields to `Unreadable` where a block of the suffix
  failed its read (row `attach-unreadable`) or its two reads returned other bytes. The `Unloadable(Units)` of the
  restored entries stands outside that order, behind it and behind the conversion, at the restore. So a load that holds a failed block below the certified end and also such a
  block at or above it refuses `Unloadable(OtherEncoding)`, and the `StaleWrite` refusals of the sentence before
  stand for a load with no unread unit or block and no such block. For `OtherEncoding` the entry reads
  `entries.load_refusal` `other-encoding`, which names a block whose bytes verify under the encoding of the other
  verdict, apart from a failed checkpoint's `stale-write`. A device verdict that changed between attaches is one
  cause of such a block; the check observes the block's encoding and reads no earlier verdict. On this refusal the
  bring-up does what it does on every unloadable warm state (`turn_up` and `bring_up` in `host/serve.rs`). The
  attach has written nothing, the storage's readiness reads `withheld` and the shard record still names the
  checkpoint. The bring-up ends `Exit::Held` at the tenure's `(g, owner, E)` and returns the owner in its custody;
  where the tenure's authority withdrew with a flip request it ends `Exit::Retire` at that request's target. For a
  held end it first takes the cold fallback's verdict from that owner and then builds the held load's final
  status, whose entry reads `entries.metadata` `unloadable` beside `entries.load_refusal`, the cause the load
  recorded (`entries.load_cause`) and its retention account. A held end on a load that ended `collided` or
  `metadata-failed` builds that status with the load's own label and no `entries.load_refusal`, as the list
  below states. Under a verdict of drop it keeps that status for the
  fallback; otherwise it hands the status over to the incarnation's status cell before it returns. The bring-up
  clears nothing itself: the clear is the one store call of `fall_back`, which the bring-up's caller makes on the
  result it got back. The stage records the cause `Limit` for this refusal, so the cold fallback covers it
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)). Where the owner's composition calls
  the fallback and every condition of the drop is met, the refusing tenure clears the named checkpoint by one
  exact-version write and a bootstrap that an incarnation reaches over the cleared record is cold. Where the composition
  does not call it, a condition is unmet or the clear does not commit, the record keeps the checkpoint, and each next
  incarnation that reaches its bootstrap loads warm and refuses the same way while what decided the refusal stands. Where
  a condition is unmet, the reruns end once the record counts five attempts past its
  manifest and the owner parks ([a warm load that holds at every start](#a-warm-load-that-holds-at-every-start)). A
  checkpoint of unit 0 alone whose unit 0 was read in full and failed its header or chunk
  check loads warm only where its suffix refuses nothing, since unit 0 holds counts alone and that damage loses no
  entry (rows `unit-header` and `unit-chunk`); beside a suffix block of the other encoding that the start reads at or above the
  certified end the load ends `Unloadable(OtherEncoding)`, and a suffix's other refusals stand as well. A unit 0
  that went unread refuses `Unloadable(Unreadable)` (row `unit-unread`), and a unit 0 that passes its checks and
  contradicts the named unit count or its own counts refuses `Unloadable(StaleWrite)` (rows `unit-count` and
  `unit-0-counts`).
  A suffix whose failed blocks lie at or above the certified end, verify under neither encoding and come after every
  block of their suffix that passed its checks loads warm without those blocks' records. A unit or block that went unread refuses `Unloadable(Unreadable)` ahead of this refusal. The limit of the check: a sector that holds bytes of
  no write of this encoding is read as its block's when its first 16 bytes equal the block's identity and the
  crc matches as well.
- On such a sealed area a cold attach reads a root that an earlier format wrote under a longer unit at its
  recorded length. A slot A whose first block has the magic and records a longer unit that is a whole number of
  4096-byte blocks and at most 262,144 bytes (`WIDER_READ` in `storage/recovery/block.rs`) is read one 4096-byte
  read at a time and judged by the crc over the whole recorded block: a root that verifies keeps its refusal with
  no write, also behind a format request, and one that fails is torn. That bound lies above `MAX_ROOT_UNIT`: the
  writer of the earlier encoding version `0x8003` held no cap on a root's unit, so a whole root of that version
  can record 32,768 bytes or more and still refuses as the `Foreign` item above states. Each read ends within the
  device's usable capacity; a read past that end, like a read that fails or comes short, ends
  `MetadataOutcome::SlotUnreadable { slot }` with no write, and such a root is never torn. A root that records any
  other unit is judged on the 4096 bytes held. A limit follows for a unit above that bound: behind a warm load
  refused with the cause `Saved` or `Limit`, the cold fallback drops the checkpoint beside a slot A whose first
  block records such a unit, and the cold open of the next incarnation writes its roots over that block
  (`host::serve::record_tests::reach_fallback_tests::limit_on_a_sealed_area_a_single_reach_restart_drops_beside_a_nominal_root_of_a_unit_above_the_wider_read_s_bound_and_the_cold_successor_writes_over_it`). After a slot A that
  verified, slot B is read at the byte the longer layout puts it. After a slot A that is torn, slot B is read at
  byte 4096 as one sealed block, whatever unit its header records, and a valid root there is the volume's own.
- Before a sealed cold attach writes, a RESET over the volume's own root as well as the end as unformatted, it
  reads the slot B position of each longer layout (bytes 8192, 12288 and 16384) the same way. A whole root there
  refuses with no write, also beside a valid sealed root and also behind a format request: the entry reads
  `format-mismatch` for a root of this version under the longer unit, `unsupported` for a root of another version
  beside a valid sealed root, and `foreign-format` for a root of another version with no valid root beside it. A
  position that holds no root of its unit, or a root whose crc fails, changes nothing: the RESET or the
  unformatted end stands. A sealed cold attach so makes five root-area reads ahead of its first write, and more
  where a header records a longer unit. Each of those reads after the two slot probes takes its 4096 bytes from
  the recovery I/O share as it is submitted (the share's SHARE-BEFORE-ISSUE rule), and waits staged for a later
  tick while the share's bucket is full. A read of those that fails or comes short ends
  `MetadataOutcome::SlotUnreadable { slot }` with no write (`probe` and `beside` in `storage/recovery/root.rs`).
- Beside a torn slot A whose header records a unit `U` above 16,384 bytes that the read at the recorded length
  admits (a whole number of 4096-byte blocks of at most 262,144 bytes), the attach reads one more position after
  those three, before it writes: the block at byte `U` at length `U`, where a layout of the earlier encoding
  version `0x8003` puts slot B. A whole root there refuses as a whole root at the three positions does, with no
  write, also beside a valid sealed root at byte 4096 and behind a format request. A block there without the
  magic, with another recorded unit or with a failed crc changes nothing: the RESET or the unformatted end
  stands. A read there that fails, comes short or would end past the device's usable capacity ends
  `MetadataOutcome::SlotUnreadable { slot }` at slot B with no write, and a valid sealed root at byte 4096 does
  not change that. The attach reads byte `U` in two cases, each after slot A's read at its recorded length
  completed: as slot B's own position where that read verified (the item on a root of a longer unit, above;
  `probed` in `storage/volume/metadata.rs`), and as this last candidate where it ended with a failed crc
  (`candidates` in `storage/recovery/root.rs`). A read of slot A that fails or comes short ends the attach at
  slot A with no read at byte `U`. Two limits stay. A slot A header that lost its magic names no byte `U`, so an
  intact slot B at 32,768 bytes or more does not hold the attach then. The first 4096-byte piece at byte `U` must
  end within the device's usable capacity, and a header there that holds the magic and records `U` needs every
  piece through byte `2U`; the largest such end is byte 524,288, for a unit of 262,144 bytes. On a device whose
  usable capacity ends short of a needed piece the attach ends `SlotUnreadable`.
- On such a sealed area a warm attach judges each root slot on one read of 4096 bytes, slot A at byte 0 and then
  slot B at byte 4096, ahead of its first slot or suffix read (ROOT-GATE in `storage/volume/metadata.rs`). It
  decodes each slot on the bytes that read holds (`probe` in `storage/recovery/root.rs`), under the torn-landing
  and sector-identity rules of the items above, and counts a slot whose read failed as unread. On a shard of
  shared reach the gate decides that pair as the `Foreign`, `Unsupported` and failed-read items above state
  (`warm_gate`): it ends `foreign-format` where both reads completed, a slot holds a whole root of another version
  and neither slot holds a valid root, ends `slot-unreadable` where one read failed beside such a whole root, and
  goes on to the load over every other pair, two invalid slots among them. On that reach the gate reads no slot
  at a longer unit. Where slot A's first block records one, the crc of that root covers its whole recorded
  length, so the slot reads invalid on the 4096 bytes held, where a cold attach reads the root whole and keeps
  its refusal
  (`volume::warm::read_tests::a_warm_sealed_attach_judges_a_root_of_a_longer_unit_on_the_bytes_its_one_read_holds`).
  A load that opens makes those two root reads alone. Where the load ends refused with the cause `Saved` or
  `Limit` and nothing unread, and one of two things held at the gate (the gate's pair would reset or format; or
  slot A's first block records a longer unit and the gate's read of slot B returned a block), the attach reads the
  root pair again as a cold attach does, slot A at its recorded length, slot B and each longer layout's slot B
  candidate, before it ends with the load's refusal. Those reads are the evidence of the cold fallback's root
  answer ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)) and are charged to the recovery
  I/O share; a failed or short one, a refusing pair and a whole root at a candidate store a refusing answer.
  Behind the last candidate, where no read before it stored a refusing answer, the attach submits one confirming
  read of slot A's first block, charged as well. An answer is stored, and the attach ends with the load's
  refusal, only by the step that moves the storage's readiness from `Loading` to `Withheld`; a step that finds
  the readiness already moved stops the attach with no outcome and no answer. A confirming read that completes
  whole stores the permitting answer while the tenure's serving machine still admits a checkpoint-root command
  and the volume reads no device loss behind that admission;
  where the machine denies it, the attach withholds the readiness and stops with no outcome and no answer. A
  confirming read that fails or completes short stores a refusing answer, a failure that also withdraws the
  authority included. Before the answer is stored, a close or a device loss the volume observes stops the attach
  with no outcome and no answer; a confirming read whose completion never arrives ends the attach held with no
  outcome and no answer at a step in a drained tick, a tick whose pick ran with room, returned no completion and
  whose driver stated its queue empty, where a valid sample reads it outstanding strictly more than
  `BOOTSTRAP_COMMAND_BOUND_US` (30,000,000 microseconds of awake time, adopted on `1d0f:cd01` against the figures of RB-activation step 9, assumed and unmeasured for this read on every other device) past its stamp and one more pick behind that sample is empty and
  drained as well, unless a close or a device loss the volume observes ends it first. The read's accepted submit leaves it without a stamp, and it takes as its
  stamp, once, the first valid sample at or above the highest sample the bootstrap has observed that a check of the metadata step which reads no command overdue takes in a drained tick behind
  that submit. The count starts at that check, behind the driver's poll of that tick, by which on the SPDK driver the command's doorbell has rung, in that poll or an
  earlier one: it omits the awake time between the acceptance and the stamp, a stall of the owner ahead of that poll included, can run short of the read's awake
  age and never over it, and is no admission age; a failed sample, and a sample below that highest one, starts no count and shows no expiry, nothing is rebased,
  and while samples keep failing no count starts, no check reads an expiry and no finite time to the end holds, while the count of a stamped read is the next
  valid sample less its stamp, so the time across failed samples counts in full at that check. The bound assumes faithful monotonic readings: a single false
  forward reading raises the highest sample, so every lower reading after it starts no count and shows no expiry
  until the clock reaches that reading. No finite time to that end holds without drained ticks and progress of the
  clock: not while every tick skips its pick, its pick returns a completion, a stale one among them, or its driver
  does not state the queue empty, and a driver that states nothing reads no expiry; the measurement cell's capped
  driver forwards its inner driver's statement, latched loss and loss word, and a run of the measurement cell shows nothing of this check,
  which reads one fixed clock sample there; with a standing authority, a stamp and valid advancing samples the attach ends held at the first drained
  tick strictly past the bound whose pick behind the sample is empty and drained as well and observed no loss, with the read still outstanding.
  On the SPDK driver the cases of [RB-activation](RB-activation.md) step 9 run the driver's own statement over
  scripted native work, a cold bootstrap through the command table and the tick over the native fake, and a sealed
  warm open over the native fake through the real tick; the cases of a stall of the owner ahead of the driver's poll stand over the reserving test double, and none runs the driver's native poll across a stall. A withdrawal of the
  readiness, or of a record-basis tenure's authority, ends the host's bring-up while that read is still in the
  device. Behind the readiness move a withdrawal leaves the outcome and the answer as they stand, a withdrawal that
  lands between the move and the store included, and so
  does a close that reads no device loss. A device loss reaches the volume in three ways. The command table
  relays it: an open table becomes
  lost at a submit the driver refuses for the loss, and where the driver reports a loss it latched behind a
  submit it accepted or behind a pick; a closed table keeps its closed admission and records a loss its driver
  reports at a pick or ahead of its stop request apart from that admission. The table also records a loss
  where a submit's driver call unwinds, where its loss query behind an accepted submit, behind a pick or ahead
  of its stop request unwinds, where a pick or the read of its drained answer unwinds and where a Report's
  identity check unwinds; behind a pick that unwinds behind its pushes the table takes each completion the pick
  pushed, as behind a pick that returns, before the unwind goes on. A loss query or a pick that unwound goes on
  into the table's caller behind that record, and a table whose record holds a loss asks its driver for none at a
  later pick or stop request. The calls that hold the volume
  exclusively consume it: the start of each tick, each pick, each submit the driver accepted, a Report or a
  preempt the driver refused, the step that holds a bootstrap for a command past its bound, the confirming read's
  completion behind its authority sample, a checkpoint unit's read or written terminal, a joined write's written
  terminal, a refused flush of joined writes, a Report's
  terminal ahead of its renewal, a naming read's renewal, the start and the completion of replay, a format, the
  gate's medium admission, the driver's
  service, the volume's close, the verdict ahead of a decision to drop and the fallback's loss check ask the
  table with no pick and no room in the output
  needed. Behind a pick and behind a submit the driver accepted, the table answers from its admission and its
  record, into which that pick or that submit read the driver's report. At the start of a tick whose output has
  room for a pick it answers from its admission and its record as well, and the tick's pick reads the driver's
  report ahead of any terminal. At the start of a tick with no such room, and at every other of those calls, an
  open table answers from its admission, its record and the driver's report; a closed or stopped
  table answers from its admission and its record alone. The first loss read there stops a running attach,
  clears a stored answer and withdraws the readiness. A read that holds the volume shared, the owner's loss
  query among them, asks the table the same way
  and applies the withdrawal alone, which leaves a closed readiness closed. A fill's receive, ahead of each
  further segment it takes, and a fill's publication, inside its visibility bracket behind the authority's
  admission, read the loss as a shared read does: the receive takes no further byte and the publication
  refuses `Closed`. The owner's reply sites read the loss as a shared read does, behind an admission that passed
  and ahead of each send; a bound ownership reply makes that one read behind the second of its two admissions, and
  makes none where either denies, while an unbound HOLDER needs a serving token alone, asks no reply admission and
  is dropped where that read finds a loss. A capture's unit, encode and discard staging make such reads too. The store lane
  reads the driver's shared loss word once for a queued Publish that carries one, ahead of the call that publishes
  it, and a loss it reads there refuses the Publish with no store request; a Publish that carries no word reads
  nothing. Once the volume
  consumed a loss, the
  verdict, the fallback's loss check and a shared query answer from it and ask the table nothing, and the start
  of each later tick still asks the table. A tick, a close or a housekeeping call that unwinds, in a driver
  call or in its loss query, leaves the volume lost and its readiness withdrawn, or closed where the close had
  closed it, and so does a shared query, a reclaim's query behind a preempt the driver accepted, and a loss read between turns (the verdict's, the
  fallback's loss check, a naming read's renewal, a replay step's, a format's and a joined write's flush) that
  unwinds in the driver's loss query. A loss
  the driver has not
  latched is not observed where no such call unwinds, and a later report
  or command can meet a loss that the confirming read's pick did not. The attach writes nothing.
  On a shard of single reach, where both slots read invalid, the warm attach reads slot A on at the longer unit
  its header records, where it records one, over the bytes the cold attach reads. Slot B's nominal read returned
  that unit's second block, so the further pieces start at byte 8192, byte 4096 is read once, and a unit of
  8192 bytes takes no further piece. Where slot A so read is a whole root, one
  probe goes to slot B at that layout's offset and the gate decides the pair again; where the header records no
  longer unit, or slot A so read decodes invalid, the attach reads each slot B candidate of the cold attach's scan.
  A whole root of a longer unit ends the
  attach with the code the cold attach reads for it, with no write, and a failed
  read ends it `slot-unreadable` at the slot being read
  (`volume::warm::read_tests::a_sealed_warm_attach_under_a_label_reads_the_wider_roots_before_it_reads_two_invalid_slots_as_blank`).
  These reads are 4096-byte pieces, they decide ahead of the load, and none writes. They cover the bytes the cold
  attach's reads cover. The case
  `volume::warm::read_tests::a_sealed_warm_attach_under_a_label_reads_an_older_root_above_the_cap_where_the_cold_attach_reads_it`
  runs a whole and a torn root of 32,768 and of 262,144 bytes under each label; no warm case runs either of the
  two limits of the item above, which the warm attach meets in the cold attach's own code (`probe` in
  `storage/recovery/root.rs` and `stage` in `storage/volume/metadata.rs`).
  They stay inside the root area
  while slot A's header records a unit of at most 16,384 bytes. Above that, up to the 262,144 bytes the longer read
  admits, a piece can lie on the activation unit (bytes 32,768 to 36,864) and past it. Slot A's later pieces run to
  the end of the recorded unit `U`. Two paths follow. A wider slot A that verifies sends the next read straight to
  byte `U`, slot B's first piece, with no candidate scan. A wider slot A whose completed fold fails its crc32c
  enters the candidate scan, which considers bytes 8192, 12288 and 16384 in order, whatever `U` is, and then byte
  `U` where `U` is not among them, and stops at the first read or verdict that ends the attach. On either path a
  slot B probe whose first piece records another unit than its byte offset ends with that piece; its continuation
  to byte `2U` needs a header there that holds the magic and records `U`, and usable capacity for each piece, as
  the cold item above states. No root probe ends past byte 524,288; that end is exclusive, and it bounds no
  admitted checkpoint load. Where the attach reaches them, the piece at byte 32,768 lies on the activation unit
  and the piece at byte 36,864 lies past it; the piece at byte 32,768 is one of slot A's for a unit of 36,864
  bytes or more, slot B's first for a unit of 32,768 bytes, and one of slot B's later pieces for a unit of 20,480
  to 28,672 bytes. A shard of shared reach issues none of these reads.
  On `ebs` and on every area admitted as atomic the `Foreign` and `Unsupported` items above hold as written, and a
  warm attach reads each root slot once. On a shard of single reach, a warm attach over two invalid slots, over
  a nominal pair the label admits or, under a committed label, over a pair that reads as another device then reads the root area's other blocks as the label's check of the other root
  positions needs them
  ([the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one)).
- A warm load over a volume whose root pair shows no other format admits each checkpoint unit and suffix block by
  its own identity. On a volume of the earlier layout whose roots were damaged, the named slot's units fail those
  checks, and a checkpoint with a data unit ends `Unloadable(StaleWrite)` with no write, the labels a stale write
  on a slot of a volume this build formatted reads as well; the bring-up holds, and behind a committed clear of the cold
  fallback a bootstrap that an incarnation reaches over the cleared record is cold
  ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)). Where the shard record names a
  suffix longer than this build's delta region of `M - (9 + K*S)` blocks (`delta_blocks` in `failover/records.rs`),
  the replay lists the region's end unread (`records` in `storage/recovery/delta_replay.rs`). The stage takes the
  slot's own verdict first (`stage_warm` in `storage/volume/warm.rs`), and a slot whose verdict refuses ends the
  load with that refusal: `StaleWrite` for an inconsistency among its decoded units, or its guard's refusal, which
  reads `Unloadable(Unreadable)` in place of an `Entries` by the rule of the final set where a block of
  the suffix failed its read or its two reads returned other bytes. Where
  the verdict refuses nothing, the load ends `Unloadable(Unreadable)` ahead of both stale-write checks of the stage,
  with a data unit or without: the entry reads `unloadable` with `unreadable`, the bring-up holds, and step 3 sends
  the entry to [step K1](#step-k1-read-the-hold-and-escalate), which reads the suffix's length against the region
  and tells this refusal from a read the device failed. The load records the cause `Saved` for the suffix past its
  region, so where every unit and block inside the region was read the cold fallback covers it where the other
  conditions of its section stand, and behind the committed clear a bootstrap that an incarnation reaches over the
  cleared record is cold ([the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load)); a failed
  read of a unit or block is no verification refusal and stays held. This build records no suffix past its own region
  (`reserve_suffix` in `storage/checkpoint.rs`), so such a record is another build's: the layout before the root
  area started its slots at unit 1, and its region held `ROOT_UNITS` (8) more blocks. A named checkpoint of one
  unit, which an empty capture writes, loses no entry to a unit that was read in full and failed its header or
  chunk check. What the load then does follows its suffix, in the stage's order (`stage_warm` in
  `storage/volume/warm.rs`): a suffix block that went unread, or a suffix longer than the region, refuses
  `Unloadable(Unreadable)`; a suffix block of the other encoding that the start reads at or above a certified end refuses
  `Unloadable(OtherEncoding)`; a missing block below a certified end, or other damaged suffix history, refuses
  `Unloadable(StaleWrite)`; an entry the suffix withheld refuses `Unloadable(Unrestorable)`; the bring-up holds
  in each. Where the suffix refuses nothing the stage's later checks can still end the load short of `Live`:
  `Unloadable(Memory)` where the engine budget cannot hold its bytes, `Unloadable(Unrestorable)` where the
  recovery clock's verdict refuses and the suffix holds a present pair, and in the restore of the suffix's
  entries `Unloadable(Units)` where the restored entries hold more units than the payload less the pool's
  reserve, `Unloadable(Limits)` where a destination is routed more entries than it holds, `Collided` where two
  restored keys share a fingerprint, `Unloadable(Overlap)` for overlapping restored extents, `Unloadable(Slot)`
  for an exhausted insertion clock or a slot the pool cannot take, or `MetadataFailed` where the helper pool
  does not start or the restore refuses a session (`stage_warm` and the restore behind it in
  `storage/volume/warm.rs`); the hold follows each of them. The entry follows the refusal of an `Unloadable`
  ending alone. `Collided` and `MetadataFailed` name no refusal, and a bring-up held on either hands over another
  entry. Where the load's stage recorded its account, the final status's entry reads `entries.metadata` `collided`
  or `metadata-failed`, no `entries.load_refusal`, no `entries.load_cause`, `entries.served` 0 and the account
  `entries.retention`, at the tenure the bring-up's own sequence acquired, by a restart's acknowledged bump or a
  standby's acknowledged takeover write (`refused_load` in `net/owner.rs`,
  `held_load_status` in `host/recover.rs`, `VolumeEntry::held_unrefused_load` in `failover/report.rs`). A
  `MetadataFailed` end ahead of that account hands over no final status. Four readers take the entry as it
  stands. The row `retention-damage` fires on it where the account names a first damage, and
  `load-refused` and `load-refused-clock` fire on no such entry, which holds no refusal and no cause. The status
  builder classes a held phase `Blocked` (`entry_class` in `failover/report/status/build.rs`), so under a source
  of host reports the shard's class reads `Blocked` where a hold that hands over no entry reads `Silent`; the
  reconciler of this tree reads no host report, and step 1's
  reading of the shard's row stands. A debt of the volume counts the entry as its host's listing of the volume
  (`Debt::counted` in `failover/zone_loop/plan.rs`). The deploy gate's inventory of the shards its view omits
  counts it as an entry that may hold a role, as it counts an unloadable hold's final entry (`omitted`). Every
  other reader reads the entry as it reads no entry of
  the held process. The host agent latches the final status and keeps the status row it held for the volume, so
  the host's health bit reads the process by the statuses the agent kept ahead of the final one: where the
  shard's record in the last sync names this host owner, this volume active and a standby on another host, the
  bit reads the role by the three states of [the health bit of a host](#the-health-bit-of-a-host): held, where
  the role's kept status has phase `held` or is non-serving with the exit label `held` (as
  when the agent keeps the next incarnation's first `starting` status after the hold); silent, by the silence
  clock of the kept status; or unreported, where the role has no kept status (HOST-HEALTH in `host/agent.rs`). While the latch stands, the entry is the
  volume's one entry in each report, but for one that [leaves it out](README.md#an-entry-that-a-report-leaves-out). The planner reads the entry as no
  device hold, so the shard's row and the deploy gate's
  view name no `DeviceFailureHold` for it, and beside another attached or fence-marked deposed host's device
  hold it leaves the owner
  unresolved, as an absent entry does (`device_hold` and DEVICE-HOLD-GUARD in `failover/zone_loop/plan.rs`). The
  rollout grade reads it as a report with no entry of the shard: inconclusive, with no load damage, no takeover
  and no lineage recovery of a transfer's target read from it (`graded`). Whether the health bit should read false from the
  hand-over's turn, whether a rollout should grade load damage on such an entry, and whether a rollout should
  halt on such a hold each wait for a ruling of their own. Where none of them refuses, the load
  opens with the entries the suffix supplies, an empty cache where it supplies none, the owner reaches `Live`
  and its
  entry reads `serving`, so no hold arises for that volume and step M2's list does not show it. Where that unit
  went unread the load refuses `Unloadable(Unreadable)`, and where it passes its checks and contradicts the named
  unit count or its own counts the load refuses `Unloadable(StaleWrite)`; the bring-up holds in both. At a 16384-byte
  unit a volume of the earlier layout whose
  checkpoint units overwrote root A past its first 4096 bytes reads `Unsupported`, not `foreign-format`, since that
  overwrite broke the root's crc: a cold attach holds and step M1 diagnoses it, and a warm attach goes on to the
  load this item describes.
- A held bring-up ends the process, and each next incarnation runs the same-host restart, which bumps `E` once and
  holds again at the same read, until, over a record that names a checkpoint, the record counts five attempts past
  its manifest and the held start parks
  ([a warm load that holds at every start](#a-warm-load-that-holds-at-every-start)); a standby takes the shard over once per nomination while the host's health bit
  reads false ([a held owner on a live host](#a-held-owner-on-a-live-host)) and holds the same way. At
  `E = ATTEMPTS_MAX` (`failover/records.rs`, 2^31 - 2) the restart refuses `Check::Exhausted` before its bump, and
  that refusal requests a flip (`fn disposition` in `failover/restart.rs`).
- A device whose persistence unit is above `MAX_ROOT_UNIT` (16384 bytes) refuses earlier, since its two root
  blocks do not fit the root area: the attach refuses `AreaRefusal::RootArea { unit }` before any device command
  (`storage/recovery/persisted.rs`), and the bring-up ends `Exit::Fault` with the text
  `volume attach: Metadata(RootArea { unit: <bytes> })` (`start_up` in `host/serve.rs`), whose exit label in
  `entries.ended` is `fault`. `Area::new` checks the prefix against the unit first, so where the prefix is not a
  whole number of at least two blocks of that unit the text reads
  `volume attach: Metadata(Layout { refusal: <reason>, unit: <bytes> })` with the same unit. A device whose S2
  verdict reads `Sealed` over a unit of 4096 bytes or more refuses `AreaRefusal::SealedUnit { unit }` ahead of
  both, with the text `volume attach: Metadata(SealedUnit { unit: <bytes> })`; the SPDK driver gives `Sealed`
  only for a unit below 4096 bytes on `nvme` and `hdd`, so this text marks attach facts that disagree with the
  device's Identify data. The unit is the one
  `PersistenceProfile::derive` takes from the device's identify data (`storage/device/profile.rs`), so every
  incarnation and every standby that attaches the same volume refuses again.
- A volume record whose prefix `M` is below this build's floor of `9 + K*S` units refuses before any attach. The
  restart's step 1 refuses `Check::Volume` on it (`Layout::check_floor` in `failover/records.rs`, which `recorded`
  in `failover/poll.rs` runs for that step), and the check requests the flip (`fn disposition` in
  `failover/restart.rs`): the restart selects `Exit::Retire` and supplies no report entry for its request. For this
  volume and incarnation, a captured `Exit::Retire` or a captured parked status labelled `retire` opens
  [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request). A takeover that refuses this layout at its step
  1 stops before its compare-and-swap with no flip request (`takeover::Next::Stop` in `failover/takeover.rs`). The
  wait records the `takeover` attempt it started as `refused`, with check `volume` and `next = stop`. The standby
  status of the wait's next role read carries that attempt where that read publishes one
  ([What the code does](#what-the-code-does)). The layout before the root area started its slots at unit 1, so a record of that
  layout can hold a prefix of `1 + K*S` units.
- The report carries the label and neither the slot nor the version. An entry that reads `entries.phase` held
  classes the shard `blocked`, which `shard-blocked` counts (`entry_class` in `report/status/build.rs`).
  `metadata-unsupported` reads `entries.metadata` `unsupported` in phase `recovering` or `withdrawn`, and no alarm
  row reads `foreign-format`, `format-mismatch` or `slot-unreadable`. On this tree the serving duties
  publish an owner's entry only once a bring-up reaches `Live` (`host/duties.rs`, `mod status`), and ahead of
  that the host code builds a final status with an entry for seven ends alone (`host/recover.rs`): a restart
  held at a named check (`held_status`; a restart held behind a bump that the store client returned as refused, other
  than as unsent, hands over no entry), a bring-up held on a refused warm load or one ending `collided` or
  `metadata-failed` in
  the held-load form of [RB-hold-device step D1](RB-hold-device.md#step-d1-read-the-hold) (`held_load_status`),
  a fresh
  first acquisition that refused with no retirement request and reruns (`fresh_rerun_status`), a bring-up that
  ended on a setup fault (`setup_fault_status`), a bring-up that held over a root of an unsupported version
  (`unsupported_status`), a bring-up whose first format the volume's guard held back (`held_back_status`) and a
  bring-up that held with its authority withdrawn on a suspension (`suspended_status`). Some parks publish a parked status with an entry as well. Among them are a fresh
  first acquisition that parked on a retirement request, whose entry names no tenure, and a bring-up that parked on
  one short of `Live`, whose entry names the bring-up's own tenure. ONE-EXIT in `host/incarnation.rs` states the
  parks on a refusal's status, the park of a restart refused for want of a holder among them, whose entry carries
  that refusal and names no tenure ([its section](#a-restart-that-finds-nobody-holding)). So for a bring-up
  that held or faulted at another end the supervisor, which stands in a lab build alone and ships on no tree ([production reach](README.md#production-reach-on-this-tree)), sets which exit label the next incarnation's
  first status carries; it sets no entry for an end that hands over no final status. The
  parked statuses with an entry are six, which the park behind the end offers as it begins and again ahead of
  each status period: the two of a retirement request (`fresh_request_status` and `short_request_status`), and
  four of a refusal, those of a shared-reach restart refused on a shard record that no host can complete on
  (`uncompletable_status`), of a restart refused for want of a holder (`unheld_status`) and of a bring-up whose
  authority stands over a device whose metadata reads `other-device` or `blank-device` (`device_status`), each
  built in `host/recover.rs`, and that of a single-reach sequence that refused (`single_refused_status` in
  `host/incarnation.rs`). An
  owner with no entry reads silent: step 2's deviation.

While the remedy is open, the operator does not:

- format, detach or delete the volume by hand: the remedy is the retirement of step M3;
- force a takeover or move the shard onto another volume that an earlier build formatted: its bootstrap refuses
  that volume, cold or warm, the same way;
- write, zero or copy a root block or any other byte of the volume's metadata prefix with any tool: no procedure
  gives such an act, and the probe's version check is what keeps the host from formatting the volume;
- roll the zone back by any step other than those of [RB-rollback](RB-rollback.md). Its step 1 compares the
  `recovery block` family, which differs in both directions between a build of root version `0x8003` and this one,
  so a rollback to such a build ends at that step (the rule "Honor a format refusal" of
  [the rules every runbook follows](README.md#rules-every-runbook-follows)). This build's format set declares reads and writes of the root versions `0x8004` and `0x8005` in every build (the read and write ranges of
  `Family::RecoveryBlock` in `failover/rollout/formats.rs`): its sealed encoder writes `0x8005` on an area admitted
  as sealed blocks, and outside the crate's test build and its `measure` build no host sequence's attach of an `nvme` or `hdd` device reaches a root read.
  A mapped single-reach kind that no serving sequence of this build takes refuses where the build of the single-reach fencer reaches its check of that kind (`SingleReachCheck::Unsupplied`), the driver's single-reach attaches that reach their check of the mapped kind refuse it there as `AdmissionError::Binding`, ahead of the device lock, every other attach of the driver under an authority that applies the serving rule refuses it as `AdmissionError::Unattached`, ahead of its connect, and an attach under no authority that reaches the device acceptance record with a kind the table does not accept ends there with `SpdkAttachError::Unsupplied`, ahead of the allocation of the I/O queue pair. So no
  host sequence of this build reaches that encoder, or the decoder of
  sealed roots its read range declares. `kestrike-soak`, which is no host sequence, reaches a root read on an instance's NVMe disk and on an `st1` volume in every build, and that encoder on a device whose atomic unit lies below 4,096 bytes. [RB-rollback](RB-rollback.md) states what its step 1 compares for this
  family and where it ends a rollback (What the code does, and steps 1 and 2). For the `recovery block` family
  alone, the comparison passes a rollback to this build from a build that reads `0x8004` to `0x8005` and writes
  within that range, and refuses one from a build that declares writes of `0x8005` to a build whose declared read
  range leaves `0x8005` out; and step 1 ends a rollback, with the current artifact in place, to an earlier
  artifact whose declared read range leaves `0x8005` out once a possible writer of `0x8005`, as
  [RB-rollback](RB-rollback.md#a-possible-writer-of-the-sealed-root) defines one, has
  attached a device of the zone. A rollback that passes to this build restarts no host that owns a shard of
  `Instance` or `Attached` reach among the shards the gate's observation holds ([RB-wave](RB-wave.md) step 1's deviation; [RB-rollback](RB-rollback.md#what-the-code-does) states the rest, a shard the directory omits among it): that host keeps running the other
  build with its `nvme` or `hdd` device attached, and a host that comes to run this build with such a device
  refuses it as above, retained and unwritten by this build, until a build that serves its kind runs. A volume
  that a newer build formatted ends this build's bootstrap `ForeignFormat` as an earlier build's does, and the
  zone loop reads a retirement request in that entry only on a shard of `Shared` reach whose tenure stands
  (`requests_retirement` in `failover/zone_loop/plan.rs`). The report carries the label and neither the slot nor
  the version: step M1 reads them, and step M3 gives a newer build's root no exit while a rollback is open.

### Step M1: Recognise the refusal

- **Effect:** READ-ONLY
- **Precondition:** step 3 sent the owner entry here: no `entries.recovery.check`, with `entries.metadata`
  `foreign-format`, `unsupported`, `format-mismatch` or `slot-unreadable`, `entries.metadata` `unloadable` beside
  `entries.load_refusal` `stale-write`, or `entries.ended` `fault`; or the shard's row reads `RetirementRequested`
  with an owner entry of `foreign-format`.
- **Target proof:** the owner host and active volume the shard record names (step 2), and that host's entry for
  the shard and the volume.
- **Action:** read the entry's `entries.metadata`, `entries.load_refusal`, `entries.readiness`, `entries.phase`,
  `entries.ended`, `entries.tenure`, `entries.serving`, `entries.withdrawal`, `entries.flip` and
  `entries.recovery.kind`, `.outcome` and `.attempts`
  ([reading a host report](README.md#reading-a-host-report)), and the shard's row in `status.json` (`state`,
  `blocker`; [reading the reconciler status](README.md#reading-the-reconciler-status)). Then read the refusal's
  details, which the report does not carry: the root version and slot of `ForeignFormat` or `Unsupported`, the text
  of the incarnation's `Exit::Fault`, and the device's persistence unit. The command that shows an incarnation's
  metadata outcome and exit text reads `TBD - BLOCKS EXECUTION`: no production binary prints them. The slot lines of
  the soak's acceptance mode print a mapped device's persistence readings, and a run of it beside a held owner is
  `TBD - BLOCKS EXECUTION` ([RB-hold-device](RB-hold-device.md#a-recorded-acceptance-output)). `ForeignFormat` names one slot, the first that
  holds a whole root of another version, slot A first, and that slot's version alone (`foreign` in
  `storage/recovery/root.rs`): where it names slot B, slot A holds no such root, and where it names slot A,
  slot B's root version is a second reading, which no outcome carries: the scan of
  [RB-route-device step G3](RB-route-device.md) prints it on its `roots:` line, over an image of the volume made
  behind the refusal and handed over as that step's Precondition names it. With no image it is unread. The slot an
  outcome names is a position the refusing attach read. On an
  area admitted as atomic under shared reach those are the two nominal slots of the area's layout, at its
  unit. A sealed cold attach also reads the slot B position of each longer layout, and the label's check of a
  single-reach attach reads the positions of other layouts, so an outcome of those can name such a position.
  A root at a position the attach did not read is a further reading, which no outcome carries (step M3). For an entry that reads `unsupported`, or
  `unloadable` with `stale-write`, and for a `foreign-format` entry whose root version is unread, read also which
  build last served the volume: the `build.digest` of the last host report in which an entry read `serving` for
  it, the last observed serving tenure, and the root version that build writes on this volume's area beside the one this build writes there. A build
  writes the root version that its encoder gives an area as its attach admitted it, inside the `recovery block`
  write range its format set declares (`Family::RecoveryBlock` in
  `failover/rollout/formats.rs`, the set [RB-rollback](RB-rollback.md) step 1 compares): on an area admitted as
  atomic, `0x8004` for a range of `0x8004` alone and for a range of `0x8004` to `0x8005`,
  and `0x8003` for an earlier build's range; on an area admitted as sealed blocks, `0x8005` from a build that
  holds the sealed root's encoder and `0x8004` from a build of an earlier revision, which admitted such an area
  and wrote its atomic root there. Two declared write
  ranges that differ therefore show no other root on the volume. The version comes from the writing build's
  encoder and from the admission of that build's attach. The kind `ebs` establishes the admission, since an
  attach admits an `ebs` area as atomic alone, at every unit,
  and it establishes no encoder: where the encoder of the build that wrote the volume, or for another kind the
  admission of its attach, is not established, the version
  is unread. On an `nvme` or `hdd` device the version follows
  the block-write verdict of each attach, which the report does not carry, and a test build or a `measure` build
  can seal a root above the range it declares; where the version a build wrote on the volume cannot be
  established, it is unread. That digest is of the process that sealed the report, the host agent's, and an owner process of the host can run another build: where this runbook or the recovery guide names the `build.digest` of a build that served or refused a volume, it names that report's digest. Record two digests apart, each by its name: the report's `build.digest`, and the digest of the owner's executable where evidence binds that owner's incarnation to it. The report's digest is the last serving build's only behind a recorded check that the two are equal; where they differ, the report's digest is the sealing process's. A build's own program prints its format set by its word `format-set`, under the SHA-256 of the file the kernel started, which is the program's executable where it is started by its path, to a user who may read and execute that file
  ([RB-activation](RB-activation.md) step 11 names each program's word with its start), the row `family=RecoveryBlock` among its lines with each bound in decimal, `0x8003` as 32771, `0x8004` as 32772 and `0x8005` as 32773; the owner's program answers the word in a lab build
  alone (`kestrike-owner format-set`). A build earlier than the word answers it with `unknown argument format-set` at exit 2 ([RB-activation](RB-activation.md) step 11): the read of such a build's declared set, and the access to a build's `kestrike-inspect` file, read `TBD - BLOCKS EXECUTION`. The last observed serving tenure is the last tenure that served only where no later tenure served the volume ahead of the refusal. The reports do not show that: the agent seals one report a report period from the last status it holds of each volume, so a `serving` status that a later one replaced within the period reaches no report, and the whole archive of sealed reports can lack a tenure that served. The read of that evidence, which binds the entry's volume and tenure to the executable of the owner that served it, the incarnation's launch record, and, outside a lab build, the read of a serving build's format set, which binds that executable to a build whose
  program printed a set, and the read that shows that no later tenure served the volume ahead of the refusal, read `TBD - BLOCKS EXECUTION`: until all three can be read the last serving build's version is unread. The first two of those reads, made for the refusing entry, are needed for the root version that the refusing owner's own build writes on that area, and they are blocked for the same reason, since that entry's report names the digest of the process that sealed it: until they exist that version is unread as well.
  A set's row counts for the last serving owner only where that evidence binds the owner's incarnation to an executable digest and the set, of a run that ended 0, states the same digest in its `executable-sha256` line, with the capture's name and bytes shown unchanged from that run through the read of that line, the read of the row and the copy of the capture in the evidence, as [RB-activation](RB-activation.md) step 11 holds a capture; a run that printed no set, a set that states another digest, or a capture not shown unchanged so, counts for none, and the version is then unread. The row states the range of versions a build may write and not the version a volume holds, so the row alone settles no version where its range holds more than one; where this step's rule on the encoder and the attach's admission settles it, that rule stands. In each other such case, on a lab host too, record the version as unread: an `unsupported` or `unloadable` entry then has the unknown cause of the Deviation's sentence on a last serving build or a format set that cannot be read.
  For an entry that reads
  `unloadable` with `stale-write`, read also `entries.load_cause` and, where the entry carries it,
  `entries.retention` (`first_damage`, `failed_units`, `unread_units`, `suffix_damage`) from the same entry, and
  record each as read or unread. Two digests that differ show that processes of different bytes sealed the two reports. That alone shows no deploy and no change of the owner's recovery block version: the two reports can come from two hosts on two builds, and every rebuild changes
  the digest, also one that keeps the root version.
- **Expected invariant:** one of six readings. A volume of another format: `entries.metadata` `foreign-format`
  and `entries.recovery.outcome` `completed`, with no readiness on the parked entry of the request, whose
  `entries.readiness` reads null; where `entries.serving` reads a state
  other than `withdrawn` or `closed`, on a shard of shared reach `entries.ended` reads `retire` once the
  incarnation's end is published and the shard row reads `RetirementRequested`, and on a shard of single reach
  no bring-up publishes that entry: its end as a fault shows in the shard row, which reads no `RetirementRequested`, and in the ended
  process's exit text where it was read, and no entry reads `entries.ended` `fault` for that end; the version, where it can be read, is `0x8003` for a volume an earlier build
  formatted. A damaged root, or an intact root of another version beside a valid root of this one:
  `entries.metadata` `unsupported`, `entries.readiness` `withheld` and `entries.flip`
  false, and `entries.ended` `held`; the deviation tells the two apart on a sealed area alone, where a damaged
  version field reads as an invalid root, and on an area admitted as atomic the label does not tell them apart.
  A slot that records another layout, or roots of two format IDs, with no root of another version that ends the
  pair first: `entries.metadata` `format-mismatch`, `entries.readiness` `withheld`
  and `entries.flip` false, and `entries.ended` `held`. Behind a slot A whose longer root verified on a sealed
  area, the block at byte `U` is the pair's second probe, and a whole root of another version there ends
  `foreign-format`, which takes precedence over the mismatch of slot A's recorded layout. An unread root slot:
  `entries.metadata` `slot-unreadable`, `entries.readiness` `withheld` and `entries.flip` false, and
  `entries.ended` `held`. A warm load over a volume an earlier build formatted whose roots show no format:
  `entries.metadata` `unloadable`, `entries.load_refusal` `stale-write`, on a volume last served by a build that
  writes another root version on the volume's area than this build. A refused root area: `entries.ended` `fault` with no
  `entries.metadata`, and an exit text that names `RootArea`, or `Layout`, with a unit above 16384 bytes.
- **Timeout:** none.
- **Deviation:** `entries.metadata` reads another label and `entries.ended` does not read `fault`: return to
  step 3. The owner passes
  [the serving check](README.md#the-serving-check): the refusal came from an earlier attach; record it and stop. A `foreign-format` entry whose
  `entries.serving` reads `withdrawn` or `closed` and whose `entries.flip` reads false: its authority withdrew, or
  closed, by the turn that read the refusal, so the bring-up held (`entries.ended` `held`) and raised no request,
  and the shard row reads no `RetirementRequested` for it. Do not take step M3 on it. Read the next incarnation's
  entry and route it through step 3 by its own labels, and where none comes within `{restart_wait}`, escalate to
  `{escalation_owner}` with this entry and with the words that no later entry was read: on a shard of shared reach the
  tenure that next attaches the
  volume raises the request once its authority stands at the refusal, and on a shard of single reach that tenure
  ends as a fault with no request. Where no next incarnation follows within `{recovery_wait}`, over a record that
  names a checkpoint and counts five attempts or more past its manifest, the owner may stand parked
  ([a warm load that holds at every start](#a-warm-load-that-holds-at-every-start)): escalate to
  `{escalation_owner}` with the one entry and the record, and make no stop. On a shard whose record states single reach (`Reach::Instance` or
  `Reach::Attached`) no bring-up publishes a `foreign-format` entry whose `entries.serving` reads a state other
  than `withdrawn` or `closed`: the owner builds that entry for the retirement request of a tenure of shared reach
  alone (`short_request_status` in `host/recover.rs`). A single-reach tenure whose authority stood at the refusal
  ended as the section states for single reach, as a fault whose exit text reads
  `serve: a single-reach tenure found a foreign format and requests no flip`, and no entry reads `entries.ended`
  `fault` for that end, since the owner hands over no final status for it: that end shows in the shard row, which
  reads no `RetirementRequested`, and in that exit text where it was read. It raised no request, the process
  ended, and the volume, its generation and its records are kept. Steps M2 and M3 do not serve it, and no step
  retires or formats the volume: escalate to `{escalation_owner}` with the shard row, and with that exit text where it was read, and stop.
  Where `entries.flip` reads true, the withdrawal requested the flip,
  and [RB-retirement](RB-retirement.md) step 2 reads its cause from `entries.withdrawal`. A withdrawal submits no
  further root probe: where it lands before slot B's probe is submitted, the entry reads `entries.metadata`
  `bootstrapping` beside `entries.serving` `withdrawn` and is no entry of this step. A `foreign-format` entry whose version reads
  `0x8005` (`SECTORED`): the root carries this build's sealed encoding version. On an area admitted as atomic it
  is the sealed root that this build writes on a device admitted as sealed blocks, read where the atomic layout
  reads that slot. On a sealed area a cold attach reads the same label where slot A's header claims `0x8005`
  under a longer recorded unit and the crc matches over that length (`Fold::begin` in
  `storage/recovery/block.rs`); this build's sealed writer records the unit 4096 alone. The refusing attach wrote nothing,
  and an attach that admits the device as sealed reads the roots again, so step M3 and
  [RB-retirement](RB-retirement.md) exit B do not serve this entry, with a rollback open or without. The entry is
  no reading of "a volume of another format" and takes neither step M2 nor step M3: hold it here, with the
  request standing and the volume retained, and escalate to `{escalation_owner}`. The same hold takes an entry
  whose outcome names slot A while slot B's root reads `0x8005` or is unread, whatever version slot A holds
  (step M3's precondition). The version names the encoding and
  shows no newer build by itself.
  A `foreign-format` entry
  whose version in either slot, where it can be read, is above this build's `VERSION` and is not `0x8005`: the
  volume holds a newer build's root, also where the outcome names slot A with an earlier build's version and the
  newer build's root stands in slot B; do not take
  step M3 while a rollback is open, and escalate to `{escalation_owner}`. The rule for a `foreign-format`
  request, over both root slots, stands here in full: the five steps that decide keep their sentence of refusal,
  and every routing text links this step. A slot reads one of five ways: no
  whole root of another version; an earlier build's version, below this build's `VERSION`; a newer build's,
  above it and not `0x8005`; `0x8005`; or unread. Where either slot reads `0x8005` or is unread, the request is
  held with a rollback open or without. Where either slot reads a newer build's version, the request is held
  while a rollback is open. Every other pair is served through steps M2 and M3. A held request stands with the
  volume retained and takes no step M3 and no [RB-retirement](RB-retirement.md) exit B, also where the loop reads
  its active volume lost. A `foreign-format` entry whose version
  cannot be read: the entry does not tell an earlier build's volume from a newer build's, nor from a root of this
  build's sealed encoding on a device whose attach now admits it as atomic. Step M3 does not serve it, with a
  rollback open or without: the report carries no root version, and the command that shows an incarnation's
  metadata outcome reads `TBD - BLOCKS EXECUTION`. Hold it with the request standing and the volume retained, and
  escalate to `{escalation_owner}` with the `build.digest` of both builds. A `slot-unreadable`
  entry: read the next incarnation's entry, whose attach probes both slots again, and route it through step 3 by its
  own labels. Where none comes within `{restart_wait}`, escalate to `{escalation_owner}` with the entry in hand and with
  the words that no later entry was read. Where it reads `slot-unreadable` again, a read of the root area keeps failing
  or a block of it
  keeps returning other bytes than the read before it
  ([the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one)), or on a shard whose record
  states single reach a root slot is damaged under a committed label; the entry does not tell the three apart.
  Retain both root slots and the record, since the damaged slot can be the label's own root. Escalate to
  `{escalation_owner}` with the entries of both incarnations and say that the slot and the device's error are
  unread, since the report carries neither and the command that shows an incarnation's metadata outcome reads
  `TBD - BLOCKS EXECUTION`. Where no next incarnation follows, the owner may stand parked on the terms this step
  states for a withdrawn `foreign-format` entry: escalate the same way, with the one entry. Step M3 does not serve a `slot-unreadable` entry: it shows no other format. A
  `format-mismatch` entry: what the label shows depends on the area. On an area admitted as atomic it shows a slot
  whose magic and version match and whose recorded block length or prefix differs from the layout this attach
  derived, or two slots that hold roots of two format IDs; the recorded layout is compared ahead of the crc
  (`open` in `storage/recovery/block.rs`), so the label there does not tell a whole root of another layout from a
  root whose layout field is damaged. On a sealed area the recorded layout counts only in a block whose crc
  checks, so the label shows a root of this encoding version under another recorded layout whose crc matched over
  the bytes the cold attach read, in a slot or at a longer layout's slot B position, or roots of two format IDs.
  A root write of an earlier format that lands behind the next format leaves two format IDs on the volume it was
  written to. On a shard of shared reach a cold attach resets over that pair: where both nominal slots hold
  valid roots of two format IDs, both generations carry the shard record's generation `g` in their upper half and
  stand below the attach's session, and one generation is strictly higher, the attach reads the lower root as the
  stale slot and resets under the other root's ID, the lower root's slot first (STALE-LOWER-ROOT, `under` in
  `storage/recovery/root.rs`). It reads no `format-mismatch`, holds no bring-up and asks for no operator.
  A warm attach compares no IDs and goes on to its load, and a warm load refused over that pair takes
  [the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) as it does over one format ID.
  The holds that remain on shared reach read `format-mismatch`: two roots of two format IDs at one generation,
  whatever their root sequences, a root whose generation carries another `g` than the record's, and a root at or
  above the attach's session. An unreadable slot and a root of another version keep their own labels; a root of
  another layout reads `format-mismatch` as well. Where both roots carry the record's `g` and their generations
  differ, the hold over a root at or above the attach's session can end with no act: each later start of that
  generation takes a higher session, and a cold attach whose session stands above both roots resets over the
  pair. Escalate that hold all the same: such a root carries a session that the shard record has not passed, as
  a record whose `E` went back shows. A warm load refused over two roots of two format IDs at one generation
  reads `unloadable` and no `format-mismatch`: the cold fallback holds for the root and the checkpoint stays
  named, as [the cold fallback](#the-cold-fallback-behind-an-unloadable-warm-load) and
  [a warm plan that the engine budget cannot hold](#a-warm-plan-that-the-engine-budget-cannot-hold) state.
  Under each of those holds the bring-up held and raised no request, the attach wrote nothing, and no rerun
  changes a stored layout. Step M3 does not serve it and no step formats the volume: escalate to
  `{escalation_owner}` with the entry, the device's persistence unit where read, and the `build.digest` of the
  build that last served the volume. An entry
  that reads `unsupported` on a sealed area, a device of kind `nvme` or `hdd` whose persistence unit is below 4096
  bytes: a root whose version field is damaged and whose crc fails reads as an invalid root there, so the label
  shows a block whose magic matches, whose version differs and whose crc matched over the bytes the attach read:
  a root of another version beside a valid root of this one, in a slot or at a longer layout's slot B position,
  or a block of another version whose role byte differs. The label shows neither which build wrote that block
  nor its slot or version, which the report does not carry; it shows that the cause is no failed crc.
  The attach refused with no write. Step M3 does not serve it, since the
  bring-up raised no request; escalate to `{escalation_owner}` with the entry and both builds' `build.digest`.
  Where the unit is unread, an `unsupported` entry does not tell that root from a damaged field: record that and
  escalate with both readings. An entry that reads `unsupported` on an area admitted as atomic, or `unloadable` with
  `stale-write` on a volume last served by a build that writes this build's root version on the volume's area, a reading that the Action's three reads establish: the cause is
  damage to this build's own format, on an `nvme` or `hdd` device a block-write verdict that changed between
  attaches (the sealed items of the section), or for `unsupported` an intact root of another version beside a valid
  root of this one (the `Unsupported` item above), which the report does not tell from a damaged version field;
  `unloadable` names a slot, which the recovery guide's row `load-refused` covers. For a `stale-write` entry one
  further cause is no damage: the refusing build's declared row for the checkpoint unit reads through a version
  below the one that the build that last served the volume writes, as an earlier artifact's does: through
  version 1 behind a build that declares writes of version 2, or through version 2 behind one that declares
  writes of version 3.
  Such a build refuses every slot that states a part its row leaves out, the pair or the hand, a whole one among them, so its entry says nothing of
  the device either way, and an `unloadable` entry shows that the record still names the checkpoint:
  [RB-rollback](RB-rollback.md#what-the-code-does) states the floor and what a start below it leaves. Compare
  the two builds' declared rows for the checkpoint unit (`kestrike-inspect format-set`), under the marks
  above, before reading the entry
  as damage. The floor behind a writer of version 3 is a build whose row reads versions 0 to 3, and the first
  such build declares writes of version 2. A build of this revision declares writes of version 3, so an entry of this cause behind it is of a build whose row reads through version 2. A `stale-write` entry whose
  `entries.retention` reads `first_damage` null and `failed_units` 0 and counts `suffix_damage` above 0 can come
  from a suffix insert, or the new entry of a REPLACE, of the incarnation 0 or of an expiry pair that is neither
  absent nor well-formed: the load refuses it with the cause `saved` where that insert is the first failed record
  of its block and that block holds its suffix's first hole, and its block passes its identity and
  checksum checks, so a read of the device shows no damaged block behind it.
  One further cause of a `stale-write` entry is a write that landed late on a volume whose tenures write a unit again: a journal block of a displaced owner, or of an earlier turn of the same tenure's region, that lands over a unit which a later block has taken, as where the taker's head has passed that unit, or an earlier publication's unit in the named slot. The reader holds each block to its session and LSN and each checkpoint unit to its own publication, so the older bytes read as damage and none of them is served: the account counts `suffix_damage` 1 with `suffix_dropped` the inserts behind the hole, or `failed_units` with its `first_damage`, and an earlier publication's unit 0 alone costs no entry and holds no start. No report field tells such a write from other damage, and a read of the device shows a whole block of another LSN or session there. The act is this section's: behind a committed clear of the cold fallback a bootstrap that an incarnation reaches over the cleared record is cold, and a refusal that the fallback does not clear is escalated with the readings below. One such write reads otherwise: a journal block that lands so at or above the certified end, as its suffix's first hole, with no block behind it in its suffix that passes its identity and crc checks and that the replay takes for a later command's, by the command start that the block names, or by its own LSN where its content does not decode, is the suffix's unflushed tail and no damage (NO-SKIP in `storage/recovery/delta_replay.rs`). That tail by itself refuses no load: `suffix_damage` counts nothing for it, and no `stale-write` entry shows it. The load goes on without that suffix's records from that block on where its second reads agree and no other check refuses it.
  Read the device's persistence
  unit where it can be read, and escalate to `{escalation_owner}` with the label, both readings and, for a
  `stale-write` entry, `entries.load_cause` and the `entries.retention` account as read or unread. Where the last
  serving build or its format set cannot be read, an `unsupported` or `unloadable` entry has an unknown cause:
  record that and escalate with the same readings. An `entries.ended` `fault` beside any `entries.metadata` label:
  this procedure does not cover it; escalate to `{escalation_owner}` with the text, and do not return to step 3, whose
  `fault` row matches the entry again. The pair shows no setup fault: the report takes an entry's metadata label and
  its process's exit label from two fields of the owner's status (`seal` in `host/agent.rs`), and a status carries
  the label of the exit that ended its process's last incarnation (`publish` in `host/duties_status.rs`), so a
  successor's entry reads its predecessor's `fault` beside its own label, `open` on an owner that serves.
  An `entries.ended` `fault` with no `entries.metadata` label whose exit text names no `RootArea` or `Layout`
  with a unit above 16384 bytes: another setup fault, which this
  procedure does not cover; escalate to `{escalation_owner}` with the text, and do not return to step 3 either.
  Where the exit text cannot be read, an `entries.ended` `fault` with no
  `entries.metadata` label has an unknown cause: record that, escalate to `{escalation_owner}`, and do not return
  to step 3 either. The text `volume attach: RecoveryLimits { unit: <bytes> }` names the host's recovery
  limits and no refused root area: its `unit` is the length a limit was compared against, the metadata block, at
  most 16384 bytes, a warm source's slot read, a power of two up to 262144 bytes, or one 4096-byte unit
  (`AttachError::RecoveryLimits` in `storage/volume/config.rs`, `read_len` in `storage/volume/warm.rs`).
  An entry with `entries.recovery.check` `driver` on a shard whose record states single reach is no entry of this
  step: no bootstrap read a root, the host's own sequences form no device acceptance record for a single-reach kind
  that no serving sequence of this build takes, and the report names no slot. The entry shows no other format, so step M3 does not
  serve it: retain the volume. With `next` `stop` and `entries.ended` `refused` it is the park of
  [a single-reach sequence that refused](#a-single-reach-sequence-that-refused), which escalates it, the park on
  the fencer's `Unsupplied` refusal among them; with `next` `stop` and `entries.ended` `rerun` it is a refusal
  of the fresh acquisition's admission that the next incarnation runs again, which the same section reads; with `next`
  `hold` it is an attach error, which
  [RB-hold-device step D1](RB-hold-device.md#step-d1-read-the-hold) reads and keeps out
  of the provider case.
- **Retry or reconcile:** read the next report.
- **Rollback or roll-forward:** none.
- **Evidence:** the entry's fields and sequence, the shard row, and the version, slot, exit text or unit where read.

### Step M2: List the reach

- **Effect:** READ-ONLY
- **Precondition:** step M1 read one of its six readings.
- **Target proof:** the shard record's `(g, owner, E)`, active volume and standby across reads
  ([reading a store record](README.md#reading-a-store-record)).
- **Action:** list every shard of the zone whose owner entry reads `entries.metadata` `foreign-format` or whose row
  reads `RetirementRequested` beside such an entry, apart from them every `foreign-format` entry whose root version
  step M1 read as `0x8005` or could not read, which step M3 does not serve, and apart from both every shard whose entry reads `unsupported`,
  `format-mismatch`, `slot-unreadable`, `unloadable` with `stale-write` or `unreadable` on a volume last served by a build that writes
  another root version on the volume's area or by one whose version there cannot be read, or `entries.ended` `fault` with an exit text
  that names `RootArea`, or `Layout`, with a unit above 16384 bytes. Mark in the list each entry whose last serving
  build's version is unread: the two reads that bind an owner's entry to a build's printed format set, the read that binds a serving owner's incarnation to its executable's digest and, outside a lab build, the read of a serving build's format set, and the read that shows that no later tenure served the volume ahead of the refusal, read `TBD - BLOCKS EXECUTION` (step M1), so
  until all three can be read the list holds every such `stale-write` and `unreadable` entry of the zone with that mark and the
  `build.digest` of the two reports, the digest of the build that sealed each. The mark covers the refusing owner's own version as well, which rests on the same two binding reads made for the refusing entry and is unread until they exist (step M1). Mark each `foreign-format` entry that held, with `entries.serving` `withdrawn` or
  `closed` and `entries.flip` false: it raised no request (step M1). Mark each `foreign-format` entry of a shard
  whose record states single reach: no bring-up publishes one beside an `entries.serving` state other than
  `withdrawn` or `closed`, its row reads `RetirementRequested` only where
  `entries.flip` reads true, and step M3 does not serve it (step M1). List apart again every shard whose entry
  reads `entries.recovery.check` `volume` with `next` `flip`: the label names no trigger, so a prefix below this
  build's floor reads as the check's other triggers do, and step 3's row for `next` `flip` opens
  [RB-retirement](RB-retirement.md) for each. A restart whose own sequence parks on the request supplies no such
  entry: its incarnation hands the request to the caller of the driver, and no host report carries it. For this
  volume and incarnation, a captured `Exit::Retire` opens
  [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request).
  Read the zone's replacements in flight and its correlated hold on
  the `shards` rows of `status.json`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)): each row whose `state` reads
  `Replacing`, with its `phase` (`Open`, `Issued` or `Created`) and its `volume`, which names the created volume
  at `Created` and reads `null` before; and each row whose `state` reads `ReplacementHeld` with `blocker`
  `CorrelatedHold`. The label `Created` shows that the attempt's create call, or the read that settled it, returned that
  volume, or on a record of single reach that the loop took the disk that a listing showed, and that the receipt
  recorded it behind the volume's own record, and no more: it says nothing of an attach, of a format or of the shard
  record. Count the zone's `replacements_inflight_max` units as the loop counts them (`fn replacements`
  and `pending` in `failover/zone_loop/plan.rs`, REPLACE): a receipt holds one unit where it is pending, reads
  `held: false` and stands at `Issued` or `Created`, whatever its shard's row reads. A receipt is pending where
  its request's generation is above its shard record's generation. Beside a shard record of single reach two more
  rules hold: the receipt counts only while its `judged:` line reads as the record's `owner:`, `attempts:` and `label:`
  lines do, and one at `Issued` or `Created` whose row reads the blocker `NoEligibleHost`, or `OwnerNotReady` because the
  disk's host lives at another instance than its attach event names, has yielded its unit. So a
  `Replacing` row at `Issued` or `Created` holds a unit, and one at `Open` held none on the survey of its document:
  the loop can issue that receipt in the same tick, so its receipt is read below. A `ReplacementHeld`
  row holds none: where a pending receipt stands behind it, that receipt reads `held: true`, and a held receipt
  is a correlated hold of its shard and no unit. A receipt whose `cause:` reads `owner-lost-unfenced` holds its
  unit by one more rule (`exits` and `goes` in `fn replacements`): over a coverage page 0 that reads unfenced it
  holds one only while the loop's survey admits it, with the record's owner read lost on a complete view under
  the operator's release, and its created volume's record reads short of retired, and it yields the unit on every
  other survey; one whose cause names another owner than the shard record's, or whose page 0 reads a fence of the
  record's generation, holds none; and behind the page write of
  [RB-route-ownership step U3](RB-route-ownership.md#step-u3-read-the-cause-of-a-candidates-receipts), or on a
  survey whose read of page 0 failed, it holds its unit as any other receipt does. In the loop's own plan a
  row at `Created` holds none either while the loop's survey lists its volume with a capacity or a
  `kestrike:layout` tag that refuses the receipt's layout (`Layout::check_listed` in `failover/records.rs`); a
  survey whose listing failed or lacks the volume's row leaves it its unit. No field of `status.json` prints
  that verdict, nor the survey's reading of a receipt of the cause `owner-lost-unfenced`, so for step M3's bound
  count every row at `Created`, and every pending receipt at `Created` that
  reads `held: false` behind a row in another state, as holding a unit. `status.json` prints
  the receipt counts of `zones.receipts` under `part.receipts`, by phase and held, for the receipts of a later
  generation than their shard record's; its `inflight` counts enrollments, and no count names a shard
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). A receipt behind a `RetirementRequested` row shows on no row,
  since the plan reads the request ahead of the receipt (`assess` in `failover/zone_loop/plan.rs`), and so does an
  unheld one of a shard of shared reach whose active volume reads available while its record names no spare of the receipt
  (`resumes`, same file), whose row reads the state its own records give it, as `Protected` or `Enrolling`:
  read `shard#<shard>`, for its generation and its reach, and behind it `replacement#<shard>` of each shard whose
  row reads neither `Replacing` at `Issued` or `Created` nor `ReplacementHeld`, as
  [RB-correlated-hold step 1](RB-correlated-hold.md#step-1-list-the-zones-impaired-and-lost-volumes) does. The
  record ahead of the receipt errs towards a unit too many, and a flip then waits. Hold the reads to
  `part.receipts` of the document that gave the rows: where it counts more receipts at a phase, or more held ones,
  than the rows and the reads show, a receipt stands that no read reached, so make every read of this count again. Read the request's generation
  against the record's before `held` and the phase, and count by the loop's rule. A receipt whose request's
  generation is at or below the shard record's generation is not pending and holds no unit, at any phase and
  whatever `held` reads: it is an earlier replacement's, as the receipt that a finished replacement leaves at
  `Created`, whose flip raised the record to the request's generation (`flipped` in `failover/flip.rs`). A
  receipt beside a shard record of single reach is read by the two rules above. A pending receipt at `Issued` that reads
  `held: false` holds a unit, as one at `Created` does: the loop counts every such receipt past `Open`, whatever
  its shard's row reads. A pending receipt at `Open` holds none, and one that
  reads `held: true` holds none at any phase and is a correlated hold, read with the `ReplacementHeld` rows. A
  shard with no receipt item holds none. A row that reads `Unobserved` shows no receipt either: the loop counts
  no unit for a shard whose records its survey did not read, and counts that shard's receipt again from the
  survey that reads them, so read the receipt and the record of such a shard the same way and count by the same
  rule, unless the row's `error` is one the Deviation leaves unknown. Read the served shard's own receipt by
  this rule as well: step M3 charges that receipt and its flip as one unit and counts the other shards' units
  beside it.
- **Expected invariant:** on a shard of shared reach a `foreign-format` entry whose bring-up parked with its
  request stays at the same `(g, owner, E)`: no bump follows until the request is served. A held entry rises by
  one `E` each incarnation and reads the same refusal; a `foreign-format` entry that held rises the same way,
  until an incarnation whose authority stands at the refusal parks with the request on a shard of shared reach.
  On a shard of single reach that incarnation ends as a fault with no request, and the rise goes on: the next
  incarnation's sequence bumps again and meets the same root.
- **Timeout:** `{recovery_wait}`.
- **Deviation:** a held entry with no later incarnation or report of its owner within the timeout: the rerun is
  the supervisor's ([RB-activation](RB-activation.md)), and one incarnation shows no recurrence; over a record that
  names a checkpoint and counts five attempts or more past its manifest the owner may stand parked, and no rerun
  follows ([a warm load that holds at every start](#a-warm-load-that-holds-at-every-start)). Record the entry
  and the record as last read, escalate to `{escalation_owner}` with the evidence of step M1, and stop. The owner
  passes [the serving check](README.md#the-serving-check): record it and stop. The record names another active volume: resume this shard's
  pass at step 1. On a shard that held, a restart whose own sequence refuses `exhausted` with `next` `flip` parks on
  its request and supplies no entry for it: its incarnation hands the request to the caller of the driver, and
  no host report carries it. If a separate entry for that restart is in hand and reads
  `entries.recovery.check` `exhausted` with `next` `flip`, return to step 3, whose row for `next` `flip` opens
  [RB-retirement](RB-retirement.md). For this volume and incarnation, a captured `Exit::Retire` or a kept handover
  opens [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request). Where a later incarnation started and
  nothing read within the timeout identifies its outcome, retain the volume, record what was read and escalate to
  `{escalation_owner}`. A refused root area, once the list is read: step M3 does not serve it, since
  the unit is the device's and a spare that reports the same unit refuses the same way; escalate to
  `{escalation_owner}` with the unit, the list and the evidence of step M1, and stop. A read of
  `replacement#<shard>` or of `shard#<shard>` for the count of units fails, or returns an item the operator
  cannot decode: that shard's receipt is unknown. It reads neither as a unit taken nor as none, and it can be a
  correlated hold, so step M3 serves no flip while it stands unread. Read again, and at the timeout escalate to
  `{escalation_owner}` with the rows and the read
  that failed. A read that returns no item for `replacement#<shard>` is a reading: the shard has no receipt.
  It counts as no unit and as no hold only where the read's `instance:` line holds the `TableId` of the
  zone's running reconciler ([reading a store record](README.md#reading-a-store-record)): under another
  `TableId` the receipt is unknown, as behind a read that failed.
  A read that returns no item for `shard#<shard>` beside a receipt leaves that receipt unknown as well:
  escalate to `{escalation_owner}` with both keys. A record that the loop's store client refused is unknown
  though its item decodes. The client holds each read to the key's codec, to the store's namespace and to its
  watermark, and a namespace or watermark refusal withdraws it (`StoreError` in `storage/store/client.rs`); a
  read of the item by hand checks none of the three. So the count is unknown, and step M3 serves no flip, in
  three cases: the latest `status.json` reads `client` `ClientWithdrawn` or a `store_alarm` other than `Clear`;
  the row of any shard of the zone reads `Unobserved` with `source` `Store` and an `error` that names neither
  `Unavailable` nor `Absent`, as one that names `Codec`, `Namespace` or `Regression`; or a decoded receipt or
  shard record names another shard than its key, or another namespace than the served shard's own record
  carries. The loop's client admitted that record on the tick whose row of the served shard reads
  `RetirementRequested`, so its namespace is the store's. For a withdrawn client open
  [RB-store-degraded](RB-store-degraded.md); in each other case escalate to `{escalation_owner}` with the row
  and the items. A row that reads `Unobserved` with an `error` that names `Unavailable`, alone or with the
  fault of its tick's failed reads behind it as `Unavailable(Transport)`, or `Absent` is one the two reads
  resolve: count its receipt by the rule once both reads return.
- **Retry or reconcile:** repeat a read of a receipt or of a shard record that failed, until the timeout, as the
  Deviation states. A read that returned no item for a receipt is a reading and takes no retry within its count.
- **Rollback or roll-forward:** none.
- **Evidence:** the report sequence, the record reads, the list of shards, the `Replacing` and `ReplacementHeld`
  rows, and each receipt read with the generation and reach of its shard record and the count of units they
  give.

### Step M3: Retire the refused volume

- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED; HIGH-BLAST-RADIUS where step M2's list holds more than one shard
- **Precondition:** step M1 read a volume of another format whose request stands, on a shard whose record states
  shared reach, and step M2 listed it; step M1
  read the root version, and it is not `0x8005`, this build's sealed encoding, in a zone with a rollback open or
  without. That reading covers the positions the refusing attach read and no other: its two nominal slots,
  and the further positions that a sealed cold attach or a single-reach label's check reads (step M1; `foreign`
  in `storage/recovery/root.rs` reads the pair it is given). `ForeignFormat` names the first slot that holds a whole root of
  another version, slot A first, and that slot's version alone, so an outcome that names slot B shows slot A
  to hold no such root, and one that names slot A says nothing of slot B, where a root of `0x8005` can stand
  beside an older root in slot A. So with slot A named, slot B's version is read as well and is not `0x8005`;
  while it is unread the request stands with the volume retained, and its read is the `roots:` line of step M1's
  scan. A sealed root in either slot holds the request, as
  [RB-retirement step 3](RB-retirement.md#step-3-choose-the-exit) holds it. A root at a position the attach
  did not read stands outside what the outcome shows. The sealed layout's slots stand at bytes 0 and 4,096,
  where this build's sealed writer writes a root of unit 4096 alone, and a longer atomic layout of `n` times
  the area's unit puts its slot B at area block `n` (`candidates` in `storage/recovery/root.rs`): on an area
  admitted under a longer unit a sealed root can stand at byte 4,096 beside the older root the outcome names.
  The read that shows the layout and the
  unit the refusing attach admitted the device under is `TBD - BLOCKS EXECUTION`: no production binary prints them.
  The `roots:` line reads slot A, and slot B at each of the bytes 4,096, 8,192, 12,288 and 16,384 whose block
  states that byte as its unit; the read of a root elsewhere is `TBD - BLOCKS EXECUTION`. While either is unread the
  request stands with the volume retained. A root version above this
  build's `VERSION` and not `0x8005`, read in either slot,
  takes no step M3 while a rollback is open (step M1), also where the loop reads the volume
  lost, so an earlier build's version in slot A beside a newer build's root in slot B is held while a rollback
  is open; a `foreign-format` entry whose root
  version is unread takes no step M3 (step M1); `{oncall}` requests the act, and `{approver}`, a different
  person, has checked the root version read for each slot against these rules and has
  accepted that the volume's cached objects are lost to the cache.
- **Target proof:** a shard-record read, a host report and a `status.json` document, each issued right before the
  act, show the host named owner of this active volume at the request's `(g, owner, E)`, the record's `reach:` line reading `shared`, its entry still reading
  `foreign-format` with an `entries.serving` state other than `withdrawn` or `closed`, and the shard's row reading
  `RetirementRequested`; `entries.ended` reads `retire` where the incarnation's end is published.
- **Action:** serve the request through [RB-retirement](RB-retirement.md): its step 2 reads the cause
  `foreign-format`, its step 3 chooses exit B, and
  [its step 6 (exit B)](RB-retirement.md#step-6-exit-b-declare-the-loss) makes the record's spare active and
  retires the refused volume. The spare is formatted by the running build at its fresh acquisition, the shard starts
  cold, and the refused volume's cached objects return from their origin on the next misses. Serve the shards of
  step M2's list one at a time, each flip within the zone's `replacements_inflight_max` units as step M2 counts
  them, and none while the zone reads a correlated hold (CORRELATED-HOLD
  in `failover/zone_loop/plan.rs`): the zone loop plans no step for a retirement request, so these are the
  operator's bounds, and they charge a flip as the loop charges a replacement (`fn replacements`, same file).
  Right before each flip read again all that step M2's count read: the rows, each receipt and the shard record
  beside it, and each key that printed `no item:`, with no line and no generation taken from an earlier read. A read that fails or cannot be decoded, and each
  reading that step M2's Deviation leaves unknown, stops every flip, the flip on the served shard's own unit
  included (step M2). The served shard's own receipt and its flip are one unit in every case.
  [RB-retirement step 3](RB-retirement.md#step-3-choose-the-exit) admits exit B over a pending receipt
  only where its request's generation is one above the shard record's, and the flip raises the record by that
  one generation (`flipped` in `failover/flip.rs`). The receipt is then pending no longer, and a unit it held
  ends with the flip. So count the units of the zone's other shards, and serve the flip only while they number
  fewer than the bound: the flip takes the free unit, as a replacement the loop starts does. One flip waits for
  no free unit. Where the served shard's own receipt is pending, reads `held: false` and stands at `Created`
  with the spare, and [step 6's Target proof](RB-retirement.md#step-6-exit-b-declare-the-loss) read the spare's
  `Size` and `kestrike:layout` tag as holding the receipt's layout, the loop counts that receipt's unit
  already, and its unit rule gives a receipt that holds a unit its step also where the count stands above the
  bound. Serve that flip whatever the count of the other shards reads: at a bound of 1 that receipt's own unit
  admits its flip. An own receipt at `Created` with another volume earns no such flip and waits for the free
  unit: the loop counts no unit for a created receipt whose listed volume refuses its layout, and no step here
  reads that volume's listing. The bound is the unit rule alone: under the operator hold or the zone host hold
  the loop runs a replace step only for a correlated hold's write (HOLDS, same file), and this step reads
  neither of those two holds. The reads are observations and reserve nothing. `status.json` shows the survey of
  its tick, the loop counts no operator's flip, and the loop can issue another shard's replacement between the
  count and the flip, so the bound limits the operator's own flips and caps no count of the zone's receipts.
  The bound is the `replacements_inflight_max` of the zone's `{config}`, 1 where the file does
  not set it; the replacements in flight and the hold are the rows and receipts step M2 read, read again right
  before each flip. Where the shard's receipt reads `Created` with the spare,
  [step 6's Target proof](RB-retirement.md#step-6-exit-b-declare-the-loss) also reads the spare's `Size` and
  `kestrike:layout` tag against the receipt's layout, and a refused or unread listing stops exit B there with
  the active volume retained. A `unsupported` or
  `unloadable` entry is no request: escalate to `{escalation_owner}` with the evidence of steps M1 and M2, and do
  not retire the volume on its labels alone. A refused root area: the unit is the device's, and a spare that
  reports the same unit refuses the same way; escalate with the unit.
- **Expected invariant:** the shard record names the spare active at the next generation, the refused volume reads
  retired, and the spare's owner reaches `serving` from a cold start.
- **Timeout:** `{recovery_wait}` after the flip. Ahead of the flip, `{recovery_wait}` from the first count that
  withholds it; a later count that withholds it again starts no new wait.
- **Deviation:** RB-retirement's step 6 deviations apply. The spare's owner refuses its own format in turn: the
  spare was formatted by another build; stop and escalate. A count withholds the flip: the other shards' units
  stand at or above the bound, for a flip that waits for the free unit; the zone reads a correlated hold; or a
  receipt or a record stands unread or unknown (step M2). Serve no flip, with the request standing and the volume
  retained, and count again on later ticks. At the timeout escalate to `{escalation_owner}` with the shards,
  the rows and the receipts that hold the units or the hold, or with the reads that failed.
- **Retry or reconcile:** as RB-retirement step 6 states.
- **Rollback or roll-forward:** none: a retirement discards the refused volume's cached objects for good.
- **Evidence:** both persons, the record versions before and after, the list of step M2, and for each flip the
  bound as read from `{config}`, 1 where the file sets none, the units and the hold as read right before each
  flip with the receipts and the record generations they rest on, and whether the flip took the free unit or
  the served receipt's own.

## A volume whose first format is held back

`first-format-held` (ticket, this slug) fires on an owner entry that reads `entries.metadata` `unformatted` in
phase `recovering` or `withdrawn`. A cold bring-up found no root of this cache in either root slot and held its
first format back with no byte written (`first_format_held` in `storage/volume/metadata.rs`, which `turn_up` in
`host/serve.rs` asks ahead of the format), and its final status carries the entry (`held_back_status` in
`host/recover.rs`). A fresh first acquisition asks the same checks ahead of the one write a start sends ahead of
its bring-up, the activation unit of 4,096 bytes at byte 32,768: behind its fresh Report and under the same
fence it reads both root slots and the signature places (the look of the fresh sequence, which the fencer
runs as read commands alone), and where a check holds it ends there with no write command sent. Its entry
reads `entries.recovery.kind` `fresh`, `entries.recovery.check` `activation` and `entries.recovery.next`
`restart`; the shard record stands at `E = 1`, the next start runs the restart sequence, which sends the volume
no read and no write, and that start's bring-up is the one whose entry this row reads. So a volume held back on a
pattern or on a signature holds every byte it held before its first start, unless a read of the look
returned other bytes than the place holds. One such read at the acquisition's look passes it: the acquisition
then writes the activation unit, and the bring-up's own look behind it holds the format. At a restart behind
a held start the bring-up's look is the only one, and one such read there passes the format. A bring-up held back on a failed read
of a signature place can stand behind an acquisition whose own reads all completed and passed, and that
acquisition wrote the activation unit. A shard of shared reach on a device whose root blocks are sealed by
sectors asks none of the three checks, at its acquisition or at its bring-up. One of three checks held the format: a 4,096-byte block of a root slot that is neither zero
nor this build's reset root holds one byte value more than 64 times, or more than 24 times in one of its eight
512-byte sectors, where a 512-byte sector that is all zeros is left out of both counts; a Btrfs or ZFS signature
stands at its published place in the volume's first 262,144 bytes; or a read of one of those places did not
complete. The report carries the label and neither the slot, the block nor the check. The volume can hold bytes
that this cache did not write, as another owner's volume that a mistyped volume ID names does, or a volume that
was used before. In three states its bytes are not another owner's, and the entry reads the same in each: a read
of a signature place failed, which says nothing of the bytes, and the next start reads the place again; root
slot A tore inside this cache's own first format over bytes other than zeros, as the paragraph on the atomic
unit below states; or both roots of this cache's own volume are damaged on a shard of shared reach, whose record
holds no label of the volume's format. At a replacement by the zone loop the volume is the one
the loop's create step made, and the entry shows that it does not read as a new volume reads.

Start no zeroing, format, detach or delete of your own, and escalate to `{escalation_owner}` with the entry, the
shard record item and the volume's ID. A detach is the zone loop's alone to order. The zone loop keeps the shard
with the host whose report held the entry. From each report of a host that it accepts, the loop remembers the
volume of an owner entry that reads `entries.ended` `held` and `entries.metadata` `unformatted`
(`ReportMemory::unformatted`, the loop's memory of its hosts' reports). While the shard record names that host the
owner of that volume and the host reads live, the loop reserves and designates no standby for the shard and ends
no attach of the owner, also behind a named standby's nomination (`Zone::assess` and `Zone::fences` in
`failover/zone_loop/plan.rs`), and the shard's row in `status.json` reads the blocker `DeviceFailureHold`: in
state `NoCandidate` where the shard needs a standby, and in state `Protected` where the record names an enrolled
one. No alarm row pages on that reading at once: `shard-unserved` pages the shard once nobody has served it for
1,083 seconds at the default configuration, and step D1 of [RB-hold-device](RB-hold-device.md#step-d1-read-the-hold)
sends the blocker back to this section. A row that names another blocker first, as `CensusFull` for a shard whose
owner's attach has ended, hides the hold. The deploy gate reads it from the loop's memory under any row, so a
watched restart of the shard halts `restart-refused`, and a `Resume` halts again for as long as the hold stands.
The loop drops the volume at an accepted report of that host whose entry
for the shard and the volume carries another `entries.metadata` label, as a bring-up that opened the volume
publishes, and with the host's record in the loop's memory, which a restart of the loop and another instance of
the host end; a shard record that names another active volume ends the hold as well. An owner's host that reads
lost loses the shard as before. An acquisition that ends at its look leaves the
loop nothing to remember, since its entry carries no `entries.metadata` label, and turns no health bit: the
loop's memory and the host's bit (`Agent::healthy` in `host/agent.rs`) both begin with the final status of the
start behind it. Each start of a held-back owner spends one value of `E` and writes nothing else, the acquisition
that ends at its look among them: the supervisor starts the process again behind every end, behind a backoff of
1 s that doubles to 8 s, so a loop of starts raises `E` by one at each, and at `E = ATTEMPTS_MAX`
(`failover/records.rs`, 2^31 - 2) the restart refuses `Check::Exhausted` before its bump and requests a flip.
Where the loop has accepted no report that held the entry by the time a named
standby nominates the shard, the owner's host reads unhealthy, that standby takes the volume over, and its
bring-up is held back as well: a rise of the shard record's `E` with no data written, and behind it a detach of
the first host with its two listings 300
seconds apart (`DETACH_SETTLE_US`). Behind that one takeover the walk stops. The successor's agent keeps the
volume out of its host's health bit until the volume serves (`Agent::healthy` in `host/agent.rs`), so the host
reads healthy and no standby takes the shard from it while that host lives and its agent runs. Once a report
shows a start of the successor short of service, the loop names no new standby until 3,600 seconds have
passed behind the move (`MOVE_WINDOW_US`), the shard carries `MoveBound`, and `moved-unserved` pages it through
[RB-route-standby-capacity](RB-route-standby-capacity.md), whose row states which changes pass that bound and
which successors carry no such mark. A standby that the loop named ahead of that report keeps its role and waits
in the same way, and so does one that it names behind the 3,600 seconds. `shard-unserved` pages beside these,
since nobody serves the shard. A restart of the reconciler forgets the move, and the loop can then name a standby
again while a zeroing or a decision on the volume is open. The escalation can order a
zeroing of the volume's first 262,144 bytes, which hold every place the three checks read, for the volume meant
alone and behind a read of what it holds; [RB-bind-volume](RB-bind-volume.md) states that read, the checks and
what passes them. A zeroing waits for the owner's process to stop and its reservation to clear: while the process
runs it holds the volume under `vfio-pci` and under an Exclusive Access reservation, and the controller refuses a
write from every other host. The next bring-up over a zeroed root area formats. A replacement that the zone loop
made holds nothing of the shard, so giving that volume up for the loop to make another is the act a person can
take for it: `TBD - BLOCKS EXECUTION`, since an entry that reads `unformatted` raises no retirement request and
no command of this tree retires its volume.

An owner's bring-up on a shard of shared reach holds no record of a pending first format. Its guard rests on the
volume's atomic unit: a root slot lands whole or keeps its earlier bytes, so a bring-up that stopped inside its
own first format leaves each slot as the checks passed it or as a whole root, and the next bring-up formats or
opens with no operator act. Where a device breaks that unit, a slot A whose first sector landed beside a later
sector of its first 4,096-byte block that kept bytes other than zeros reads as a pattern, the next bring-up holds
it back and this row fires: escalate as above and name the tear. A tear that landed the reset root's sectors of
zeros alone formats again. A shard of
single reach holds its pending label in the shard record, and a bring-up behind that label counts in slot A the
sectors alone that are neither zero nor a sector of its own reset root.

A single-reach bring-up whose pending label write the store refused or left unanswered holds with the same
label ([the single-reach section](#a-single-reach-device-that-is-not-the-recorded-one)) and hands over no final
status, so the row reads none of it. The supervisor that hands a bring-up's final status to a host agent ships
on no tree ([production reach](README.md#production-reach-on-this-tree)), so the row fires in no deployment
until a build seals that entry.

## An owner that stalls while its health bit reads true

A host whose owner keeps publishing fresh statuses while its counters stay flat with work outstanding keeps its
health bit true. Its peers read the stall as a gray failure, which the arbiter nominates only on votes of two
observer classes; host probes are one class, so the detector does not take such an owner over
(`host/agent.rs`, HOST-HEALTH; `failover/arbiter.rs`, `Decline::GrayNeedsSecondClass`).

`owner-stalled` (ticket, this slug) opens this section. It reads `entries.served` on an entry of role `owner` in
phase `serving`, and it fires on the sixth consecutive report of one tenure that shows no rise behind a baseline
report. The baseline is the tenure's first report, a report whose count rose, or the first report behind one
that stood outside the row's filter or carried no count. The report holds no count of reads offered (the gets
that the owner refused stand in `entries.get_refusals`,
[why an owner refused gets](README.md#reading-a-host-report)), so the row
fires on an idle owner as it fires on a stalled one, and step T1 tells the two apart from the client's side. The
count is of completed reads alone, so the row fires as well on an owner that answers every read without
completing one, as a miss does; step T1's client-side read shows those answers. The row fires once on a flat
run and raises nothing more while that run lasts: until the count rises, the tenure changes, or a report outside
the row's filter or with no count ends it. A shard that is read less often than once in six reports therefore
fires while its owner is healthy, and a shard that no read reaches fires once for as long as none does. So a
stall that starts in a run behind an idle diagnosis opens no
second ticket: step T1 keeps the first one open and repeats its reads.

An owner that withholds is one that answers every read without completing one. Its entry shows it:
`entries.withheld` reads true beside `entries.phase` `serving`, on each entry built while the owner's serving
gate answers each GET as a miss. The flag means that the tenure's own shard-record read is more than 5 s old
while a peer of its zone read the store more than 1 s behind this tenure's first failed read and no more than
10 s ago: the store answers a peer and does not answer this host. So read that flag
ahead of step T1, and where it reads true look at the store and at this host's road to it, by
[RB-store-degraded](RB-store-degraded.md#what-the-code-does-during-an-outage), which states the rule, and leave
the owner process as it is: step T2's stop repairs nothing there. The flag reads false again from the owner's
next answered shard-record read, and without one once the last peer read that reached the owner is more than
10 s old.

An owner whose transport is closed is no stalled owner of this section: its serving turn names an exit. On a
serving turn whose receive returns the transport closed, `ended` in `host/serve.rs` names a rerun of the kind
`PortClosed`, in the row behind a poisoned owner's and a lost device's (the owner's flag is `transport_closed`
in `net/owner.rs`); a turn that unwinds ends `Unwound` whatever it read. An owner whose admission is closed
makes no receive, so a tenure that the duties of a planned transfer closed before its port closed names no
such exit and ends by its transfer's rows. The turn that names the exit ends the tenure's serving, and the
incarnation ends once its teardown returns the owner's parts (`serve` and `teardown` in `host/serve.rs`).
Behind a link left lost while the port's device holds a live request's transmit, the closed owner stays
blocked and the teardown returns no parts: the process publishes nothing more, its last status stays as that
turn published it, `serving` for an authority that stands, and a silence longer than `RESTART_GRACE_US` (60 s)
behind it turns the health bit false (`healthy` in `host/agent.rs`), as
[step T2](#step-t2-stop-the-stalled-owner-process) states for a stop. Each status of the next incarnation
carries the label of this end until that incarnation ends itself: its `starting` status carries it with no
entry, and an entry of the shard that it publishes while it serves reads `entries.ended` `fault`. An
incarnation that reads another role, or that ends ahead of serving, publishes no such entry. The report's
label is one for every served tenure that ended with no plan and carries no kind, so the entry does not tell the loss of the port from the
loss of the volume's device, which ends a serving tenure with the same label. The kind in the exit text of the
incarnation that ended tells the two losses apart (`Rerun` in `host/exit.rs`). It is the first row of `ended`
that held on that turn, so `ControllerEvent` does not show that the port stood. `PortClosed` shows that the
owner's receive read its port's link down or lost, on a turn that read no loss of the volume's device: the
kind names no cause, and the port's repair is outside this repository, so escalate to `{escalation_network}`
with the host and the exit text, as [step N2](#step-n2-repair-the-network) escalates; the next incarnation's
caller builds its transport anew. `ControllerEvent` is the loss of the volume's device: the next incarnation
derives its role from the records and, as owner, runs the restart from its step 1, so return to step 2 on the
next report. [RB-hold-device](RB-hold-device.md#a-device-hold) states what a restart that holds at a device
step publishes on this tree, and a volume that the loop reads lost counts in the zone's `volume-lost` row,
which pages on the zone's count through the device guide `RB-route-device`. A text that names another kind
tells nothing of either loss. The command that shows an incarnation's exit text reads
`TBD - BLOCKS EXECUTION`, as in step 2, and no production binary prints that text: where the text is unread,
record the entry and escalate to `{escalation_owner}` with it.

### Step T1: Confirm the stall

- **Effect:** READ-ONLY
- **Precondition:** the owner's reports stay fresh, `health` reads `healthy`, and its reads do not progress.
- **Target proof:** the owner entry of the shard and its host.
- **Action:** compare `entries.served` across consecutive reports that carry the same `entries.tenure`, and read
  `entries.phase` (`serving`). The count starts from zero at each tenure, and a rerun inside one boot of the host
  starts a new tenure, so the reports of one boot are not one series. A rise is a count above the highest count
  read so far for the same host, shard, volume and tenure: a lower count, which a report of an earlier
  `writer.boot` gives, is no rise and lowers nothing, and a return from it to that highest count is none either.
  Take the reads below over the span from the row's baseline report to its firing report, as the two reports'
  `sealed_at_us` give it. The span is taken as established only where the baseline report and every report
  between it and the firing report, both included, carry the writer host's current `writer.boot` and the one
  `entries.tenure`, where the two bounding `sealed_at_us` lie no less than `{stall_window}` apart, and where
  the interval between the two bounding seals is shown to be no shorter than `{stall_window}`, as this Action
  states below for both of its timing paths. A late
  report of an earlier `writer.boot` at the same tenure counts as one of the row's six records and adds no
  report period to the span, so neither the row's firing, a count of seven reports nor two bounding stamps
  that agree with their writer sequences shows the window by itself. The length of the span rests on that count
  and not on the distance of two stamps: the writer seals no report ahead of the `next_due` it set one full
  period behind the turn it last sealed on, so a baseline and six reports of one `writer.boot` span no less
  than six report periods of the times its turns sampled on the writer's own elapsed clock, which is the
  distance of those samples and not of the seals, whose own bound this Action states below. The reports' `sealed_at_us` are
  best-effort wall-clock readings of the writer host (`failover/report/contract.json`), and no report places a
  client's read on that clock. So at the first take and at each repeat, record one time
  basis for the reports' stamps, the client-side read and the owner-side read, with its error bound, and hold
  the coverage of the client-side read, the order of each read against the span's bounds and the length of the
  named read's wait at the worst case of that bound; or bracket the two reads causally over a fresh window of
  the same tenure that elapses in full: both observations begin ahead of the sealing of the window's first
  report and end behind the sealing of its last, in an order of events that rests on no comparison of two
  clocks. Step T2 places its recheck as its Target proof states. The bracket shows that the two reads cover the
  window and not how long the named read waited: on that path the wait counts only where the owner-side read
  shows the same named read received and waiting ahead of the sealing of the window's first report and still
  waiting behind the sealing of its last. That order proves the wait only where the interval between those two
  seals itself is shown to be no shorter than `{stall_window}`: the earliest moment the last report can have
  been sealed, less the latest moment the first can have been sealed, counting the delay between a turn's
  sample and its seal and a stamp that was held to an earlier stamp. Seven reports of one `writer.boot` bound
  six report periods between the turns' samples and put no such bound between the seals. An interval timed by
  another source that lies wholly between the two seals serves as well, where its lower bound reaches the
  window. The same bound stands on the path of one recorded time basis, at the first take and at each repeat:
  the length of the span that the named read's wait is held against is the interval between its two bounding
  seals, the earliest moment the last report can have been sealed less the latest moment the first can have
  been sealed, or an interval timed by another source that lies wholly between the two seals, and the
  distance of the two `sealed_at_us` proves no span on either path.
  A span whose stamps read 100 s and 160 s, with its first report sealed at 101 s and its last at
  160 s, is refused on either path at a window of 60 s: its stamps pass the window and its seals lie 59 s apart. A report's arrival behind the start of an observation does not show
  that it was sealed behind it. The source of the time basis and of its error bound, the event of the
  writer host that shows both observations begun ahead of the sealing of the window's first report, and,
  for both paths, the source of the lower bound on the interval between the two seals:
  `TBD - BLOCKS EXECUTION`. Where neither the basis nor the bracket is recorded, the span is unprovable. Confirm from the client's
  side that reads for the shard were outstanding inside
  that span and stayed unanswered: a read sent inside it, or one sent ahead of the baseline report and still
  unanswered at it. A flat count with no such read is an idle owner, on which
  `owner-stalled` fires as well, only where the client-side read covers every client that can send a read for
  the shard, over the whole span and with the reads outstanding at its start. The source that names every
  client that can send a read for the shard: `TBD - BLOCKS EXECUTION`. A read that leaves out a client that
  can send a read for the shard, a part of the span or the reads outstanding at its start, and shows no read
  outstanding or every read answered, is a partial view, and
  what it leaves out is unknown: diagnose no idle owner and no owner that answers on it, take no step T2, and
  obtain the coverage or escalate. One named read that the owner-side read links, as this Action states below,
  still shows demand on a partial view, subject to the length of its wait, the flat counts and this step's other
  checks. It shows demand and no more: an answer to a client that the view leaves out is an owner that
  answers, so confirm a stall on a partial view only where the owner-side read shows every answer that this
  tenure's process sent inside the span, a refusal at admission among them; otherwise confirm no stall, take
  no step T2, and obtain the coverage or escalate. A read that was
  answered shows an owner that answers, whatever the answer: a miss completes no read and leaves the count flat,
  and an answer that reports an error is an outcome of its own, no stall of this procedure and no idle owner. The
  read that shows a client's reads for the shard, those left unanswered and the answers of the others:
  `TBD - BLOCKS EXECUTION`. Unanswered reads show demand and not receipt: a dropped path or a stale route leaves a
  healthy idle owner the same client-side read. So confirm on the owner as well, by evidence that links one named
  read, still unanswered, to its receipt by this tenure's process and shows that the read waits on the owner's
  work, and not on another request, on the client or on the path. Count the named read's wait from the moment
  the owner-side read shows it received by this tenure's process and waiting on the owner's work, at the first
  take as at a repeat: no time ahead of that moment counts, neither the client's send nor the span's start.
  Confirm a stall only where that wait has lasted no less than `{stall_window}` and the counts this step holds
  flat stayed flat over the last `{stall_window}` of it: `entries.served`, `io` and `completions`, with `pending`
  above zero. A named read whose wait is younger confirms no stall yet: keep the ticket open and take a new
  window by a repeat of this step. The owner ends a read no later than the lesser of the wait its GET names and
  `max_wait_us` behind its admission, 30 s in the host plan, at the first poll at or behind that deadline
  (`ServeCore::tick`), and a client's cancel ends it earlier with no answer. Where `{stall_window}` is longer
  than that bound, no named read can wait the window, and the evidence that confirms a stall there:
  `TBD - BLOCKS EXECUTION`; diagnose no stall there, take no step T2, record the reads and how each ended, and
  escalate to `{escalation_owner}`. Where the owner-side read does not show when the read was received, or that
  it waited on the owner's work from then on, the wait is not shown: diagnose no stall and take no step T2. The
  process's own status counts are supporting
  evidence beside that link and do not stand in for it: `pending` above zero while its `io` and `completions`
  stay flat over the span. `pending` counts the payload and metadata commands the owner's volume still owns,
  each Report that the volume timed out at its deadline and still holds, and every live GET and PUT of the owner,
  a PUT that waits for its client's data among them, and `io` counts the payload and metadata commands that
  ended, a capture pass's among them (`host/duties_status.rs`), so a `pending` above zero does not show that this
  owner received the unanswered read, and a rise of `io` does not show that a read was answered. Neither the
  link nor those
  counts are in the host report, and the heartbeat header (`detect::beat::Header`) carries `io`, `completions`
  and `pending` summed over the host's owner processes and names no request; the tool that shows the link and
  the counts: `TBD - BLOCKS EXECUTION`. A repeat of this step is a take behind an idle
  diagnosis, behind a span the reports did not establish, behind a partial view of the clients' reads, behind a
  named read whose wait was too young or not shown, on a return from step T2, or once `health` reads
  `healthy` again. At a repeat, take both reads over
  the last `{stall_window}` that ends at the latest report of the tenure, in the place of the span from the
  baseline, and confirm a stall on reads for the shard outstanding and unanswered through that window, the link
  of one named read among them to its receipt by this tenure's process and to the owner's work it waits on, that
  read's wait of no less than `{stall_window}` counted from that receipt as at the first take, `pending`
  above zero, and `io` and `completions` no higher than the counts that the latest take of this step at least
  `{stall_window}` earlier recorded; counts that rose earlier in the run then do not hide a stall that starts
  later, and a repeat confirms a stall on no less than the row's own window. That window is taken as established
  as the first span is: only where the latest report, the sixth report before it and every report between them
  carry the writer host's current `writer.boot` and the one `entries.tenure`, where the two bounding
  `sealed_at_us` lie no less than `{stall_window}` apart, and where the interval between the two bounding
  seals is shown to be no shorter than `{stall_window}`, on either timing path. Every repeat that confirms no stall
  and meets no branch of the Deviation repeats at the next report of the tenure, among them one that has no such
  earlier take, one whose unanswered reads were not outstanding through that window, and one whose `io` or
  `completions` read higher than that take's with no rise shown inside that window.
- **Expected invariant:** `entries.served` does not rise over `{stall_window}` while reads for the shard are
  outstanding and stay unanswered, one named read among them is linked to its receipt by this tenure's process
  and has waited on the owner's work for no less than `{stall_window}` counted from that receipt, and the
  process's counts show work outstanding with no progress over that window.
- **Timeout:** `{stall_window}`, the window of `owner-stalled`: six consecutive reports of one tenure behind a
  baseline report (an assumed number of the alarm catalog, ruled in the owner's place by an entry of the
  campaign's decision ledger that `docs/DECISIONS.md` records, with no measured span behind it). That is six
  times the zone's configured `report_period_us`, which is 60 s at a period of 10 s.
- **Deviation:** the count rises above the highest count read for the tenure: no stall; stop. The host part's
  `health` does not read `healthy`: the Precondition does not hold, and where it reads `unhealthy` the health bit
  already reads as step T2's stop would turn it ([a held owner on a live host](#a-held-owner-on-a-live-host));
  take no step T2, keep the ticket open, and take this step again once `health` reads `healthy` with the count
  still flat. The reports do not establish a span, at the first take or at a repeat. The span is mixed: one of
  the two reports that bound it, the baseline report and the firing report, or at a repeat the latest report and
  the sixth report before it, or a report between them, carries another `writer.boot` than the writer host's
  current one or another `entries.tenure` than the others. The span is short: the two bounding `sealed_at_us`
  lie closer together than `{stall_window}`. The span is unprovable: the bounding stamps lie a whole
  `report_period_us` or more closer together than their writer sequences allow, or two successive reports of
  the span carry one `sealed_at_us`, as a backward step of the writer host's clock leaves them. It is
  unprovable as well where no one time basis is recorded whose error bound leaves the coverage, the order of the
  reads and the named read's wait standing at its worst case, and the two reads do not causally bracket a fresh
  window of the same tenure that elapsed in full. On either path, that of one recorded time basis and that
  of the bracket, at the first take as at a repeat, a lower bound on the interval between
  the two bounding seals that is missing leaves the span unprovable, and one shorter than `{stall_window}`
  leaves it short, whatever the two stamps read; the repeats behind either stand under the bound on repeats
  that this Deviation states. On a mixed,
  short or unprovable span, diagnose neither a stall nor an idle owner, and take no step T2. Take a new window
  whose every report carries the current `writer.boot` and the one tenure, by a repeat of this step at the next
  report of the tenure; where no such window can be established, record the stamps, the sequences and the
  boots, escalate to `{escalation_owner}` and stop. A read was
  answered with an error: the owner answers,
  so this is no stall of this procedure and no idle owner; record the answers and the entry's six counts of
  `entries.get_refusals`, escalate to `{escalation_owner}`
  and stop, and step T2 does not run. The shard record names another owner than ahead of the flat run: the
  shard moved, and its clients may still name the former owner. Take [RB-handoff](RB-handoff.md) step C1 for
  them ahead of a diagnosis of an idle owner. The client-side read covers every client that can send a read for the
  shard, over the whole span and with the reads outstanding at its start, and it shows no read for the shard
  outstanding inside the span, or every read
  answered with no error, completed or not, as a miss answers and completes none: the owner is idle or answers;
  diagnose no stall and keep the ticket open.
  `owner-stalled` fires once on a flat run and raises nothing more while that run lasts, until the count rises,
  the tenure changes, or a report outside the row's filter or with no count ends it. So repeat this step at each
  later report of the tenure, over the last `{stall_window}` that ends at that report, until the run ends; where
  reads are then outstanding and unanswered through that window, go on as for a stall. Where the run ends with
  no stall confirmed, close the ticket: a rise shows no stall, and behind a new tenure, or behind a report
  outside the row's filter or with no count, the row counts a new run and fires on its next flat window. The
  client-side read leaves out a client that can send a read for the shard, a part of the span or the reads
  outstanding at its start, and shows no read outstanding or every read answered: the view is partial and what
  it leaves out is unknown; diagnose neither an idle owner, an owner that answers nor a stall, take no step T2,
  keep the ticket open and obtain the coverage by a repeat of this step; where the coverage cannot be obtained,
  record the clients and the interval that the read covered, escalate to `{escalation_owner}` and stop. The
  read of a client's reads is not available: neither a stall nor an idle owner is shown; record the flat entries,
  escalate to `{escalation_owner}` and stop, and step T2 does not run. The owner-side read links the named read,
  and its wait, counted from its receipt by this tenure's process, is shorter than `{stall_window}`: no stall
  is confirmed; diagnose none, take no step T2, keep the ticket open and take a new window by a repeat of this
  step at the next report of the tenure. The bound on the repeats of this branch and of the unprovable span, a
  deadline that counts from the first take that confirmed nothing and starts again at no new named read and at
  no return from step T2: `TBD - BLOCKS EXECUTION`. Until it is set, the first repeat that confirms nothing,
  and a next report of the tenure that does not arrive, end them: record the report entries and both reads of
  each take with how each read ended, escalate to `{escalation_owner}` and stop, and step T2 does not run. The
  waits of two reads are not added together. `{stall_window}` is longer than the bound at which the owner ends a
  read: no named read can wait the window, and this step shows no stall; diagnose none, take no step T2, record
  the reads and how each ended, escalate to `{escalation_owner}` and stop. The owner-side read links the named read and does not show when this
  tenure's process received it, or that the read waited on the owner's work from that receipt on: the wait is
  not shown; diagnose no stall and take no step T2; take a new window by a repeat of this step, and where no
  take shows the wait, record the report entries, the client-side read and the owner-side read, escalate to
  `{escalation_owner}` and stop. Reads stayed unanswered and the owner-side
  read does not link a named read, still unanswered, to its receipt by this tenure's process and to the owner's
  work it waits on, or shows `pending` above zero with flat `io` and `completions` and nothing more: the stall
  is not shown at this owner; record the report entries, the client-side read and the owner-side read where it
  was made, escalate to `{escalation_owner}` and stop, and step T2 does not run. Reads stayed unanswered and the
  owner-side read is not available, shows no work outstanding at this tenure's process, or shows `pending` above
  zero with
  `io` or `completions` risen inside the span: the stall is not shown at this owner, and the owner is not shown
  idle either; record the report entries, the client-side read and the owner-side read where it was made,
  escalate to `{escalation_owner}` and stop, and step T2 does not run. Where the owner-side read shows that
  no unanswered read reached this tenure's process, the path between the clients and the owner fails and the
  detector moves nothing: one prober that hears the owner vetoes its probe cycle (INDIRECT-QUORUM in
  `failover/detect/host.rs`), so an owner that no client reaches keeps the shard until the path heals. A
  planned handoff to the shard's named standby moves it, by [RB-handoff](RB-handoff.md) from its step 1: the
  gate admits the command only while the record names a standby at the command's `(g, E)`, the owner's report
  is fresh and its entry reads in service at that tenure with nothing withheld, and the target's report is
  fresh (`Gate::handoff` and `Gate::check` in `failover/rollout/gate.rs`), and the owner then writes the
  transfer to the store itself. In runs of the owners' fleet the standby served 59 detector windows behind
  the command in 18 of 18 runs, and without the command the owner kept the shard for the whole cut in 84 of
  84 runs. Where more than one branch holds, a
  branch that escalates and stops holds over one that repeats: an answer with an error, and unanswered reads
  beside `io` or `completions` risen inside the span, keep their branches on a partial view and beside a wait
  that is young or not shown.
- **Retry or reconcile:** the repeats the Action and the Deviation state: behind an idle diagnosis, behind a
  span the reports did not establish, behind a partial view of the clients' reads, behind a named read whose
  wait was too young or not shown, once `health` reads `healthy` again and, as the last, on a return from
  step T2, each taken again at the next report where the Action says so; otherwise none.
- **Rollback or roll-forward:** none.
- **Evidence:** the report entries over the span with each report's `writer.boot`, writer sequence and
  `sealed_at_us`; the client-side read of
  the reads for the shard that were outstanding inside it, with those
  left unanswered and the answers of the others, and with the clients and the interval it covered and what
  named the clients that can send a read for the shard; the
  owner-side read: the named read by its name, its link to its receipt
  by this tenure's process and to the owner's work it waits on, the moment of that receipt and the length of
  the wait counted from it, and the process's `pending`, `io` and
  `completions`; the time basis that the stamps and the two reads stand on with its error bound, or the order
  of events that brackets the two reads over the window; on either path the two bounding reports by writer
  host, `writer.boot` and sequence, the witness of the lower bound on the interval between their seals, and
  that bound; each take's counts with its time; and each repeat of
  the step.

### Step T2: Stop the stalled owner process

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step T1 holds; `{approver}`, not the requester, agrees.
- **Target proof:** a shard-record read and host reports, all issued right before the stop, show the host named
  owner of the shard's active volume, the same tenure (`entries.tenure`) whose counters step T1 watched still
  stalled, and a standby that can take over. The record names that standby on another host, and on a fresh report
  of that host its entry for the shard reads `entries.phase` `standby`, `entries.role` `standby` and
  `entries.named` true, and the host part reads `health` `healthy` and `detector.self_suspect_us` 0. Phase
  `standby` alone shows no such host: a waiting process publishes it for an unnamed host and for one whose pair is
  not enrolled (`standing` in `host/recover.rs`), and only an enrolled standby the record names runs the takeover.
  A standby whose `health` reads `unhealthy` can take the shard onto a host that already holds a failed shard, and
  no run shows that such a host loads it; a host that suspects itself nominates nothing, and the detector reading
  describes its
  last tick only. A standby that fails one of these reads is not live. These reads do not show that the standby's
  nomination forms. `nominate` in `failover/arbiter.rs` declines `Quorum` unless the standby's counted votes name
  at least `k` placement partitions (`QUORUM_MIN` is 2), and `ClockUntrusted` unless the standby's clock is
  trusted and its sample is no older than `clock_age`. The host report carries the second fact alone: its `detector` part
  holds the suspected of the tracked peers, the self-suspicion dwell, the nomination count and `detector.clock`, which reads `trusted` where the clock check of a nomination at the report's seal passes and `untrusted` where it declines, and no vote,
  partition or quorum bound. The proof that this standby's probers answer from at least `k`
  partitions: `TBD - BLOCKS EXECUTION`. Its clock is trusted where its fresh report reads `detector.clock` `trusted`. The possible probers are the hosts outside
  the owner's partition, other than the owner and the standby, that do not read lost and that neither reading of
  [a lost owner whose standby cannot gather a quorum](#a-lost-owner-whose-standby-cannot-gather-a-quorum) takes
  out (QUORUM-PREMISE in
  `failover/zone_loop/plan.rs`); the directory's partitions are unreadable under the read role (step Q1), and no
  report states the configured `k`. The blocker `QuorumUnreachable` stands only on a shard whose owner's host reads
  lost or silent, so the reconciler shows nothing of this for an owner process stopped on a live host. The stop addresses
  that tenure's process only: the host's other owner processes keep running, and a shard of theirs whose record
  names no standby keeps its owner. Abort when the stalled shard's record names no standby, its standby is not
  live, or the quorum and clock proof is not shown for it: the health bit turns false only for a process whose
  shard record names a standby on another host (`healthy` in `host/agent.rs`), and a standby whose votes name
  fewer than `k` partitions or whose clock is untrusted nominates nothing, so the stop would end the owner and
  start no takeover, and the shard would stay unserved until the owner process reruns, or a standby is enrolled
  and takes over; `need-fresh` fires only once the owner's host reads lost or its attach of the active volume
  ends (step H1's Deviation). List the other shards that host owns whose records name
  a standby on another host, since the host-wide health bit can move each of them that the host's unhealthy
  heartbeat leaves out, and all of them once the host's heartbeats stop. Abort when that list holds more than
  `{stall_stop_max}` shards or a shard whose standby is not live by the same reads or lacks the same quorum and
  clock proof. Repeat step T1's two reads right before the stop, for the same shard and the same tenure, over the
  span from step T1's reads to the stop: the client-side read of the reads for the shard, those outstanding and
  unanswered and the answers of the others, and the owner-side read: the link of the same named read on which
  step T1 confirmed the stall, by its name, still unanswered at
  that moment, to its receipt by this tenure's process and to the owner's work it still waits on, and the
  process's
  `pending`, `io` and `completions`, held against the counts step T1 recorded. Place this recheck as step T1
  places its reads: on one recorded time basis whose error bound leaves the order of the reads and the named
  read's wait standing at its worst case, or by a causal bracket of the two reads over the time from step T1's
  reads to this recheck. The recheck ends ahead of the stop, and it shows nothing of the time behind its last
  read. So this proof holds at its last observation alone and binds nothing at the stop: the stop command stays
  `TBD - BLOCKS EXECUTION` until it carries the process run, the shard, the volume, the tenure, the named read
  and the progress counts that this proof confirmed, and refuses, with no stop and no hold of the supervisor,
  where one of them changed or cannot be read. The recheck's client-side read covers the answers as step T1's does: where it leaves out a client that can send
  a read for the shard and the owner-side read does not show every answer, make no stop and return to step T1.
  Make no stop where no read for
  the shard is
  outstanding and unanswered, where a read was answered behind step T1, where `pending` reads zero, or where
  `io` or `completions` rose above step T1's counts: an owner that went idle, or that answers or progresses,
  behind step T1 is not stalled; make no stop and return to step T1, which keeps the ticket open and repeats its
  reads while the flat run lasts. Another read, still unanswered, does not stand in for the named one: where
  step T1's named read was answered behind step T1, make no stop and return to step T1, which counts a new wait
  from a named read's receipt. Where neither the time basis nor the bracket is recorded for this recheck, make
  no stop and return to step T1, which takes a new window or escalates. Where that link is not shown for that
  same named read, still unanswered at that moment, a
  `pending` count above zero with flat `io` and `completions` and nothing more among the cases, the stall is not
  shown at this owner: escalate to `{escalation_owner}` with both reads and make no stop.
  Where one of the two reads cannot be made, escalate to
  `{escalation_owner}` and make no stop.
- **Action:** stop the owner process: `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships on this
  tree; see [RB-activation](RB-activation.md)). A stop request ends the serving loop `Exit::Stopped` after the
  turn's last status publication (`serve` in `host/serve.rs`; the publication is `host/duties_status.rs`), and the
  teardown publishes nothing, so the process's last status stays `serving`. Once the process gives no status for
  longer than `RESTART_GRACE_US` (60 s) after that status, the health bit reads false (`healthy` in
  `host/agent.rs`) and the standby takes the shard over as in
  [a held owner on a live host](#a-held-owner-on-a-live-host). From the stop until a
  successor serves, the shard serves nothing, and no constant bounds that time. The grace, the standby's finding and
  the loop's detach come first. The loop's mark, ahead of which no takeover writes, stands 620 s behind that detach at
  the earliest at the default configuration, and later where a listing still holds the attachment or cannot be read.
  Where the volume's whole listing already omits the instance, the loop requests no detach (`ZoneLoop::detach`), so no call starts that count, and the mark needs its two settled listings all the same: read the volume record for the host's mark, a `Detach` with no instance behind its ended entry, and the volume's listing. The successor's start follows
  ([when a host or a volume is lost](../../sizing.md#when-a-host-or-a-volume-is-lost)). The takeover needs the
  supervisor held for the grace: a supervisor that runs the next incarnation sooner ends the silence, the bit stays
  true, and the new incarnation
  runs the same-host restart. The command names which of the two it does.
- **Expected invariant:** one of two outcomes, and the volume stays: with the supervisor held past the grace, at
  most one takeover per nomination; with a rerun inside the grace, the owner's same-host restart, read on its
  entry (`entries.recovery.outcome` `completed`, then `entries.served` rising).
- **Timeout:** `RESTART_GRACE_US` (60 s) plus `{takeover_wait}`. Read the fence first, by the row of the check
  `unfenced` in [RB-shard-unserved](RB-shard-unserved.md), and behind the takeover the successor's `entries.served`.
- **Deviation:** no takeover after the grace with the supervisor held: follow step H1's deviation. A nomination
  the arbiter declines `Quorum` names its decline in no report field and raises no alarm while the owner's host reads live. Once that host reads lost, the shard's row reads `QuorumUnreachable`, on which `quorum-unreachable` pages, where the standby's possible probers span fewer partitions than a quorum counts, and `StandbyStalled` past the loop's bound otherwise; one it declines `ClockUntrusted` shows as `detector.clock` `untrusted` in the standby host's reports and, once the owner's host reads lost, as that blocker ([a lost owner whose standby does not act](#a-lost-owner-whose-standby-does-not-act)); the
  standby host's `detector.nominations`, a count over all its shards since the agent started, gains none for it.
  Escalate to `{escalation_owner}` with the standby host's reports. The rerun incarnation stalls again: return
  to step T1.
- **Retry or reconcile:** do not repeat the stop on another host.
- **Rollback or roll-forward:** none. A committed takeover names the standby owner at `E + 1` with no standby
  (`taken_over` in `failover/flip.rs`), and restarting the stopped process returns none of it. Roll forward: the
  host's next incarnation reads its role from the records; a host the record no longer names owner takes no tenure.
- **Evidence:** the approver, the list of affected shards, the record before and after, and the two reads of
  step T1 repeated right before the stop, the client-side read with the clients and the interval it covered and
  the owner-side read with step T1's named
  read by its name, each with its time, and the time basis with its error bound or the order of events that
  brackets the two reads.

## An owner that no rollback restarts

Two owners stay on a wave's build behind a `Rollback`, or ahead of its turn for them, and this section holds the one
act for each.

The first does not serve. A wave's restart can leave an owner that does not serve on the wave's build: each start
of it ends, or its start parks or hangs. A standby that the wave restarted earlier and that then takes the shard over can
end the same way. The gate restarts only an owner that serves, for a `Rollback` as for a `Start`
(`owner-not-serving`, [RB-wave](RB-wave.md) step 4), so a `Rollback` passes that owner by, and its shard comes
back by its standby alone, where that standby runs the earlier build. Where the standby runs the wave's build as
well and belongs to a color that the `Rollback` has still to reach, a `Rollback` with that color first goes ahead of
every act on a host ([an owner that is out](RB-rollback.md#an-owner-that-is-out)). Where that order was sent and the
owner is still out, or the shard has no standby that can take it, one act brings the shard back on its own host: the
earlier build in the file that the host's owner units start
([step B1](#step-b1-put-the-earlier-build-in-the-file-that-the-hosts-owner-units-start)).
The same act goes ahead of a `Start` of a fix. Behind an `Abandon` with no proof the restart of such an owner keeps
its place under the host cap for a `Start`, and at a cap of 1 the fix then restarts no host: in simulated zones of 24
hosts 13 to 15 stayed on the build, and each zone reached the fix once those hosts had taken the act. The owner starts
on the earlier build, and the fix's wave restarts it in its turn.
[RB-wave](RB-wave.md) step 5 sends here for a halt of `progress-unverified` or `takeover`, and the Global abort of
[RB-rollback](RB-rollback.md) names step B1 as its one exception.

The other serves and ends, and serves again, more than once. The gate halts a wave `owner-ended` at the second such end by a fault or a signal that it counts
([that halt](#an-owner-that-ended-by-a-fault-or-a-signal)), and a `Rollback` restarts it in
its turn, one host behind another, while each end until then leaves its shard with no owner until the next start. The file
makes the start behind the owner's next end the earlier build's. [RB-wave](RB-wave.md)'s Verification row holds the two reads
that show one changed tenure, which stops the wave's advance and opens no act here: step B1 asks for ends that repeat on
this host with service between them.

An owner that serves with `entries.roll_active` true on two reports of its host sealed more than 10 s apart, at one
`entries.tenure`, is neither. The owner's own restart waits `busy`, and the gate counts its host under the host cap once the flag has read true for longer than a roll may take ([RB-wave](RB-wave.md#what-the-code-does), What the code does), so a wave waits `Verifying` with `busy` or `host-cap`, `wave-held`
is the first alarm for it. A `Start` never restarts that owner, and a `Rollback` does behind that time, but for an owner that refuses the request and for one whose standby's host
shows such a roll as well ([RB-rollback](RB-rollback.md#an-owner-whose-roll-stands-past-its-time)). The two samples show the host busy at
both, and they can be two rolls: a roll resumes in place, keeps its tenure and starts again behind a view of the record,
and a requested restart shows the same flag under its own deadline. Leave `{wave_hosts}` as it
is, stop no serving owner for it, and escalate to `{escalation_owner}` with the host, the shard and both reports.

The file is the host's and no unit's own. On this tree the owner's unit is
`crates/kestrike-aws/kestrike-owner@.service`, a lab build's
([RB-activation](RB-activation.md)): one instance a volume, each over its own configuration, and every instance
starts `/usr/local/bin/kestrike-owner`. A supervisor starts each child from the path that its own executable had at
the supervisor's start. So a file renamed into place at that path is what every supervisor of the host starts
behind its owner's next end, with no stop and no start of a unit. The act ends no process. It changes the build of
each owner process of the host, a process that stands by among them, behind that process's next end: an owner that
serves stays on the wave's build until the `Rollback`'s wave restarts it, which is a restart under the gate, or
until it ends for another cause, which starts the earlier build with no admission of the gate. Step B1 therefore
compares for every shard whose record names the host, and it takes one host at a time.

The gate reads one build a host: `build.digest` of the host's report, the digest of the executable of the process
that seals the report (`BuildIdentity::running` in `failover/report.rs`), and the build of no owner process. Of a
host whose owner processes run two builds it shows the one digest that the report names. It releases a restart of
the host on its evidence only where that digest is the restart's target, and it halts `digest` or `incompatible`
where that digest stands outside the installed release's list or fails the comparison with its target
(`Gate::host_halt` in `failover/rollout/gate.rs`, [RB-wave](RB-wave.md) step 5). No program of this tree runs a
host agent ([reading a host report](README.md#reading-a-host-report)), so the start that moves that digest behind
the act is read on the host: step B1 records the digest ahead of the act and behind it.

### Step B1: Put the earlier build in the file that the host's owner units start

- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** one of the section's two cases. For the first, a wave restarted the host that the shard
  record names as owner, and the gate reads `Halted` with `progress-unverified` or `takeover`, or a `Rollback`'s
  wave reads `Held` with `owner-not-serving`, `no-standby` or `enrolling` for the shard's owner, or `Verifying`
  with `busy` or `host-cap` while `gate.abandoned` lists that restart. For the other, the return by [RB-rollback](RB-rollback.md) is decided. For each: the earlier artifact is the one that
  [RB-rollback](RB-rollback.md) returns the zone to; no other host of the zone stands inside this step;
  `{approver}`, not the requester, agrees.
- **Target proof:** five reads of one host, all made right before the act.
  1. A fresh report of the host ([reading a host report](README.md#reading-a-host-report)) shows the shard's owner
     out of service: in two reports of the host that advance, its entry for the shard, the record's active volume and
     the tenure `(g, 2E)` reads `entries.phase` `held` or `parked`, or a serving state other than `serving`. Where no
     report holds that entry, as beside an owner that ends at each start, one read of the host shows it: the owner's
     supervisor has no child. The phase that the word `status` of the owner's program prints for a child that runs is
     the last one recorded, of unknown age, and no proof by itself. A missing or mismatched entry is no proof either.
     A report's entry names no process. Where the supervisor has a child, read the word `status` ahead of the two reports and once more at the act: both reports issued behind the first read, and one `incarnation=` in both. Where the entry reads `held` or `parked`, that child's `start` line prints `phase=Held` or `phase=Parked` at both reads as well, which the child itself wrote: a report can carry its predecessor's held entry for the restart grace (`RESTART_GRACE_US`) behind the child's first status. For a child of several owners that line prints no phase of a single shard ([RB-hold-device](RB-hold-device.md#one-owner-of-several-that-share-a-drive)), so there the one proof is a supervisor with no child. Without all of these the owner is unproven.
     With none of these make no change. What is read proves it for the volume, the `g`, the `E` and the child that it
     names, and for the moment of the act alone: where the record or the supervisor shows another by then, the owner is
     unproven again. The hold on the record's format that proof 3 asks blocks this step on this tree all the same.
     For the other case this
     proof reads otherwise: shard-record reads ([reading a store record](README.md#reading-a-store-record)) name the
     host as owner at one generation while `attempts:` rises twice or more with no planned roll, takeover or handoff
     to explain a rise, and a report of the host sealed between two rises shows the shard's entry `entries.serving`
     `serving` at the tenure then recorded, with `entries.phase` neither `held` nor `parked`. One changed tenure is no such proof. That owner may serve at the act.
  2. A shard-record read made behind that report ([reading a store record](README.md#reading-a-store-record))
     still names that host as the shard's owner. Where it names another host, the standby has the shard: do
     nothing on this host.
  3. The comparison and each stop of [RB-rollback](RB-rollback.md) step 1 pass for the earlier artifact, for this
     shard and its volume and for every other shard whose record names the host, as owner or as standby, with its
     volume: list those shards first. None of them stands on the park list of that step, accepted or not: the gate
     leaves the owner of such a shard on its build, and the renamed file starts the earlier build at that owner's
     next end, where it parks. For as long as the earlier executable stands in the file, and not only until each owner process of the host has started it, a hold has to keep each listed record in its format and keep every record that fails that comparison from newly naming the host, as owner or as standby.
     The one hold on a record's format is the controller's of [RB-rollback](RB-rollback.md) step 2's Action, which reads `TBD - BLOCKS EXECUTION`, and no hold of this tree keeps a record from naming the host: where the two are not shown to stand for that span, make no act. Between the two builds on the host, the earlier artifact's set passes
     [the comparison of two builds](RB-rollback.md#the-comparison-of-two-builds) as PRESENT with the set of the
     build that the host's supervisors and its agent run as TARGET: they stay on their build and read the earlier
     build's child.
  4. The host takes no shard over: no shard record names it standby of a shard whose row reads another class than
     `Served`, and no other entry of its report reads `entries.phase` `recovering`.
  5. `build.digest` of that report, which is the one build the gate reads for the host.

  Where a read cannot be made or a proof fails, make no act: the shard waits, and the step escalates to
  `{escalation_owner}` with the reads made.
- **Action:** first read the SHA-256 of the standing file. Where it is that of the earlier artifact's owner
  executable, this rename was made already and its record is missing: make no keep and no rename, since a second keep
  would put the earlier build under the kept name, and go on behind the rename. Otherwise give the standing file a
  second name in its directory, which keeps it. Then rename the earlier artifact's owner executable, from a name in
  that directory, into the place of the file that the host's owner units start: the path holds one whole file or the
  other at every moment. On this tree the path is `/usr/local/bin/kestrike-owner`, the `ExecStart` of the unit. The
  shell that makes the rename is the one of Required access: on every build but a lab build it reads
  `TBD - BLOCKS EXECUTION`. Stop and start no unit of another owner, and give no unit an `ExecStart` of its own. An
  owner whose every start ends takes the file at its supervisor's next start of a child, within the supervisor's
  backoff of 8 s at the most ([RB-activation](RB-activation.md) step 1). An owner that parked, or that hangs in
  its start, does not end: its supervisor waits on it, and the file reaches it behind a restart of its unit alone. That restart
  is a stop and a start of an owner process: on a lab host the unit's restart that [RB-activation](RB-activation.md)
  states, and for a production owner `TBD - BLOCKS EXECUTION`, as the stop of
  [step T2](#step-t2-stop-the-stalled-owner-process). An owner of the other case that serves takes the file at its
  next end: restart no unit for it.
- **Expected invariant:** the rename ends no process. The shard's owner starts the earlier build at its next start
  and serves, which two proofs show of one child, in four reads. The child that runs is the earlier artifact's: on the host, `sha256sum /proc/PID/exe`
  with the supervisor's child for `PID`, read as root or as the unit's user, prints the SHA-256 of the earlier
  artifact's owner executable; `build.digest` of a report is the agent's and shows no owner's build. Then
  the word `status` of the owner's program prints `phase=Serving` on the `start` line with that `PID`: this child
  has served, where a report can still carry the last status of the child ahead of it. Then the owner
  passes the two reads of proof 5 of [RB-wave](RB-wave.md) step 7 in full, at a higher attempt counter than
  proof 2 read, [the serving check](README.md#the-serving-check) among them on two reports sealed behind that read of the word `status`.
  Then the same read of the same `PID`, still the supervisor's child, prints that SHA-256 again, and beside it the word `status` prints the second read's `start` line again, with the same `incarnation=` and `phase=Serving`, since the number of a child that ended can be given out again: a child that changed between the reads is no proof, and the four reads are made anew.
  Under a latched halt those two reads are proof 5 of [RB-wave](RB-wave.md) step 7 for the
  `Abandon` of an unreleased restart of the shard, which that step sends under its own approval. Every other
  owner process of the host keeps its build and its tenure until its next end.
- **Timeout:** `{restart_wait}` from the rename, or from the unit's restart for an owner that parked.
- **Deviation:** the owner does not serve on the earlier build by the timeout, or a proof of the Expected invariant
  is not shown: leave the file, restart no unit for an owner that served, take this step for no next host, read the owner's
  entry by [step 2](#step-2-read-the-owners-recovery-fields), and escalate to `{escalation_owner}`. The shard's unit
  reads ended with status 2: the status bars the unit's restart and names neither the process that refused nor its
  input, the supervisor's own configuration or a word, a file or a value of its child
  ([RB-activation](RB-activation.md) step 1). Read the supervisor's and the child's lines, and escalate with
  them and the unit's status. Another owner of the host ended and does not serve on the earlier build: take its shard by
  [step 1](#step-1-find-the-blocked-shard) and escalate. The gate halts `digest` or `incompatible` on the host's
  report behind the act: [RB-wave](RB-wave.md) step 5 holds the act for those two reasons.
- **Retry or reconcile:** a second rename of the same file changes nothing, and a second keep behind it loses the
  wave's build: read the standing file first, as the Action states. Take this step for another host only once this
  host shows both proofs of the Expected invariant.
- **Rollback or roll-forward:** rename the kept file back into place, under the same proofs and approval: each
  owner process of the host then starts the wave's build behind its next end. A start that committed on the
  earlier build stands, with its attempt counter and its writes. Roll forward: the `Rollback` of
  [RB-rollback](RB-rollback.md) goes on over the zone, and its wave restarts each owner of the host that serves.
- **Evidence:** the requester and the approver, the host, the report and the record of proofs 1 and 2, the list
  of the host's shards with step 1's result for each, the SHA-256 of the file put in place and of the file kept,
  `build.digest` of the host's report ahead of the act and behind it, the time of the rename, the read of the running child's executable, and the record and
  the report that show the shard served.

## A single-reach device that is not the recorded one

A step that is for a shard of shared reach and that stopped on one of single reach asks here for the stop alone, which
stands at this section's end: escalate as it says and take neither of the two ways below. A reader that
[step I1](#step-i1-read-the-owners-instance) sent for a stopped instance goes on to the first way.

On a shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) the record carries a label:
the format ID of the device's roots, recorded pending ahead of the device's first format and committed behind its
two RESET roots and ahead of `Live`. Every open compares the label with both root slots after the root
validation of the sections above and ahead of any device write (`decide_under` and `warm_gate_under` in
`storage/recovery/root.rs`); under a committed label the label reads one pair of two format IDs first, the
pair that the third cause of `format-mismatch` below states. On an atomic metadata area, an open that would format or reset, a warm open over
two invalid slots, a warm open whose nominal pair the label admits, and under a committed label an open whose
nominal pair reads as another device, cold or warm, first checks the other root positions on
the bytes of the two nominal probes and then reads the root area's other blocks (the root area is the device's
first 32,768 bytes) one block at a time as needed, behind each read checking the positions newly covered. Each
block is read whole, so at a unit of 12,288 bytes the third block's read covers bytes 24,576 to 36,864 and with
them the whole activation unit; at the other units the reads end inside the root area. The
positions are the root slots of every other layout and unit: the sealed layout's at bytes 0 and 4,096, and an
atomic layout's at bytes 0 and `u` for each unit `u` of 4,096, 8,192, 12,288 and 16,384 bytes (`elsewhere` in
`storage/recovery/root.rs`). A position is ruled out by its returned framing bytes, or its slot is verified once
its whole bytes have been returned. The first read or slot that ends the open is the last, and no format, reset
or warm load treats an outstanding position as clear. Under a committed label a root of another format ID at such a
position ends the open only behind the last one, so the label's own root at a later position ends it `format-mismatch`.
Where neither nominal slot holds a valid root of the label's ID, a slot at such a position that starts with the root
magic and its layout's unit and fails its checksum ends the open `slot-unreadable`, on a sealed area as well, since it
can be the label's own root. In the labeled atomic warm check a nominal slot that the
nominal decode refuses for its version or its recorded layout, beside a valid root of the label's ID, is judged on
its whole nominal block ahead of the other positions' filters, whatever unit its header records. In every other open a failed
crc32c counts as a torn slot: it ends nothing by itself and admits nothing by itself. A whole block of another encoding
version ends the open `unsupported` at that slot, with one exception: a whole sealed root (version `0x8005`) in a nominal slot of a 4,096-byte atomic area
stands at the sealed layout's own position. That root, and a whole root of this version under another recorded
layout, ends such a warm check `format-mismatch` whatever its format ID, since the other nominal slot holds the
label's own.
Two outcomes end such an open, each with no write to the device and no retirement
request. Under an authority neither withdrawn nor closed the owner refuses the device and parks (`Refusal::Device`
of `Exit::Refused`, HOST-LOSS-KEEPS-VOLUME): the process releases the device, keeps its owner lock and its attempt
`E`, never serves at that tenure again, and publishes an owner entry each status period with `entries.phase` parked,
`entries.ended` `refused`, `entries.tenure` at the record's `(g, 2E)` and the outcome under `entries.metadata`
(`device_status` in `host/recover.rs`). Two labels name them:

- `entries.metadata` `other-device` (`MetadataOutcome::OtherDevice`): a valid root carries another format ID than
  the label, apart from the lower root of the pair that the third cause below states, or the record holds no label and a slot holds a valid root. For a range above the first of a split drive whose own two slots were read and hold no root, the code speaks of the drive's first two slots: valid roots there, none of which carries the format ID of the first range's label. Under a committed label the code stands
  only where each nominal slot was read and holds a root of one other ID or zeros alone, since two roots of two IDs
  read `format-mismatch`; a damaged or unread slot
  beside such a root can be the label's own root and reads `slot-unreadable`, and the label's own valid root beside
  it reads `format-mismatch`. On a warm open the code is also every pair
  under no label or a pending one that root validation passes, two invalid slots included, since only a committed
  label admits a warm source; a validation refusal ends such an open with its own code first, and on a sealed area
  the wider reads behind two invalid nominal slots can end it with theirs. Under no label or a
  pending one the parked entry is loss evidence at once, since no tenure with such a label reached `Live`
  ([RB-retirement](RB-retirement.md#a-single-reach-shard)). The same code ends a
  cold open under no label or any label, and a warm open under a committed label over two nominal slots of zeros,
  where a root at another layout's position verifies with another format ID than the label's: the device was
  enrolled under another unit or layout. An open rules a position out only on two readings of each block that
  showed it no root there, as the last paragraph of this section states, so one read that returns other bytes
  with success ends the open `slot-unreadable` and the next start reads the root again. On a cold open under a
  pending label the nominal slots can then also be damaged or hold the label's own valid roots, which the open
  would otherwise reset. Under a committed label such a root ends an open whose nominal slot holds the label's
  own valid root `format-mismatch`, and one whose nominal slot is damaged `slot-unreadable` at that slot.
  Neither `other-device` nor `blank-device` shows which device stands behind
  the name, and a root of another format ID can be another shard's enrollment: on a cold open and on a warm one,
  under every label state, retain both root slots and the record. No step of this runbook clears a root slot. No
  operator and no escalation owner clears a root slot or a root area of a bound device, or of a disk that any shard's record or any
  retained copy names, on this runbook's text, and no clear made
  outside the runbook takes the place of a step; the one clear it names is that of a new device ahead of its bind,
  in the second way on below. A
  cleared pair does not make a warm attempt cold, and under a committed label it reads `blank-device`. On an
  atomic area the refusal can rest on a root at another layout's position, so retain the whole root area, the
  device's first 32,768 bytes, with the record. Escalate to
  `{escalation_owner}` with the owner entry, which carries the open's reason in `entries.metadata`, and the shard
  record item, which carries the record's label. `kestrike-record 'shard#<shard>'` prints the label in its
  `label:` line, by its state and its format ID in hexadecimal ([reading a store record](README.md#reading-a-store-record));
  `kestrike-inspect --image <file> --sha256 <digest>` over a file of those 32,768 bytes prints each whole root's
  format ID in the same form, behind `whole block format` on its `roots:` line. Such a file holds no record, so the
  scan ends at exit 1. Where the
  root at the other position carries a pending or committed label's own ID the entry reads `format-mismatch`:
  that root is the recorded enrollment's under another unit or layout, the change is refused, and the roots and
  the record are retained. `format-mismatch` on such a record also ends an open whose nominal slot records
  another layout than the area's, under any label or none, where no ID is compared. A third cause reads the
  same code: the two nominal slots hold valid roots of two format IDs (`validate` in
  `storage/recovery/root.rs`), or under a committed label a nominal slot holds the label's own valid root and a
  root at another layout's position carries another ID. The recorded device can come to hold two nominal roots of
  two IDs where a root write of an earlier format
  lands late: a tenure ends inside its format with its slot A write still with the device, the next tenure finds
  two blank slots under the pending label, formats under an ID of its own and commits the label, and the earlier
  write then lands over slot A. No measurement on a device shows such a landing. No step of an open volume reads a root slot, so that tenure serves on, and the
  pair shows at the next open. Under a committed label the open takes the label's root where both nominal slots
  hold valid roots, exactly one carries the label's format ID and its generation and root sequence are strictly
  greater than the other's (STALE-LOWER-ROOT, `under` in `storage/recovery/root.rs`): a warm open goes on to its
  load, and a cold open whose session stands above the generation of the label's root resets under the label's
  ID, the lower root's slot first; neither holds the bring-up or asks for an operator. A cold open whose session
  stands at or below that generation ends `stale-session` with no device write, as it does over two roots of one
  format ID, and the bring-up holds; [step 3](#step-3-open-the-section-of-the-check) routes that label. Every
  other nominal pair of two format IDs ends a cold open and a warm one alike, `format-mismatch` under no label or
  any label. The holds that remain are a root of another ID whose
  generation and root sequence tie the label's root or stand higher, a pair in which neither root carries the
  label's ID, a pending label, whatever the order of the two roots, and a record with no label; an unreadable
  slot or a slot with no valid root beside a root of another ID keeps the outcome the items above state. For
  the pairs that hold, the validation compares the two roots' IDs with each other ahead of the label's
  comparison, so under a label one of the two roots can carry the label's ID, or neither. The entry reads the same for the three causes, so the
  code alone proves neither the device's identity nor a change of unit: retain the medium and the record and
  escalate to `{escalation_owner}` with the owner entry, the shard record item, the device's persistence unit
  where read and, as [step M1](#step-m1-recognise-the-refusal) asks for this label on a shard of shared reach,
  the `build.digest` of the last host report in which an entry read `serving` for the volume, which names the last observed serving tenure as that step states. That digest is of
  the build that sealed the report, the host agent's, which can be another build than the one the owner of the
  entry runs: it names the build that last served the volume only where evidence binds that owner's incarnation
  to the digest of its executable and step M1's check shows that digest equal to the report's, and the read of such evidence, the incarnation's launch record, reads
  `TBD - BLOCKS EXECUTION`, so record the last serving build's digest as unread and say so in the escalation.
  A device's persistence readings are read as step M1 says. A read of
  the root area that fails ends the open `slot-unreadable` and proves neither. The one open that goes on past such a
  read is a warm open whose read nominal slot holds a valid root of the label's ID beside an unread nominal slot,
  where the bytes read clear each other layout's position in one of two ways: its returned first piece rules out a
  root by the magic, the recorded unit or the other layout's version, or its slot, returned whole, fails
  verification; on an atomic area, with an unread nominal slot only a unit of 16,384 bytes allows that. On a sealed
  area a warm start goes on past an unread nominal slot beside the label's root, also where that slot holds another
  ID's root at or above it. A whole candidate of the same
  check that verifies ends the open with its typed refusal ahead of an unread position.
- `entries.metadata` `blank-device` (`MetadataOutcome::BlankDevice`): the record holds a committed label and
  every byte of both slots reads zero (a slot of another version or layout reads its own validation code, and a
  damaged slot reads `slot-unreadable`; on a sealed area
  the warm and the cold open read each longer layout's slot B first, and a whole root there reads its own
  validation code; on an atomic area they read the rest of the root area first, and a verified root at another
  layout's position reads `other-device` or `format-mismatch` as above). For a range above the first of a split drive whose own two slots were read and hold no root, the code also stands where the drive's first two slots read zero and the first range's label is committed, whatever bytes the range's own slots hold. In each other case the open read zeros alone, which a zeroing of the recorded device also
  leaves, so the label proves no physical loss and names no device as gone or wiped. Retain both root slots and
  the record, and escalate to `{escalation_owner}` with the owner entry and the shard record item, as the item
  above states. The parked entry of either label is evidence of a lost disk: in a build whose gate is open the zone
  loop starts a new generation on it, and no shipped build is one
  ([RB-retirement](RB-retirement.md#a-single-reach-shard)).

A new device that a provider hands out can end the open `slot-unreadable` in place of `blank-device`. The first bytes
of such a device read zero and the rest read as random bytes: 16,384 bytes on the local NVMe disks and 4,096 bytes on
the network volumes that were read for the row UNWRITTEN-BYTES of
[the storage assumptions](../../storage-assumptions.md). So under a committed label the open ends `blank-device` on such
a local disk at a root slot of 4,096 or 8,192 bytes, and `slot-unreadable` on it at a longer slot and on such a volume
at every slot length. The stop and start of an instance hands it another local disk. `slot-unreadable` is no evidence
of another device: a damaged slot of the recorded one reads the same, and the shard waits for a person.

**The way back to the recorded device.** That device opens again behind its bind under the recorded volume. The way
takes four acts in this order: the stop of the process where it parks, the release of the present bind, the bind of the
recorded disk, and the start, which raises `E`. A process parked on `other-device` or `blank-device` keeps the owner
lock that a bind takes. Behind `slot-unreadable` the process has ended. Each of the four acts reads
`TBD - BLOCKS EXECUTION`: no step names its command, its approval and its target proof. Until one does, retain the disks
and the record and escalate to `{escalation_owner}`. The proofs that such a step has to take:

- the parked entry stands at the record's `(g, 2E)` on a fresh report, and the process that is stopped published it;
- the disk that is bound is the recorded one by a source other than the host's mappings file, which names the disk that
  was bound last;
- the shard record, read right ahead of the bind, still names this generation. Behind the shard write of a replacement
  the recorded device is refused while its roots stand, and what it kept is never served again;
- no supervisor starts an owner of the shard between the stop and the end of the bind, and an act whose outcome is
  unknown is read and settled ahead of a repeat and ahead of the start.

Under a committed label the zone loop, in a build whose gate is open, waits `stopped_dwell_us`, 300 s by default,
from its first survey that reads the parked entry at this attempt. A report of the owner without that entry, a raised
attempt and a new loop start the time again. Under a pending label or none it does not wait.

**Where the recorded local disk is gone** (`Reach::Instance`), two ways lead on: a person ends the instance that the
shard record names, or zeroes the root area of the new disk. Each is of effect
`IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED`: `{escalation_owner}` decides it, and `{approver}`, a person
other than the requester, reads the same proofs and agrees. In a build whose gate is closed, as every shipped one is
([RB-retirement](RB-retirement.md#a-single-reach-shard) says how to read it), neither way can be taken, and both read
`TBD - BLOCKS EXECUTION`: no loop acts on the evidence, and the row of an ended instance leaves the listing first. In
a build whose gate is open the first way ends with the zone loop's own move, behind the same proofs: the loop reads
the ended instance and replaces the disk
([RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk) watches it). The
second way reads `TBD - BLOCKS EXECUTION` in every build, since the zeroing has no command and the proof that the disk
is new has no source. An entry that reads `other-device` or `blank-device` needs neither way, since it is the evidence
as it stands.

Three proofs that the recorded disk is on the instance no more stand ahead of both ways, and each is read again right
ahead of the act. With one of them missing, unread or failed, end nothing and zero nothing:

- **The instance.** The disks that are read are those of the instance in the `binding:` line of
  `kestrike-record 'shard#<shard>'`, shown by the instance ID that the machine itself states. A record with no binding
  names no instance. An instance that cannot be reached is a failed proof and no disk that is gone.
- **Each local disk.** The list counts each NVMe controller of that instance by its PCI function: one on the kernel's
  `nvme` driver, one on `vfio-pci` under this owner's state directory or another's, and one on no driver. A disk that is
  bound to `vfio-pci` has no entry in `/sys/class/nvme`, so that directory alone leaves out the recorded disk where it
  is bound. A controller with no proven serial fails the proof.
- **The recorded serial.** The serial of each disk on that list, read with its padding taken off, differs from the
  serial that the host's mappings file held while the shard last served, by a copy taken then. The file as it stands
  names the disk that was bound last, so behind a wrong bind it names the wrong disk, and the shard record holds no
  serial. No step takes that copy yet (`TBD - BLOCKS EXECUTION`), so this proof is missing in every build.

One reading stands in place of the three, for the first way alone: the provider's listing shows the instance as
`stopped`. The provider documents that a stop erases the instance's own disks, so the recorded disk's data is gone
already. A host that is silent or whose processes are stopped gives no such reading.

1. The end of the instance takes every process and every local disk of it along, so first prove that nothing else
   needs it. A full scan of the shard records, as
   [RB-orphan-cleanup step 2](RB-orphan-cleanup.md#step-2-prove-the-target-by-the-stores-records) makes it, shows no
   other shard whose `binding:` names the instance or whose owner, standby or spare host is its host. The zone's
   census reserves no slot on that host, no volume record and no pending receipt names it for an attach, and no other
   workload runs there. A record that cannot be read fails the proof, and the scan is made again right ahead of the
   act. The loop gives a new role to a host that reads `Live` alone, and the host of a stopped instance does not. No
   command keeps a new role off the host of a running instance between that scan and the act, so there this proof is
   missing. Where a proof fails, end nothing and escalate to `{escalation_owner}` with the records.
   Read `holds.warm_up` and `complete.instances` of the zone's document as well: while the first reads true or the second
   false the loop writes no mark, and the row of the ended instance can leave the listing first, so end nothing until
   both read well. The act is the provider's call `TerminateInstances` on that one instance ID, made under
   `{instance_control}`. It has passed once the read of [step I1](#step-i1-read-the-owners-instance) prints the
   instance as `terminated`.
   Behind the act the instance's `terminated` row is evidence by itself that the tenure is lost, whatever the new disk
   holds, and it counts on a whole and timely listing of a loop that surveys at that time. A stopped instance is none.
   The row leaves the listing within about an hour. A loop that acts writes the receipt's mark while the row stands,
   and the mark outlasts the row; an instance whose row left with no mark written leaves no evidence, and its shard
   goes to `{escalation_owner}`.
2. The zeroing takes the new disk ahead of its bind under the recorded volume. The area is the device's first 32,768
   bytes, which hold the root slots of every layout of this build. The next open then ends `blank-device`, and the
   owner's parked entry is the evidence. A zeroing of the recorded disk destroys the only copy of the objects the shard
   kept, and a zeroing of another shard's disk destroys that shard's. So first prove that the disk is new: a record of
   its hand-out to this instance names its serial, no shard, mappings file or other workload holds it, and one open
   device is held from the check to the write. The bytes prove none of that, since a damaged root whose first bytes are
   lost reads as the random bytes of a new disk. They can only forbid the act: zero nothing over an area with a byte
   other than zero in its first 16,384, with a later root slot that starts with the root magic, or with a read that
   fails.

Neither way is for a shard of `Reach::Attached`. A network volume states its volume ID as its serial, so no new volume
stands under the recorded name. Its owner's parked entry counts only from a live host, and beside an ended instance
the loss counts only while the volume reads `error`: an instance that is ended there can take away the evidence that
stands. An attached volume that was deleted stays out of every listing, so neither form gives evidence for it. Escalate
such a shard to `{escalation_owner}` with the owner entry, the shard record item and the volume's state.

A first format under a pending label or under none takes a device whose slots hold no root, whatever other bytes they
hold.

A handoff, fresh-host, wait-for-enrollment or exit B step of a failover runbook is for a shard of
shared reach and stops on a shard whose record states single reach (`Reach::Instance` or `Reach::Attached`): such a
shard has no standby and no spare, and its device is bound
by the record's label. A replacement step for a shard of shared reach sends such a shard to
[RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk), since the zone loop,
in a build whose gate is open, replaces its disk by steps of its own. At each of the others stop. Escalate to `{escalation_owner}` with the shard row and the shard record's reach and label,
read from the shard record: `kestrike-record 'shard#<shard>'` prints them in its `reach:` and `label:` lines
([reading a store record](README.md#reading-a-store-record)).

A pending label write that the store refused or left unanswered ends the bring-up held before any device write,
and the entry reads `entries.metadata` `unformatted`. A commit that the store refused or left unanswered ends it
held behind both persisted RESET roots, with no further device write, replay or fill, and the entry reads
`entries.metadata` `open`. In both, `entries.phase` reads held and the next incarnation decides again from the
record and the roots with no operator act.

An open that goes on rests on two readings of each block that showed it no root. So does an open that ends
`other-device` or `blank-device` under a committed label: either name rests on blocks that showed the open no root
of the label, so the open reads each such block a second time before it takes the name, at most eight further
reads of one block each, and one read that returns other bytes with success ends it `slot-unreadable`. A cold open that would format
or reset, a warm open whose nominal pair a committed label admits, and the cold answer behind a refused load
each read such a block a second time: a nominal slot's block that decoded no valid root, and each block read at
another position (`again` and `read_again` in `storage/volume/metadata.rs`). A block that two reads of the same open already returned with the
same bytes is read no further time, and a nominal block that holds a valid root is read once. Where a second
read fails, or returns bytes whose crc32c differs from an earlier read's of the same block, the open ends
`MetadataOutcome::SlotUnreadable { slot }`, at slot A for a block of slot A and at slot B for every other block,
with no write to the device and no write of the record's label: the entry reads `entries.metadata`
`slot-unreadable` and `entries.phase` held, and the next incarnation reads the blocks anew with no operator act.
Behind a refused load the differing read stores no cold answer, so the record keeps its checkpoint. Two readings
that return the same wrong bytes pass this check. A record whose pending label already names another ID than its
device's roots carry reads `other-device` or `format-mismatch` as the items above state, and this runbook holds
no step that repairs it. An open that ends with another refusal reads each block once. Under a record of shared reach
on an atomic area an open looks at no other position: a cold open that would format or reset reads a second
time each nominal slot that decoded no valid root, a warm load reads each slot once, and the second readings
stand ahead of a true cold answer alone, as the cold fallback's item on the root decision states. So a volume
that was formatted under another unit, whose slot A is gone and whose slot B stands at that unit's place, reads
as a new volume under such a record. On an atomic area whose unit is 4,096 bytes the bring-up formats it, with
the old slot B left where it stood; on a sealed area the acquisition's look passes it in two reads and writes
the activation unit, and the bring-up, which reads the slot B places of the longer layouts, ends
`format-mismatch` with no write. A zeroing of the volume's first 262,144 bytes takes the first block of slot B
of every layout whose unit is below 262,144 bytes, so no root stands there behind it. A slot whose
read failed at a warm open is unread, and the warm gate's rule for an unread slot decides it as before.

A first format and a cold reset over a valid root read the delta region of the layout the attach bound twice ahead of
their root writes (`stage_survey` in `storage/volume/metadata.rs`), in commands of the maintenance buffer's length,
of which an owner keeps up to sixteen at the device (`survey_reads` in the same file). Over 16,387 delta blocks, the
least of an EBS volume of 4,096 keys or more, those are 257 reads of up to 262,144 bytes,
67,121,152 bytes, for each of the two readings. Over 65,539, the least of a local volume of 16,384 keys or more, they are
1,025 such reads on a rotating disk and 2,049 of up to 131,072 bytes on an NVMe device, 268,447,744 bytes for each.
The second reading
runs only where the first found no unit to zero, and the roots are written only where neither did. Two readings
whose commands both complete over other bytes than such a unit holds find none: the roots are written, the
block stands, and a reader of the start's session takes it. That takes a shard record made anew over the
volume its earlier record used, which issues the earlier sessions again, and two such reads of one command
in one start. A unit is zeroed only where it holds a
delta block of the shard, in either key form, at or above the start's session, or where its read failed, so a new
device and a cold reset under a record whose sessions only rose write nothing there. A read of the second reading
that completes and finds such a unit where the first reading found none counts as a failed read does, in the
count the owner's entry reports as `entries.read_errors`, the signal of the row `read-failed` of
[RB-route-device](RB-route-device.md). A start that zeroed a unit
reads the region once more behind its zeros and writes no root. Where that reading finds no such unit the incarnation ends
`Rerun::Cleared` (`host/exit.rs`), which reports the one label of every rerun, and the next incarnation
reads the region twice again and formats or resets with no operator act. A volume whose starts end so more than once in
a row has a device fault: escalate to `{escalation_owner}`. Where a zeroed unit reads back as such a
block, or a read of the region fails again, the open ends `MetadataOutcome::MetadataFailed` with no root written
and the bring-up holds; [step 3](#step-3-open-the-section-of-the-check) routes that label. An authority that
binds no layout, as the soak's, reads and zeros no unit of the region.

## A single-reach shard whose host does not answer

A shard row reads the state `LossUnconfirmed` beside a shard record whose `reach:` line reads `instance` or `attached`. A row
of that state whose blocker reads `OwnerRetired` names an owner that the directory lists `retired`, which the table of
[RB-shard-unserved](RB-shard-unserved.md) step 2 routes; the rest of this section reads a row whose blocker reads `LossUnconfirmed`. The
owner's host alone reaches the device of such a shard, so no standby takes the shard over, and the loop plans no step
and writes nothing for it while the row reads so. Outside its warm-up the loop gives the shard this state while the
owner's host does not answer: the loop has seen no report advance of that host, or the last one is older than the
fresh window (`report_period_us` times `fresh_periods` of `{config}`; `assess` in `failover/zone_loop/plan.rs`). The
reconciler service of this tree installs no source of host reports, so no host answers it. Its warm-up stays on for a
run whose every admitted directory listed a host in the zone, and no row of such a run reads so for a host. A run
that admitted a directory with no host in the zone leaves its warm-up at the settle time, the larger of
`attach_settle_us` and twice `report_period_us`, 30 s at the default times,
or at the later tick by which each other source has read as the hold asks,
and keeps it off under a later directory that lists hosts ([RB-route-control-plane](RB-route-control-plane.md)).
From that tick each shard of single reach reads `LossUnconfirmed`, with the class `Blocked`, for the rest of the
run, over a sound host and a sound device as well, wherever its volume's health and its replacement give it no
other state. The row then says nothing of the host or of the device: the Deviation of step I1 reads that run.
A host with a fresh report has just answered and gives its shard no such reading, whatever the
provider's listing says of the instance. The state says that the loop cannot tell whether the device is lost, and it
never says that the device is lost. The evidence of a lost tenure
([RB-retirement](RB-retirement.md#a-single-reach-shard)), and a receipt whose mark reads as the shard record does,
stand ahead of it: with either the row reads `Replacing`, `ReplacementHeld` or `ReplacementExhausted`, and
[RB-correlated-hold](RB-correlated-hold.md#a-lost-disk-that-one-host-reaches) takes it. `shard-blocked` tickets the
shard after three reports. The same state stands for a lost active volume whose loss the loop has not confirmed; the
Deviation of step I1 tells the two apart.

### Step I1: Read the owner's instance

- **Effect:** READ-ONLY
- **Precondition:** a shard record whose `reach:` line reads `instance` or `attached`
  (`kestrike-record 'shard#<shard>'`, [reading a store record](README.md#reading-a-store-record)); and a shard row
  whose `state` reads `LossUnconfirmed`, or a step of a runbook that sent the shard here for its owner's host or
  instance.
- **Target proof:** the record's `owner:` line names the host, and its `binding:` line names the instance of that
  owner's last bump. With `binding: none` and `attempts: 0`, take the instance from the one `event:` line of the active
  volume's record (`kestrike-record 'volume#<volume id>'`). A record that gives no instance by either line takes the
  last line of the table.
- **Action:** on the reconciler service of this tree, read `holds.warm_up` of the row's document first. Where it
  reads false, read the instance all the same: the line of `running` and `pending` says nothing of the host, and a
  row on that line goes by the Deviation's sentences on a run that left its warm-up. Every other line holds, since
  it rests on the provider's answer. In every case read the state of that instance from the provider:
  `aws ec2 describe-instances --profile {ec2_read_profile} --region {region} --instance-ids <instance id> --query 'Reservations[].Instances[].{id:InstanceId,state:State.Name,launch:LaunchTime}'`.
  Take the line of the table below that fits the answer. The step changes nothing: an act on an instance that the
  table names is no act of this step. [RB-retirement](RB-retirement.md#a-single-reach-shard) says how to read whether
  the gate of the running build is open; in every shipped build it is closed.

  | The instance reads | What it means, and what the loop does | What to do |
  | --- | --- | --- |
  | `running`, `pending` | The host is cut off or its agent is silent. Its device may be whole, and it may still answer clients. The loop does nothing, for however long the silence lasts. | No standby takes this shard over, so the host's return is the way back. Escalate to `{escalation_owner}` for the repair of the host's network or its agent, with the shard record and this reading. End no instance on silence. On `Instance`, a `launch` time later than the last report of the host says that the instance was stopped and started: its disk is another one, and the owner's entry goes by [a single-reach device](#a-single-reach-device-that-is-not-the-recorded-one) once the host reports. |
  | `stopping`, `shutting-down` | The end is not complete. The loop does nothing. | Read again until it reads `stopped` or `terminated`. |
  | `stopped` | A stopped instance can start again, so the loop does nothing, for however long it stands. A stop erases the instance's own disk and leaves an attached volume whole. An instance with an EBS root volume whose host failed ends in this state too. | On `Instance`: decide the end of the instance by the first way of [a single-reach device](#a-single-reach-device-that-is-not-the-recorded-one), under its checks and its approvals; the ended instance is then the next line. In a build whose gate is closed that way is blocked: escalate to `{escalation_owner}` with the shard record and this reading. Do not start the instance: it comes back with another disk, and the first way then asks for a serial that no step keeps yet. One that was started already is the line of `running`. On `Attached`: the start of the instance is the way back. Escalate to `{escalation_owner}` for it, with the shard record and this reading, and with each shard of shared reach that the host handed off to an owner that has not completed, which holds the start ([RB-handoff](RB-handoff.md) step 4), since a shard of `Instance` reach on the same instance would come back on another disk. |
  | `terminated` | The instance never runs again. On `Instance` the only copy is gone. In a build whose gate is open the loop writes the mark on the first tick outside the warm-up hold whose whole and timely listing shows this line, and replaces the disk; the mark stays once the line has left the listing. On `Attached` an ended instance by itself is no evidence, since the volume can be whole. | On `Instance`: no act starts or speeds the replacement. The shard's row reads `Replacing`: watch it by [RB-correlated-hold step L1](RB-correlated-hold.md#step-l1-watch-the-replacement-on-a-listed-disk). A row that reads neither `Replacing` nor `ReplacementHeld` on two documents in a row whose `complete.instances` reads true: escalate to `{escalation_owner}` at once, since the listing drops this line. In a build whose gate is closed nothing moves: escalate to `{escalation_owner}` with the shard row, the shard record and this reading with its time. On `Attached`: escalate the same way, since no shipped build moves the volume to another host. |
  | no row, or `InvalidInstanceID.NotFound` | The provider states of `DescribeInstances` that a recently terminated instance might appear in its results for an interval that is usually less than one hour. Of the loop's own call, `DescribeInstanceStatus` for every state, it states no interval, and no figure of ours stands beside its words: no run of this tree has read an ended instance until its row left. A listing can also miss a row. By itself this proves nothing. The loop goes on where the receipt carries the mark: the `judged:` line of `kestrike-record 'replacement#<shard>'` reads as the shard record does, by the comparison of [RB-correlated-hold step 2](RB-correlated-hold.md#step-2-read-the-held-receipt). With no such mark it does nothing. | With the mark: watch it as in the line of `terminated`. With none: escalate to `{escalation_owner}` with the shard record, the receipt or its `no item:` line, and the last state that anyone read. No act of a person moves this shard. |

- **Expected invariant:** one line fits, and the shard record keeps naming the owner while the row stands.
- **Timeout:** none.
- **Deviation:** the read fails with another error than `InvalidInstanceID.NotFound`: take nothing from it and read
  again.
  A run that left its warm-up, which `holds.warm_up` false shows on the reconciler service of this tree:
  this service leaves its warm-up only behind a tick whose directory listed
  no host in the zone, and each shard of single reach then reads `LossUnconfirmed` until the service starts again,
  wherever its volume's health and its replacement give it no other state. The line of `running` and `pending` does
  not apply to such a row: the row shows nothing of the host and nothing of the device, either way. Every other line
  of the table applies to it and gives its act. `shard-blocked` has stood since the
  third status of the run that held such a row and fires for no shard that blocks behind it: a row that turns
  `VolumeImpaired`
  raises no firing, so read the zone's rows at each read of the document. On a row of reach `attached`, read the
  state and status of the active volume as [RB-correlated-hold](RB-correlated-hold.md) step 1 does: a volume in
  state `error` is recorded and goes to [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone). No volume
  listing shows a disk of reach `instance`: the instance's state is the one sign of it, so on the line of `running`
  and `pending` record its health as unread. Record each row with the document's `holds` and
  `complete`, and escalate to `{escalation_owner}` with them as a run that left its warm-up. A start of the unit
  over a directory that lists a host of the zone puts the hold back, and the rows then read `Protected`, or
  `Initial` at `E = 0`. No step of
  the runbooks starts a running unit for it: name that start in the escalation. The rest of this
  Deviation is for a service that reads host reports.
  The row can stand for the active volume's
  unconfirmed loss in place of a silent host. Tell the two by the owner's own report
  ([reading a host report](README.md#reading-a-host-report)): where the owner's host still seals reports and the last
  one is no older than the fresh window, the host answers and the row stands for the volume. Open
  [a volume lost alone](RB-correlated-hold.md#a-volume-lost-alone). Where the report is older, or none is there, the
  table above holds. Where the report cannot be read, read the active volume's state and status as
  [RB-correlated-hold](RB-correlated-hold.md) step 1 does: a volume in state `error` can hold the row at this state
  whether or not the host answers, so record it and open that section beside the table, and a volume in another state
  leaves the silent host as the cause. The counts under `verdicts` tell neither: they sum the zone's hosts, and one
  other host that reads unknown raises them. The row reads `Protected`, or `Initial` at `E = 0`: the host answers
  again. Record the row and end the shard's pass. The row reads a replacement state: the evidence stands, and the row
  goes by [step 1](#step-1-find-the-blocked-shard).
- **Retry or reconcile:** read the next document and the instance again.
- **Rollback or roll-forward:** none.
- **Evidence:** the row with its document's `tick`, the shard record, the provider's answer, and the owner's last report
  or the volume's state and status.

## A record read failed or a host-local refusal

The host-local refusals of this section are a shard's of shared reach. On a shard of single reach each one that parks
has an entry, which [a single-reach sequence that refused](#a-single-reach-sequence-that-refused) reads, and an
unreadable record reruns with none.

`Check::Records`, `Check::Fresh` and an unreadable host-local record end the process `Rerun::Records`; the other
host-local refusals (`Local::Absent`, `Invalid`, `Binding`, `Unenrolled`, `Altered`, `Ended`) park it. None asks
for a retirement or holds (HOST-LOSS-KEEPS-VOLUME). Use a kept `open` line to choose a cause only if it passes the
line check below. If a complete, unjoined `open` line kept from this owner and boot reads
`refused restart::Check::Local local=Unreadable` after the volume and incarnation of this shared-reach restart, go to
the `Local::Unreadable` paragraph below. For a failed store read (`Check::Records`), follow
[RB-store-degraded](RB-store-degraded.md) under its entry conditions and exclusions. If no store route applies to that
failed read, escalate to `{escalation_owner}` with the evidence already read. If you have only `Rerun::Records`, do
not choose a cause from the exit alone; use step 2 and, for a silent owner, its Deviation. For `Check::Fresh`, let the
next incarnation read its role again; return to step 2 on the next report. `Check::Reach` ends the process
`Rerun::Records` too and reads `records` with no store label: the restart or the fresh acquisition of a shared record
read a shard record of single reach (`Reach::Instance` or `Reach::Attached`), and the next incarnation reads its role
and the record's reach again. A standby's entry reads `records` with no store label as well, with kind `takeover` and
`next` `stop`, where its takeover compared the host's plan with the shard record and the volume record of its first
step and refused (`takeover::Check::Unvetted`): the shard record's reach or the volume record's layout differs from
the plan's (`Plan::vet`, module `host::plan`). That takeover wrote nothing and issued no device command, so the shard
record names the owner it named before. While the records still differ, the standby's process ends as a fault at the
next role read that would start a takeover, and at a role read that would enroll its pair, with the text
`incarnation: the caller's vetting step refused the records of the role read` and both values behind it; for a layout the text ends with the `keys_max` that plans the recorded one, or says that none does. Read the
shard record's `reach:` line and the volume record's `layout` line
([reading a store record](README.md#reading-a-store-record)) and escalate to `{escalation_owner}` with the entry and
both lines. Where the text names a `keys_max`, the host's owner file takes that key as [RB-activation step 3](RB-activation.md#step-3-every-host-runs-on-storage-with-no-sequence-arena) states the change; the repair of a host whose configuration plans another reach, or a layout that no `keys_max` plans, is
`TBD - BLOCKS EXECUTION`. `Check::PastLimit` has the class `records` with no store label as well, and its owner
process parks: the shard record's cut or a suffix end lies more than one past the last LSN of the build that read
it. A build of this revision ends its journal at `2^48 - 2`, one below the highest cut or suffix end its decoder
admits, so its sequences end on this check over no stored record. Under a build whose journal ends at `2^32 - 2`
the record's cut or a suffix end lies past `2^32 - 1`, and the
record is stored in format 5, 6 or 7 (`kestrike-record 'shard#<shard>'` prints that number in its `format:` line,
[reading a store record](README.md#reading-a-store-record)). On a shard of shared reach this parked owner keeps the
empty entry field of the status it published at its start, so no owner report entry carries this refusal. On a
shard of single reach its entry reads check `records` with `next` `stop`, as the refusal of a device that does not
fit the record does ([both causes](#a-single-reach-sequence-that-refused)), where that build publishes the parked
refusals of single reach, and it has none under an earlier build. On each, identify the shard by its stored
format. The restart and the fresh acquisition of such a build refuse such a record before any write and any device
command, a single-reach sequence as `SingleReachCheck::PastLimit`, and each rerun parks again; a nominated standby's
takeover refuses it the same way and stays in its wait. The width refusal ends under an artifact that writes shard
formats 5 to 7, as a build of this revision does, and the act that starts the parked owner under it is `TBD - BLOCKS EXECUTION`
([RB-rollback](RB-rollback.md) states the park). `Local::Ended` on a planned transfer's target is the transfer to an
ended target: the named owner parks and a third host recovers the shard through a fresh attach (`need-fresh`
and `owner-attach-ended`, read in the recovery and standby-capacity guides). A waiting standby runs the takeover's check of its host-local record once in each view period whose role read answers
(`stand_by` in `host/recover.rs` calls `bound` of `failover/restart.rs`, the takeover's second step). A period whose role read fails completes no check and leaves the count as it
stands. A period that takes a nomination publishes ahead of its check, so its own refusal shows at a later publication that still sees three or more: a check that passes ahead of it sets the count to 0. Where a publication sees three or more completed checks in a row refused, its entry reads `entries.role` `unrecorded` beside `entries.recovery.kind`
`takeover`, `entries.recovery.outcome` `refused`, `entries.recovery.check` `local` and `entries.recovery.next`
`stop`, with `entries.tenure` null. The zone loop reads that entry as the host's statement that its takeover will
refuse. Beside an owner whose host reads live, whatever the owner's report reads of `health`, it reads the standby
silent on the survey that accepts the report, as the `standby-silent` row states
([RB-route-standby-capacity](RB-route-standby-capacity.md)), and, where another host passes its candidate rules,
names another standby, with no act of a person. Where the owner's host reads lost, unknown or in conflict the loop
reads no standby silent, each nomination of that standby is refused at its local check, and once that owner
serves no longer the shard has no owner, `shard-unserved` pages for it at its own bound
([RB-shard-unserved](RB-shard-unserved.md)), and its row can read `Protected`. Beside a lost owner that row can
carry the blocker `StandbyStalled`, and the loop can name another host for the standby's place under the
conditions of [the loop names another host](#the-loop-names-another-host-for-the-standbys-place). Beside an owner
whose host reads unknown or in conflict it names none. Read such a shard by the ownership guide
([RB-route-ownership](RB-route-ownership.md)) and escalate to `{escalation_owner}` with the entry. The host keeps
its attach of the volume and its enrolled pair. While its report states the refusal the plan gives it no
reservation and no designation for that shard, and a census entry that names it goes to another host.

Repairing a host-local record:
`TBD - BLOCKS EXECUTION`. Retain the volume. Do not wait for an owner entry: a parked host-local refusal supplies
none. Escalate to `{escalation_owner}` with the evidence already read, which the last sentences of the
`Local::Unreadable` paragraph below list.

The repair of a host-local record is blocked for the code's reason: the code holds no act that repairs one. One
function writes the record, inside an enrollment
(`OwnerLock::persist_standby` in `bind/authority.rs`, and the fresh acquisition's `persist`), and a waiting host
enrolls only a live attach that holds no enrolled pair (`stand_by`), so the record of an attach whose pair is
enrolled is written no more. A new record follows only the end of that attach and a new attach of the host,
whose enrollment writes a record under the new attach's key. The plan ends the attach of a host that the shard record names
neither owner nor standby in three cases: the host reads lost, the directory lists it `draining` or `retired`,
or a start on a full volume needs the place (`Zone::ends` and `Zone::crowded` in `failover/zone_loop/plan.rs`).
The read ahead of any of them is the shard record: `kestrike-record 'shard#<shard>'` prints another host in its
`standby:` line ([reading a store record](README.md#reading-a-store-record)), so the role has moved. The one step
of a runbook that reaches such an end is the drain of [RB-handoff](RB-handoff.md#step-5-drain-a-host), whose own
precondition reads `TBD - BLOCKS EXECUTION`.

On a shared-reach restart, `Local::Unreadable` is a failure of the host-local read, not of a store read.
Of the eight `restart::Local` variants, this is the one that ends `Rerun::Records`. The command that shows an
incarnation's `open` line is a lab build's alone. Where the owner runs under `kestrike-owner supervise`, as the
unit `kestrike-owner@.service` starts it, run `cat <state>/open` on the owner's host as the owner's user, with
`<state>` the directory that the `state` line of the volume's configuration file names, and
`kestrike-owner status --config <file>` on that file beside it. Over a mappings record of format 4 the file stays absent:
a lab `run` ends at its claim of the mapped device, ahead of every open, since that record holds no mark of the
function that the bind moved. A bind of this build writes format 5, which holds it
([RB-bind-volume](RB-bind-volume.md)); the `format=` line of the state
directory's `mappings` file names the format. The supervisor writes each open line that a
child of that state directory prints into the open file, whole, in place of the line before it, and into no
other place: its record, which `status` prints, takes a child's other lines, and the unit's journal takes the
child's standard error. So the file holds one line, the newest, and an incarnation's line stands there until
the next start's child prints its own. Read `status`, the file, and `status` again. `status` prints the newest start
and the newest end, each with its volume, its `incarnation=` and its `at_us=`. The newest start is the last one on
record and no proof that it runs. The file's line is the ended incarnation's where its volume and its `incarnation=`
are the `end` line's and the second `status` prints that same `end` line, and the newest start's own where they are
the `start` line's. The match
ties the line to an incarnation of the supervisor's record and to no report entry, which names no incarnation.

The match shows no boot. The record and the file outlive a reboot, and an incarnation number is a reading of its own
boot's clock, so behind a reboot the last end and its line still match while the new child has printed nothing. No
program of this tree prints the boot of a line of either file. Hold the times against the host's uptime, which
`cat /proc/uptime` prints first, in seconds: `at_us=` counts microseconds of the same clock. A `start` or an `end`
line whose `at_us=` is above the uptime is of an earlier boot. So is an `end` line whose `at_us=` is above that of a
`start` line of another incarnation, since the record takes that start behind that end. With neither, the line's boot
is unknown and the line can be an earlier run's: say so wherever you use it. A line of an earlier boot is an earlier
run's and says nothing of the present hold.

An `end` line is a held end's where it reads `exit=4`. `label=` proves none: behind `exit=1`, `exit=2` and `exit=10` it
repeats the label of the end before. Behind `exit=2` and `exit=10` no incarnation ran. Behind three others a held
incarnation can have printed its line first: `exit=1`, where the host may run without an IOMMU and the start's files
under its hugepage pool could not be removed; `exit=8`, where a line of the run was not written whole; and `exit=9`,
where the run's store cycle ended. Behind these three a whole refused line whose `incarnation=`, volume and boot are
those of that `end` is read as a held end's line is. The status by itself proves no hold.

Every other reading leaves the line of the incarnation
under check unread: a line of another incarnation or volume, which a later child printed over it, or an earlier
child where the incarnation under check printed none;
`No such file or directory`, where no child of that state directory has printed an open line; and a file with
no line, which a `reset` of the state directory leaves. For an owner under any other starter, and for the line
of an incarnation behind which a later child printed its own, the command reads `TBD - BLOCKS EXECUTION`: no
build keeps those lines. The supervisor takes a child's line through its line feed and cuts it at 4,096 bytes,
so the open file is a capture of one whole write where it holds exactly one line with its line feed, shorter
than that, in the form below from its first byte. Use a kept
`open volume=<id> incarnation=<n> refused <cause>` line only if the capture shows one whole write by the incarnation
driver through its final line feed, not a fragment joined to another write. Match the source of the capture to the
owner host and the boot of this restart; an unknown boot is no match. Match `<id>` and `<n>` to this restart's
volume and incarnation. The number orders that volume's runs only within that host boot. If no line passes all these
checks, treat the line as unread.
Escalate that case to `{escalation_owner}` with the evidence already read, without the line. On a matching line,
`refused restart::Check::Local local=Unreadable` identifies the host-local read failure. On that match, retain the
volume and escalate to `{escalation_owner}` with the line and the other evidence listed below. With the owner lock as
the source, the line does not distinguish these three failures:

- The state directory fails its checks: the held directory must pass the local-filesystem and volatility
  checks, belong to the process's user with permission bits `0700`, and still be the directory named by the checked path.
- The local record file fails its lookup or read under the private-file rule: a regular file of that user
  with permission bits `0600`, at most one sector long. A lookup that finds the record absent gives `Absent` instead;
  bytes that are read but fail to decode give `Invalid`.
- After the local record decodes, the refusal marker cannot be checked: its lookup fails for a reason other
  than absence, its private-file read or decode fails, or it names a different binding or key incarnation.

This refusal ends the restart before a tenure. This end supplies no report entry. For the escalation above, send
the shard-record read, the owner's host report if read, and this incarnation's refused `open` line if it passes the
line check above.

## A fresh acquisition that refused with no retirement request

`fresh-refused` (ticket, this slug) opens this section for a shard of shared reach: step 3's table sends the
ticket's entry here behind its rows on a store that reads `unknown` and on a shard record of single reach. The
row fires on three consecutive reports of an entry that
reads `entries.recovery.kind` `fresh`, `entries.recovery.outcome` `refused` and `entries.recovery.next` `stop`,
so a refusal that a rerun cures inside three reports raises nothing; the three is an assumed number of the alarm
catalog. A report that reads the next attempt in flight, outcome `running`, or that omits the entry ends the run
of three, and the row counts again from the next refused report. The row reads the entry the report contract carries. A
fresh acquisition that refuses with no retirement request and reruns hands its host a final status in phase
`starting` with `entries.ended` `rerun`, whose entry carries the recovery part the refusal left
(`fresh_rerun_status` in `host/recover.rs`). The row counts that entry only where it reads
`entries.recovery.next` `stop`: a refusal that asks for a restart reads `restart` there and counts toward no run.
The supervisor that hands such a status to a host agent ships on no tree, so the row fires in no
deployment until a build seals the entry. On a shard whose record states single reach the row has a second cause,
a fresh acquisition that refused and parks: its parked status carries such an entry again in each status period
(`single_refused_status` in `host/incarnation.rs`), so the row fires on the third consecutive report, and step 3's
table sends that entry to [a single-reach sequence that refused](#a-single-reach-sequence-that-refused). A refusal whose store result is unknown reads
`entries.recovery.store` `unknown` beside these labels, and `unknown-recovery-write` pages on its first report:
[RB-unknown-write](RB-unknown-write.md) comes first for that entry, and this section follows it.

A fresh first acquisition's refusal never holds. Its bring-up after the acquisition can hold as every bring-up
can (`short_of_live` in `host/serve.rs`): that entry reads `entries.phase` held with no `entries.recovery.check`,
and step 3 routes it by its labels. A fresh acquisition that refuses with no flip request ends in one of four ways
(`fresh_exit` in `host/recover.rs`):

- `deposed` and `superseded` end the process `Deposed`. Read the shard record and the record of the volume it
  names active ([reading a store record](README.md#reading-a-store-record)). Where the shard record names
  another owner, another active volume or a later tenure of this host, a later tenure exists: stop once the owner that the record names passes [the serving check](README.md#the-serving-check), and where it does not within `{recovery_wait}`, return to step 1. Where the shard record still names this host at the refused tenure and the volume record names no shard, no later tenure exists: the sequence refuses a volume whose record names no shard (`judged_volume`
  in `failover/poll.rs`), a restart over the same records refuses the same way, and a serving owner whose poll
  reads such a record ends `Deposed` as well. The volume record's own field shows the second reading: its
  `shard:` line reads `none` where the record names no shard and the shard's number where it names one, and a
  record whose `format:` line reads 2 or 3 names none. Go to
  [RB-activation step 8](RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards): the naming
  of the record under its shard (`Reconciler::name_active`) is the one way out, and no production command
  reaches it on this tree, so escalate to `{escalation_owner}` with both decoded records. No shipped binary
  creates a shard's first records on this tree, so no deployment that shipped binaries made holds such a
  record, and one that reads so was made by another program. That step states the order that keeps a deployment
  clear of it: each active volume's record is named under its shard ahead of the install of a build that holds
  the refusal. Until the record is
  named the refusal recurs with no bound: the supervisor starts the process again behind every end, behind a
  backoff of 1 s that doubles to 8 s (EVERY-END-RESTARTS of `supervise::Core`), and each start ends
  `Deposed` again. No final status states it, since a refusal that ends `Deposed` hands over none
  (`fresh_rerun_status` in `host/recover.rs`), so `fresh-refused` cannot fire for it and no alarm row reads
  its cause. `shard-unserved` pages once nobody has served the shard for longer than the bound of
  [RB-shard-unserved](RB-shard-unserved.md), where the loop reads host reports, and names neither the shard nor
  the cause. The refusal shows in the owner unit's own output: the lab build's word `run` of `kestrike-owner` ends each such
  incarnation with one line on standard error, which reads `ended deposed: Deposed` behind the word's prefix,
  and with exit status 5, whose usage text names a later tenure for this cause as well. Under a supervisor the
  line repeats for each incarnation, 8 s or a little more apart once the backoff stands at its cap. The
  supervisor shell of this tree, which is compiled for tests and under the lab cfg alone, writes the same ends
  into the file `supervisor` of the volume's state directory as `end` lines that read `label=deposed`.
- `records` and `restart` end it `Rerun::Records`. A store outage is the usual cause of `records`: follow
  [RB-store-degraded](RB-store-degraded.md).
- A coverage refusal (`fence`, `fencing`, `unresolved-page`) follows the classes of
  [a coverage fencing refusal](#a-coverage-fencing-refusal): it parks for the classes that section lists, ends
  `Deposed` on a newer fence of an activated session, and ends `Rerun::Unactivated` otherwise. One of those
  parks stands ahead of the bump: a shard record whose `page_cap` is below the encoded empty page is refused by
  the record checks, and its entry reads `entries.recovery.check` `fencing` with `entries.recovery.next` `stop`.
  The record stays at `E = 0`, no device command and no host-local record precede the park, and the park is
  entered again at every start over that record, so `fresh-refused` fires on the third consecutive report of
  that entry. The act is the repair of `page_cap` in the shard record: `TBD - BLOCKS EXECUTION`; escalate to
  `{escalation_owner}` with the entry and the record's `page_cap`.
- Every other check ends the incarnation `Rerun::Unactivated`, and the next incarnation reads its role at the
  record's current `E`. A `retention` refusal takes the exit of the check it wraps.

  A `persist` that reads `entries.recovery.next` `stop` is such a check: a fault of the owner's host kept the start
  from its host-local record (`AdmissionError::reruns`), and the volume is untouched. Read
  the free space of the state directory's file system first. The incarnation's `open` line names the fault behind
  `refused fresh::Check::Persist error=`: `DurableWrite` with the entry, the failed step (`write`, `sync` or `rename`)
  and what the system said, with the file's path behind it, as in
  `DurableWrite(authority: write: No space left on device (os error 28)) file={state_dir}/authority`, or
  `Metadata(NoAnswer(...))` for an
  instance metadata service that gave no answer and `Metadata(Status(503))` for one that answered with that status, as `Metadata(Status(500))` is for a 500. [RB-retirement step 1](RB-retirement.md#step-1-confirm-the-request)
  gives the command that shows that line. The attempt sent no store write and no device command and asks for no
  retirement; ahead of each attempt the owner's stage resets and connects the host's own controller. The start runs again
  behind the supervisor's backoff, 8 s at the most, until the fault ends: once the host has space, or the service
  answers, the next start goes on with no operator act. Every other `persist` of a shard of shared reach reads `next`
  `flip` and parks, and [RB-retirement step 2](RB-retirement.md#step-2-read-the-cause) takes it: a state directory of
  the wrong mode or owner is one, which reads `error=StateDirectory`, since its check refuses ahead of the write.
  `DurableWrite(another entry at authority.tmp: write: ...)` is one as well: an entry this host's writes did not make
  stands at the name the write stages at, each start meets it again, and the write leaves it as it stood. So is every
  status of the metadata service but 500 and 503: a 501, a 502, a 504 and a 505 park the start as a 401 and a 404 do,
  though a 502 or a 504 can pass and says nothing of the volume. The lab build's owner opens a session for its one
  metadata read, so a 401 is no token that ran out there; a caller that keeps a session past its end parks on that 401,
  since the read itself takes no new token. A connection that the service closes ahead of a whole answer reads
  `Metadata(NotUnderstood(...))` and parks too.
  `fresh-refused` counts the entry only on three reports in a row, and a report finds a final status only while the
  agent's receipt of it is at most `STALE_US` (3 s) old, so a loop at the cap of the backoff can raise no ticket.
  `shard-unserved` pages once nobody has served the shard for longer than its bound: no start of the loop sets that
  clock back ([RB-shard-unserved](RB-shard-unserved.md)).

  A `confirm` that reads `entries.recovery.store` `refused` or `log` is such a check and reads
  `entries.recovery.next` `restart`: it asks for no retirement and writes no refusal marker
  ([RB-retirement step 2](RB-retirement.md#step-2-read-the-cause) names the code). The check covers two writes of the
  shard record: the Confirm ahead of the page fences and the closing write behind the last of them (`close` in
  `failover/fresh.rs`), and the entry does not say which. Whatever store class a closing write ends with, it asks for
  no retirement. With `refused` the store
  refused a confirming or the closing write: its version condition failed, the request was rejected, the principal was
  denied or the write was not sent (`Refusal` in `storage/store/contract.rs`), and the entry does not say
  which. With `log` the host's watermark log did not record a confirming write or the shard reread between
  the two, or the closing write; one that the store committed stands one version above the version its condition
  named. The entry's `next` comes from the refusal alone and names no current owner: read the shard record
  and the volume record. The role read judges the volume record ahead of the shard record's owner (`classify`
  in `host/recover.rs`): where the volume record names another shard or reads retired or deleted, the next
  incarnation reads `Retired` whichever host the shard record names owner. Where the volume record does
  neither and the shard record still names this host owner of the active volume at `E = 1`, the next
  incarnation takes the restart sequence, whose own acknowledged bump gives its session. Where another write
  moved the shard record, as behind a lost version condition or a takeover, the next incarnation reads its
  role from the two records as they stand.
  No alarm row reads this entry: `fresh-refused` counts `next` `stop`, `hold-store` reads `next` `hold`,
  `retirement-parked-fresh` reads `next` `flip`, and the entry of an incarnation that ended ahead of serving
  carries no `entries.watermark` for `store-regression` to read (`early_end` in `host/recover.rs`). A shard
  that stays without a serving owner behind this entry is read through its restart. While the store still
  refuses the restart's bump, that bump refuses under the same class and holds, the condition of
  `hold-store`. A store fault that fails the start's reads as well stops it ahead of its bump: at its role
  read, which selects no sequence, or at the restart's own record reads
  ([a record read failed](#a-record-read-failed-or-a-host-local-refusal)). Of the
  bumps that the store client returned as refused, the host builds a held final status for one that was not sent alone,
  so that row
  pages on no denied or rejected bump. Such a hold hands the agent no entry of the shard, and it shows
  through `producer-missing` and `shard-silent` only where the conditions that
  [a restart held on a store error](#a-restart-held-on-a-store-error) states for a hold with no entry are
  met. A restart that holds on a denied or rejected bump pages through `shard-unserved`, once nobody
  has served the shard for longer than its bound, by the clock that
  [RB-shard-unserved](RB-shard-unserved.md) states.
  Keep the `confirm` entry where a report carried it: it is evidence of how the Confirm ended and says
  nothing of the restart's bump, and with `log` it shows neither that a confirming write was issued nor
  that one committed. Once the
  store accepts the bump the restart goes on from it with no operator act. Behind `log`, escalate to
  `{escalation_store}` with the `confirm` entry and the shard record, whether or not a later start opens.
  Where a later start serves, the Verification row's recovering path holds for the shard, and this
  escalation is verified by its acknowledgment, with the entry and the record as they were read at the
  refusal. It is the one road of a fresh acquisition whose store client withdrew, which
  [RB-retirement step 3](RB-retirement.md#step-3-choose-the-exit) names for its requests as well: an
  entry of the host that reads `entries.watermark` goes to
  [RB-store-degraded step L1](RB-store-degraded.md#step-l1-read-the-withdrawal), and with no such entry
  the escalation goes to `{escalation_store}`.
  A later start selects no sequence where its watermark log does not reload, so that it opens no store client
  (`Client::open` in `storage/store/client.rs`), and where the log reloads and fails to record the role
  read's raise. Neither produces the `entries.watermark` `log` that
  [RB-store-degraded step L1](RB-store-degraded.md#step-l1-read-the-withdrawal) reads, and a start that opens
  a client or completes its restart shows no repair of the log. Never delete or reset the log
  ([RB-store-degraded](RB-store-degraded.md#a-host-owners-failed-watermark-log)).

Return to step 2 on the next report. A refusal that recurs at the same check on every rerun: escalate to
`{escalation_owner}` with the entries. The owner the shard record names does not pass [the serving check](README.md#the-serving-check) within
`{recovery_wait}` of the first report read, whatever check each rerun refused at and whether or not a later
report arrives: escalate to `{escalation_owner}` with the entries and the shard record.

## A single-reach sequence that refused

A shard whose record states single reach (`Reach::Instance` or `Reach::Attached`) recovers through the
single-reach restart at `E > 0` and the single-reach fresh acquisition at `E = 0`. Neither issues a reservation
command or requests a flip, so no refusal of one reads `next` `flip` and none opens
[RB-retirement](RB-retirement.md). A refusal ends in one of five ways (`single_exit` in `host/recover.rs`):

- `deposed` and `superseded` end the process `Deposed`. `deposed` is a record that names another owner or
  another active volume. `superseded` comes from the fresh acquisition's read of the record behind its bump: it
  covers a later tenure, and also a record of the same generation, owner and attempt whose label, binding,
  standby or reach changed, which is no later tenure. A coverage refusal on a newer fence of an activated session ends `Deposed`
  too ([a coverage fencing refusal](#a-coverage-fencing-refusal)). Read the shard record before standing down.
  Where it names another owner, a later generation or a later attempt, a later tenure exists: confirm that
  the owner the record names passes [the serving check](README.md#the-serving-check), and stand down; where it
  does not within `{recovery_wait}`, return to step 1 for the shard. Where it names another active
  volume, this host's volume is no longer the shard's, and the next incarnation reads `Retired` and parks with
  `entries.ended` `retired`. Where it still names this host, this volume and the refused attempt, the
  next incarnation runs the same-host restart of the reach the record states at that `E`, the single-reach
  restart for single reach and the reservation restart for `Reach::Shared`: return to step 2 on the next report, and escalate to
  `{escalation_owner}` with the record and the entry where that owner does not reach `serving`.
- `records`, `fresh`, `restart` and an unreadable host-local record (`local`) end it `Rerun::Records`, and the
  next incarnation reads its role from the record. A restart's `local` of this kind also covers a state
  directory whose hold entry (below) cannot be inspected, or whose sync behind an absent hold failed. `records` with a store label is a failed record read; a store
  outage is the usual cause: follow [RB-store-degraded](RB-store-degraded.md). `records` with no store label is
  a shard record of another reach than the sequence was started for.
- A park (`entries.ended` `refused`, `next` `stop`): `records` with no store label for one of the two causes
  below, `volume` for a volume-record trigger, `exhausted`,
  `suffix-only`, `origin`, every other host-local refusal (`local`), `enroll-refused`, `persist` on a retained
  refusal marker, `named` at any `E`, `confirm` where the fresh acquisition's confirming reread found a record
  or client fault (below), `driver` where
  the SPDK configuration was refused (`SpdkAttachError::Config`), by the fresh acquisition's admission or by the
  restart's connect, each before its bump, or where the fencer refused the mapped kind or
  `begin` refused the mapped entry's volume (both below), `window` where the owner's serving window is above 10 s (below),
  and a coverage refusal of the classes that [a coverage fencing refusal](#a-coverage-fencing-refusal) parks. No
  retirement request stands behind a park: escalate to `{escalation_owner}` with the entry, the shard record and
  the volume record's layout, which bounds a named checkpoint's slot and unit count. A `named` park behind a
  bump is decided before the record's other fields are compared with the acquisition's bump, so the record may
  also differ from that bump in its page count, page cap, namespace, binding, label, standby or reach: name
  each such field in the escalation, since the restart that follows reads the record as it stands. A parked
  `confirm` with store class `successor` found a record of this tenure that breaks a successor rule, such as a
  changed page count or page cap. A confirming reread also parks on a codec or missing-record fault, or a
  withdrawn client, including log, namespace and regression faults. Read the shard record and include the
  store class, page count, page cap and any checkpoint or journal ancestry in the escalation. If the record
  read fails, include the failure. The same-host restart loads a checkpoint the record names only where no
  hold stands (below) and its predicate passes: a session of the record's generation with an even epoch in
  `2..=2E`, a capture above zero, a slot and a unit count inside the volume record's layout, and a byte range
  that fits: the layout passes its floor, and the end of the named units and the layout's end each leave one
  read window inside 64 bits. A `coverage` park that a single-reach sequence took in its record step, before any
  device call, names no malformed page: the shard record's `page_cap` is below the encoded empty page
  (`FencingRefusal::PageCap`); escalate with the entry and the record's `page_cap`. A mapped
  single-reach kind that no serving sequence of this build takes refuses where the fencer is built, before any sequence runs
  (`SingleReachCheck::Unsupplied`), and its entry reads `driver`, as the refused SPDK configuration's does. No start
  under this build ends that park. A mapped entry that names another volume than the shard's active one reads
  `driver` as well (`AdmissionError::Binding` of `begin` in `host/incarnation.rs`), ahead of every write of the
  sequence and of the connect, and each start over that entry parks again. Name the three causes in the escalation.
  A parked `records` has two causes, and the shard record's format shows which can apply: read it with
  `kestrike-record 'shard#<shard>'` ([reading a store record](README.md#reading-a-store-record)).
  Where its `format:` line reads 4, the record's `reach:` line
  differs from the reach of the device that the composition handed the incarnation, or that device came without the
  parts that a single reach needs, a connector that takes the admission among them
  (`SingleReachCheck::Reach`, `begin` in `host/incarnation.rs`): the refusal stands
  ahead of every write of the sequence and of the connect, `E` is as it was, and each start over the same pair parks again. Where
  its `format:` line reads 7, the record's cut or a suffix end lies past `2^32 - 1`. A build of this revision takes
  such a record, so a park under it has the first cause. A build whose journal ends at `2^32 - 2` refuses the record
  as well (`SingleReachCheck::PastLimit`): [the section on a failed record read](#a-record-read-failed-or-a-host-local-refusal)
  states that park and what serves the shard again. The device is compared first, so a record of format 7 can meet
  both causes under that build, and an artifact that writes wide formats ends the second alone: name both in the
  escalation unless an open line of that incarnation names the check. On either format compare
  the `reach:` line with the kind and the PCI pair that the host's mappings name. On that host
  `kestrike-inspect plan --config <file>`, with `--owner <k>` for a file that states several owners, prints the mapping's
  kind behind `kind=`, where the file plans over it; where the command refuses the file or the mapping, it prints no
  kind, so take its refusal into the escalation and conclude nothing of the mapping. The read of its PCI pair:
  `TBD - BLOCKS EXECUTION`. Retain the volume, change neither the record nor the mappings by hand, and
  escalate to `{escalation_owner}` with the entry, the `format:` and `reach:` lines and the mapping where it was read.
  A `window` park is a setting to correct: `window_us` in the owner's configuration file is above 10,000,000
  microseconds (`SingleReachCheck::Window`, `WINDOW_MAX_US` in `failover/single_reach.rs`). The refusal comes ahead of
  every store write, the host-local record and the connect, so the shard record and the device are as they were, and
  each start with that setting parks again. Its entry reads the check `window` and states no value: the owner's
  configuration file holds it, and so does the incarnation's `open` line (`window_us=`), which
  [the line check](#a-record-read-failed-or-a-host-local-refusal) states how to read on the host. Set `window_us`
  to 10,000,000 or below. The file loads only where that
  window is above the longer of `report_period_us` and `report_deadline_us` + `report_deadline_us` once more +
  `clock_error_us` (`Bounds::new`), and above
  `report_deadline_us` + `view_us` + twice `store_deadline_us` + the longer of `listing_deadline_us` and twice
  `store_deadline_us` (`Periods::within`), and where `view_us` is above twice `store_deadline_us` + the longer of
  `listing_deadline_us` and `store_deadline_us`. Lower those times with the window only to values that hold on the
  host: `clock_error_us` states the host's clock error, which no code enforces, and `store_deadline_us` the longest store
  request: a start whose store class states a longer one ends with a fault that holds both numbers, so a lower
  `store_deadline_us` needs the store client's own deadline lowered with it ([RB-activation](RB-activation.md), step 2). Where the times that hold do not fit a window of 10 s, change nothing
  and escalate to `{escalation_owner}`. The loader has further rules: check the whole new file ahead of the stop
  with `kestrike-inspect plan --config <file>` on that host, as the user the owner runs as. It loads the file by the
  owner's loader and makes the start's plan, and starts no owner. For a file that states several owners,
  run it once for each with `--owner <k>`, from 0, since the file alone is refused with exit 1 once the mappings name a volume. Exit 0 with one line that opens `shape=` is a file
  that loads and plans over a new volume or a new range: it says nothing of a volume that stands, of the build's gate
  or of the host's processors and pages, and it reads no key file, so it does not see a client or a PUT grant whose
  principal has no key or is no client. The start can still refuse each. Exit 1 is the plan's refusal. Exit 2 names what was not read or was refused: the file
  (`--config`), the host's mappings, also where they name no volume, an argument, or an answer that the command could not write; `unknown argument --config` is an earlier build's answer and says nothing of
  the file. The command does not hold `window_us` to 10,000,000. The parked process then
  has to end, since a process reads the file at its start alone. It holds no tenure and serves nothing, so step T2's proofs of a
  stall and of a standby do not apply: `{oncall}` and `{approver}` agree on the process that is its supervisor's child at the act. Read the word `status` of the owner's program ahead of two reports of the host that advance, and once more at the act: both prints show one `incarnation=` and `phase=Parked`, and both reports hold the entry of this shard and its active volume that reads this refusal, since an entry can outlive the child that wrote it. A stop of the process ends every owner in it: where its file names more than one shard range, stop nothing and escalate to `{escalation_owner}` for a planned restart of that process. Stopping it: `TBD - BLOCKS EXECUTION` (no owner process or supervisor ships on this tree). The stop
  leaves its supervisor free to start the next incarnation, which runs the sequence: return to step 2 on the next
  report.
  Leave the shard record, the volume and the zone's configuration as they are: none of them causes this park, of
  the owners' times that the zone's configuration states the reconciler's loop reads none, and owners of shared
  volumes may keep a longer window.
  Each park above publishes its entry as it begins and again in each status period, over a shard record of single
  reach alone: role `owner`, kind `restart` or `fresh`, outcome `refused`, the check, a store label where the check
  has one, and a null `entries.tenure`. The zone loop joins an entry with a null tenure to no shard, so the shard's
  row in `status.json` stays as it was: read the host's report. The entry credits the owner's volume, so
  `producer-missing` stays quiet for it. `fresh-refused` and `suffix-only` read such an entry, and no row reads any
  other parked restart: `shard-silent` and `shard-unserved` can still count its shard. A restart or a fresh
  acquisition over a record of shared reach, on a host whose mapped
  device one host reaches, parks with no such entry.
  A park ends at its process's end, at a role read of a standby role, of no role or of the other owner role, or where a role read fails while the store client reads withdrawn, which
  ends the process with a rerun request. A new process that follows a `named` park at `E = 1` runs the
  single-reach restart at epoch 1. While the hold stands (below) that restart refuses the name before its
  connect and parks `named` again (`SingleReachCheck::Unconfirmed`), with `E` unchanged and no device command;
  no start ends that park, and it is escalated. Behind a parked `confirm` the restart does the same where the
  record names a checkpoint, and where the record names nothing it bumps, releases the hold and opens cold,
  with no operator's act. Where the failed read itself withdrew the store client the park's first role read
  fails. A park at `E = 0` is entered again at every start.
- Every other refusal of the restart holds with the volume retained (`next` `hold`).
  Step 3 routes it by its check: `driver`, `geometry-mismatch` and `ready` to
  [RB-hold-device](RB-hold-device.md#a-device-hold), a check with a store label to
  [the store hold](#a-restart-held-on-a-store-error) or [RB-unknown-write](RB-unknown-write.md), and `coverage`
  to [a coverage fencing refusal](#a-coverage-fencing-refusal). `release` is a failed release of the hold's
  file behind the restart's own acknowledged bump: no page is fenced and nothing is served. Where the owner
  lock's check ahead of the removal refused (the stored host-local record changed, is absent or cannot be
  read, or the state directory fails its check), no removal ran and the file stands. The removal
  opens the state directory, unlinks the file and syncs the opened directory. A probe of the name behind a failed removal, not the step that failed, decides what the release leaves:
  the file stands where that probe still reads it, behind a failure at the open or at the unlink, and where that probe reads the name absent, as behind the removal's own unlink, at the directory's sync,
  the release writes the file back with the restart's host-local record. That write is no atomic rollback, and a file
  that is visible behind it is no proof that it is durable. It replaces no entry that the probe read: where the
  probe reads the name absent, the record file's writer runs; where that writer fails or the probe
  cannot read the name, the write creates the file exclusively, so an entry that stands under the name fails
  the create and stays as it is; and an entry the probe reads as standing is left. An entry that takes the name between that probe and the writer's rename is replaced by the written-back record, which is a limit of the write. Two more states stay as limits.
  Where the write fails ahead of its rename or its create, or the process ends between
  the unlink and the write, the file is gone, and where the write fails at its own directory sync the file
  stands with its durability unknown. The exclusive write publishes its entry ahead of its write and its
  sync, so one that fails behind its create leaves an empty or partial file, which holds as any file under
  the name does: a visible file shows neither that the write-back completed nor that no unlink ran.
  With the file gone, a restart can select a checkpoint named behind that stop as its warm source. While the
  stored host-local record is absent or cannot be read, or the state directory fails its check, the next
  restart refuses at its local-record step, ahead of any connect or bump, and a shard record that names
  nothing does not pass it. Where that step passes, over a record
  that names nothing the next restart bumps again and removes the file where it stands; over a record that
  names a checkpoint it parks `named` while the file stands, as the paragraph on the hold below states. Each such restart spends one attempt, so a `release` that recurs
  on consecutive restarts is a state directory that refuses the removal (a read-only file system, an I/O
  error, an entry under the name that is no file): escalate to `{escalation_owner}` with the entries and a
  listing of the directory before the attempts run out (`exhausted`).
- Every other refusal of the fresh acquisition ends the incarnation `Rerun::Unactivated`. `next` reads `stop`
  where the refusal left the record at `E = 0`, and the next incarnation runs the fresh acquisition again;
  `volume` with `entries.ended` `rerun` is a volume that holds no attach event yet, and the acquisition passes
  once the reconciler records the first attach. `next` reads `restart` where the bump committed, and the next
  incarnation runs the same-host restart at `E = 1`. A fresh `confirm` with store class `unavailable` or
  `unknown` reads `entries.ended` `rerun` and `next` `restart`. The confirmation hold stays in place. Let the
  supervisor restart the owner and follow [RB-store-degraded](RB-store-degraded.md) if the outage continues.
  Once the store answers again, if the record still names this owner and volume, names no checkpoint or ancestry,
  and the other restart checks pass, the restart acknowledges its own bump, releases the hold and opens cold.
  `hold` is a failed write of the hold's file, before the enrollment and the bump, and `release` a failed removal
  of it behind the acknowledged confirming write; both
  rerun. The rerun behind `release` is a restart at `E = 1`, and it refuses at its local-record step, ahead of
  any connect or bump, while the stored host-local record is absent or cannot be read or the state directory
  fails its check. A refusal of the fresh acquisition's admission, which runs ahead of the bump
  (`SingleReachCheck::Attach` at the device's admission step), reads `driver` with `next` `stop`: a refusal of
  the assignment's admission or of the stored host-local record, a mapping that changed after the composition read it,
  a mapped identity or namespace ID the driver refuses, a mapped sector size or capacity that no attach
  accepts, an address a driver of this process holds and a
  function whose driver does not read `vfio-pci` are among them, beside the refused SPDK configuration, which
  parks (above). `entries.ended` tells the park from the others: it reads `refused` for the refused SPDK
  configuration and `rerun` for each other refusal of the admission, and the entry does not tell those others
  apart. Such a refusal spends no attempt and holds no recovery
  slot, and `hold-device` does not fire for it: where it recurs on every start, name in the escalation that
  the check is the admission's. The fresh acquisition's write of the host-local record runs ahead of that
  admission (`SingleReachCheck::Persist`) and refuses first a mapped identity, namespace ID, sector size or
  capacity that the driver does not attach: over such a mapping the entry reads `persist` with `next` `stop`
  at every start, and the admission's refusal of it is not reached.

The hold is a file `authority-unconfirmed-<hex>` in the owner host's
state directory (the constant `UNCONFIRMED_PREFIX`, beside the marker's `REFUSAL_PREFIX`). Its purpose is the
park below: while no sequence of the attachment has confirmed a record that names nothing, a restart loads no
checkpoint the record names. Its name digests the
instance, the volume, the attachment and the key incarnation of the host-local record, under its own tag; it is
no `authority-refused-*` marker, and the reservation sequences of a shared-reach volume neither write nor read
it. The single-reach fresh acquisition writes it behind the host-local record and ahead of its enrollment and
bump. A sequence removes it only after it receives success for its own exact-version write of a record
that names neither a checkpoint nor journal ancestry: the fresh acquisition's confirming write, or a restart's
bump. The hold's cut-off is the store's commit of that write. Neither the arrival of the reply nor the unlink
is the cut-off: the sequence reads the record no further, so a name committed at a later version, also one
committed before that success reaches the sequence, is outside the confirmation. Once the removal has
succeeded, a restart can select such a name as its warm source, subject to the restart's other checks, and
selection is no proof that the load succeeds. Where the process stops before the unlink, the file is left and
a restart over such a name refuses before its connect. The file has no
expiry. While it stands, a restart whose record names a checkpoint parks `named`
(`SingleReachCheck::Unconfirmed`) before its connect, behind the restart's own refusals of a record it cannot
load (`Named`, `SuffixOnly`). The file does not show when a name landed or who published it, and a file found
standing is no proof that no tenure judged the name: a release that failed and a process that stopped before
its unlink leave it too. Nor does it show that no unlink ran or that a write-back completed: a release that
failed behind its own unlink writes the file back, and the exclusive write-back publishes its entry ahead of
its write and its sync, so the file can be empty or partial. A file under the name holds whatever its bytes are. A build without the
hold does not read the file and loads such a name warm, as before.

The hold places a requirement on the owner's state directory, on the stack as mounted (its file system, its
mount and the storage under it): it must not report success for a sync of the directory on a fresh descriptor
behind a failed metadata commit unless the change is durable. Journaling alone does not establish this: a
source trace of Linux 6.18 shows journaled ext4 behind an aborted journal, with no running and no committing
transaction, returning success for such a sync. XFS was not assessed, and no file system is named as meeting
the requirement on its type alone. A
read that finds no file, and a release of an absent file, each sync the directory before they answer, and they
rest on that requirement. The owner's state directory has no case folding, however it was provisioned: a
lookup there matches a name byte for byte. The soak's receipt check refuses a receipt under any ASCII
spelling of a hold's or a marker's name in that directory, and a directory with case folding is outside what
the hold supports. The file's name follows the host-local record: a host-local record replaced by hand
under another key incarnation or another attachment string names another file, and the earlier hold is then
unread. A restart over the owner lock alone derives the name from that record unchecked. The state directory
also holds the assignment file, verified with the host's key, and the restart does not read it.

The sequences alone remove the hold: never remove, rename or edit the file `authority-unconfirmed-<hex>`
itself, the name with nothing behind its 64 hexadecimal digits, whatever its type and its bytes, and never
clear a record's checkpoint by hand to pass it. A staging name of the hold is no hold in a directory that
matches names byte for byte, as this section requires: `authority-unconfirmed-<digest>.tmp`, at which a write
of a hold stages its bytes, and each other spelling of that name that a kept line reports. Two procedures of
RB-bind-volume move such an entry, and nothing else does. The first is the item on a kept staging entry of
[RB-bind-volume step 3](RB-bind-volume.md#step-3-bind)'s Deviation, for an entry that a line
`owner lock: kept the staging entry "<name>" in <directory>: <cause>; see RB-bind-volume step 3` names, which
`kestrike-bind` and `kestrike-soak` each print behind their own name. The second is the move of
RB-bind-volume's step U1 ahead of an upgraded binary's first owner lock, which waits for no kept
line. Each runs under its own guard, reads and sync and keeps its own exceptions, among them that a symbolic
link under the name is not moved and is escalated. A kept line that ends at its cause and names no step
authorizes no move and is that item's escalation. A device with no such name needs no act: its next start opens
cold where the record names nothing and warm on a name a served tenure published. A `named` park that
recurs on every restart of one attachment while the file stands is a held name, and nothing on this tree ends
it: escalate to `{escalation_owner}` with the entry, the shard record, the volume record's layout and a
listing of the state directory's `authority-*` names.

Return to step 2 on the next report. A refusal that recurs at the same check on every rerun: escalate to
`{escalation_owner}` with the entries. The owner the shard record names does not pass [the serving check](README.md#the-serving-check) within
`{recovery_wait}` of the first report read, whatever check each rerun refused at and whether or not a later
report arrives: escalate to `{escalation_owner}` with the entries and the shard record.

## A coverage fencing refusal

An entry that reads this check with `entries.phase` parked and `entries.recovery.kind` `restart`, beside a shard
record of shared reach, is the park of a
restart that refused a `page_cap` below the encoded empty page: take it to
[the next section](#a-record-that-no-host-can-complete-on) ahead of this section's act. That section states its
rows, its reads and what ends that park.

`Check::Coverage` holds. A malformed page, or a page below the encoded empty page, is shard-record state every
replacement volume reads unchanged; the shard stays unavailable until an operator rewrites the page or the record
(`failover/restart.rs`). The host exit parks a refusal of class `Malformed`, `Store(Codec|Absent)`,
`Fencing(PageCap)` or a newer fence of a session not activated, and ends `Deposed` on a newer fence of an activated
session (`host/recover.rs`). Rewriting a page: `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with
the entry and the page, or for `Fencing(PageCap)`, which names no page, with the entry and the record's
`page_cap`. A page also refuses as `Malformed` where it holds more intervals of one key than the
host's fencing bound (`intervals` of its host inputs, or 1 where that input reads 0), as on a successor host of a single-reach
shard that runs a smaller bound than an earlier tenure did ([RB-retirement](RB-retirement.md#a-single-reach-shard)): that page's bytes are valid, the
remedy is the host's setting, and the page stays as it is; name the bound in the escalation. A page that reads
saturated and also holds entries is a damaged page, and the first test of the fence that it fails names its
refusal (`Fencing::checked`, the coverage layer's check of a read page). That order holds among the checks of a
page once the store client has recorded the marks its reads raised: where that write of the client's watermark
log fails, the fence answers the log's failure as a store error ahead of any page's refusal, and the host takes
the store hold. Under a fence above the tenure's session
it answers as that newer fence, and the host exit parks or ends `Deposed` as this paragraph states for one.
Stored in page format 1 in a shard of more than one page, it answers `Placement` ahead of the page's form: the
last paragraph of this section states that refusal and its remedy, which rewrites no page. Every other such page
refuses as `Malformed` whatever the host's bound, and its remedy is the rewrite of the page that this section
states. For this page escalate to `{escalation_owner}` with the host's refusal where it is at hand, the stored
page record with its format, and the entry where a report holds one: a restart over a record of shared reach
that parks on the refusal publishes no entry. The page that takes the place of a damaged page that is rewritten is a
saturated page at its fence or above: what the damaged page blocked cannot be read from it, so the
store client refuses a page of entries there (`SuccessorRule::Blocked`, and `SuccessorRule::Saturation` over a page
that reads saturated). A damaged page that refuses as `Malformed` can stand in page format 1, in a shard of one
page, and no client of this build writes that replacement over it: the store client writes page format 2 alone
and refuses a page of that format over one stored in format 1 (`SuccessorRule::Blocked`), and a tenure's fence,
the one write that changes a stored page's format, is not reached for a page that failed the fence's checks. The
rewrite of such a page is blocked as this section states for every rewrite: escalate with the host's refusal
where it is at hand, the stored page record, whose format `kestrike-record` prints as `format: 1`, and the entry
where a report holds one. A coverage refusal that
carries a store error and ended `Exit::Held` pages `hold-store` ([the store hold](#a-restart-held-on-a-store-error)).
A coverage refusal of none of those classes that carries no store class, `entries.recovery.check` `coverage` or,
at a fresh activation, `unresolved-page`, on each start in a row, is a fence that ended with a page unfenced:
reads with no value,
writes of unknown outcome, a store table that throttles the fence's writes and an earlier owner that goes on writing
one page end it the same way, and
`hold-store` does not fire for it. Beside such an owner the start is refused 30 s behind the last page that it fenced
(`FENCE_SPAN_US`), and the next start of that host fences again: read the earlier owner's host as
[step 2](#step-2-read-the-owners-recovery-fields) reads an owner. [RB-store-degraded step 3](RB-store-degraded.md#step-3-verify-the-backlog-drains)
states the write capacity and the read capacity a start asks of the table, and the act.

The host exit parks a refusal of class `Placement` as well. What such a park publishes follows its sequence
(ONE-EXIT in `host/incarnation.rs`). A restart over a record of shared reach publishes no status for the
refusal, and no report carries an entry of it: the refusal's class, the check `coverage` with the next step
`hold`, stands in the owner process's own recovery state alone. The host's last status is the one that stood
ahead of the refusal: `Starting`; `Recovering` where an earlier pass of the start's fence gained a page; or a
`Parked` status with no entry, where the park's first read of the role finds another shard's name. A standby's takeover that meets the page behind its write reruns as a restart and parks the same way.
A restart over a record of single reach parks on a status whose entry reads the check `coverage`, which
[the next section](#a-record-that-no-host-can-complete-on) reads. No field of a report names the class or the
page. So read the refusal on the host and the pages in the store: the page number stands in the host's own
refusal; where that is not at
hand, read each page of the shard with `kestrike-record`, which prints `format: 1` for the page above its
`saturated` and `entries` lines ([reading a store record](README.md#reading-a-store-record)). The page is
stored in page format 1, which
placed a key on the page its first eight bytes name, and it holds entry bytes or reads saturated in a shard of
more than one page. This build places a key by a hash of the whole key, under page format 2, so it could give
that page another meaning (`keeps_meaning`, the coverage layer's table of the page formats) and refuses the
shard. The refusal reads no key and comes ahead of the checks of the page's form: it shows that the page's
record decoded, and not that its entries are well formed. The build wrote no page of a shard whose pages all
stood in format 1, unless a write of format 1 that an earlier tenure left outstanding committed on a page
behind the start's read of it: the pages that the start had fenced by then stand in format 2 beside that page.
A later start over the shard that this leaves, with pages in both formats, writes its fence to pages of each
pass that reads no page of format 1, at most that pass's width of them and charged as any pass, and the pass
that reads that page ends the start with no write of its own:
so a `Placement` refusal does not show that the refusing start wrote no page.
A start over a shard that holds a format-1 page fences it only by a pass that reads every page not yet fenced,
so a store table that answers fewer reads a pass than the shard has unfenced pages ends each start with a page
unfenced, as the paragraph above states it for the other classes; under a store with a clock only a pass that
read a format-1 page beside a page neither fenced nor read in it is charged no store call. The remedy is a new shard: no page is
rewritten, no entry is placed again, and no setting of the host ends the refusal. Escalate to
`{escalation_owner}` with the host's refusal where it is at hand, the shard's page records and the record's page
count, and with the entry where a report holds one.

## A record that no host can complete on

Alarm `record-uncompletable` (page, this slug). The row reads an entry by its phase, its recovery kind and its
check's label: `entries.phase` parked, `entries.recovery.kind` `restart` and check `named` or `coverage`. No
field of an entry states the shard's reach, so the row fires on the parked refusal of a restart over a record
of either reach. Read the shard record's `reach:` line first
([reading a store record](README.md#reading-a-store-record)). Where the record states single reach
(`Reach::Instance` or `Reach::Attached`), the page is the park of a single-reach restart whose refusal a report
labels `named` or `coverage` (`single_refused_status` in `host/incarnation.rs`). This section's repair does not
apply to it: on single reach the label `named` also covers a restart that refuses the name while the hold
stands (`SingleReachCheck::Unconfirmed`), and the label `coverage` every coverage refusal that parks, a store
error among them (a coverage page that does not decode, or one the store holds no record of). For those two
the page's name is wrong: neither is a defect of the shard record. Retain the
volume and go to [a single-reach sequence that refused](#a-single-reach-sequence-that-refused). Where the reach
cannot be read, escalate to `{escalation_owner}`. The rest of this section is a shard's of shared reach.

The deploy gate restarts no host that owns a shard whose record has one of the two defects below, and admits no
transfer of a shard of that host: it holds them `no-standby` under a `Start` and a `Rollback`, so an owner that serves
over such a record serves on until the record is rewritten (`ShardFact::completable`).

A shared-reach restart refuses a shard record on which no host
can complete the sequence (`completable` in `failover/restart.rs`), ahead of its bump and its first device
command where the defect stands at the restart's first read of the record. It has two grounds. The record names
a checkpoint that the volume record's layout cannot hold (`Check::Named`): a slot at or past the layout's
`slots`, a unit count outside one slot's `slot_units`, or a byte range the layout cannot address. Or the
record's `page_cap` lies below the encoded empty coverage page (`Check::Coverage` with `Fencing(PageCap)`). A
restart that reaches these two checks refuses again while the defect stands, and the named standby's takeover
refuses the record in its first step with no write, so the shard stays unavailable until the record is
rewritten. A check that stands ahead of the two keeps its own exit and its own section: the restart reads its
host-local record first, and a retained refusal there requests the retirement over the same record. The
refusing attempts write no assignment, and the reconciler can still name another standby meanwhile, so reread
the current records ahead of each act. Three more roads give the same entry, each behind a write of the
sequence whose last shard read met the defect (LAST-READ-JUDGED in `failover/restart.rs` and
`failover/takeover.rs`). The first: a `page_cap` that falls below the
empty page between a restart's first read and the reread of its lineage arm is refused behind that restart's
bump, so a parked `coverage` entry alone does not show that `E` stands as the restart first read it. The second:
a checkpoint that the layout cannot hold on that reread ends that restart held, as the arm's confirmation
(`Lineage::Confirm` of `Check::Named`), and its rerun, where it passes step 1 and the read of its host-local
record, refuses `named` at step 2 ahead of a further bump, so that rerun's park publishes this entry behind the
held attempt's bump. The third: a takeover whose final shard read returns a record that was replaced behind its
compare-and-swap with either defect refuses it with its own tenure as the recovery hint, and the same-host
restart that follows, where it passes the same two steps, refuses the record at its step 2, so its park
publishes this entry on the host that took over.

The host parks that refusal and publishes it as the park begins and again ahead of each status period
(`uncompletable_status` in `host/recover.rs`). A report of the host seals the owner's entry from that status
only while the agent's last receipt of it is at most `STALE_US` (3 s) old, no later status of the volume has
replaced it, and the report's 128 entries hold it (`Agent::seal` in `host/agent.rs`). The entry reads
`entries.phase` parked, `entries.ended` `refused`, role `owner` and no `entries.tenure`,
with `entries.recovery.kind` `restart`, `entries.recovery.outcome` `refused`, and check `named` with next `stop`
for the checkpoint, or check `coverage` with next `hold` for the page cap. While the agent's receipt of the
parked status is at most `STALE_US` (3 s) old, the status stands outside the agent's silence rule (`healthy` in
`host/agent.rs`), and the park publishes it each status period, so a park that runs adds no silence to the
host's health bit, which another process of the host can still turn false. While the bit reads true no
standby's detector reads a declared failure of the host, so the host's other shards stay with it; its agent
nominates it for a shard it stands by for whatever the bit reads. What an operator sees
for this park:

- `record-uncompletable` pages on the first report that carries the entry, once for each run of consecutive
  reports that carry it: a report that omits the entry ends the run, and the next that carries it pages again
  for the same park.
- A sealed entry of phase `parked` counts the owner's role as produced, so `producer-missing` counts that role
  only over reports that omit the entry.
- The entry carries no tenure, so the zone loop joins it to no shard: where the shard's state fixes no other
  class and the owner's host is not read lost, the reconciler's status counts the shard `silent`, `shard-silent`
  tickets it on the telemetry route, and `shard-blocked` does not count it.
- During a rollout, where the deploy gate watches an admitted restart of this shard on that host, the gate grades
  the entry of the shard's active volume as a refused restart and halts the wave: `wave-halted` pages with
  `gate.reason` `restart-refused`, and [RB-wave](RB-wave.md#step-5-a-halted-wave) step 5 opens this runbook for
  the host. An admitted restart of another shard of the host does not halt on it.
- `standby-silent` can fire for the shard where its named standby's host reports no wait entry: the owner's host
  reads healthy while the park publishes, so the reconciler counts the silent standby.
- `shard-unserved` pages once nobody has served the shard for longer than its bound, where the reconciler has a
  source of host reports: a parked owner does not serve, and this entry, which carries no tenure, changes
  nothing of that count ([RB-shard-unserved](RB-shard-unserved.md) states the clock and the bound).

The supervisor that hands such a status to a host agent ships on no tree: the callers of `incarnate` are test
code, the gated hardware test and a lab build of the owner binary (its word `run`)
([RB-activation step 1](RB-activation.md#step-1-the-supervisor-backs-off-and-keeps-retrying)), so
`record-uncompletable` fires in no deployment until a build seals the entry.

Read the two records ahead of any act ([reading a store record](README.md#reading-a-store-record)):

- The volume record's shard and state, and the shard record's owner and active volume. Where the shard record
  no longer names the entry's volume active, the entry is a displaced process's: its volume reads retired, a
  retired role keeps a park, and the park publishes its entry to its stop. Where the record names another
  owner and still this volume active, the park ends at its next role read and the entry is its last. In both,
  keep the entry as evidence,
  repair nothing on its word and take the shard through step 1 at its current owner and active volume. Where
  the volume record names another shard, the park reads a retired role as well, and a repair of the shard record
  does not end it while that name stands. The shard's row then carries the blocker `ForeignVolume`
  ([RB-shard-unserved step 3](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard)).
- The checkpoint's slot and unit count against the layout's `slots` and `slot_units`, and `page_cap`. Read both
  whichever check the entry names: the restart judges the checkpoint first, the entry keeps the check that
  restart refused for the park's life, and a repair ends the park only when both pass, so a record with both
  defects reads `named` until the park ends.
- Whether the layout itself can be addressed. `named` also refuses every checkpoint where the layout fails its
  own floor check or its end cannot be addressed (`addressable` in `failover/restart.rs`). No rewrite of the
  checkpoint repairs that record: escalate with the volume record and name the layout.

The act is the rewrite of the named checkpoint or of `page_cap` in the shard record: `TBD - BLOCKS EXECUTION`;
escalate to `{escalation_owner}` with the entry, the shard record, and the volume record's shard, state and
layout. A rewrite of the name that keeps its session and capture under another slot or unit count is refused by
the parked process's own store client, which holds the checkpoint it last read (`Regression::Checkpoint` in
`storage/store/watermark.rs`): that role read fails, the client withdraws, and the park ends `Rerun::Records`
and not `Rerun::RoleChanged`. The next incarnation opens its client from the host's durable watermark. A
watermark that a build that writes format 3 wrote holds the last-read checkpoint, so that incarnation's restart
refuses the rewrite at its record read and ends `Rerun::Records` with no bump, as every later incarnation of the
host does. A watermark that holds no last-read checkpoint, as a build that writes format 2 leaves it, lets the
next incarnation's restart read the rewritten record, unless that watermark adopted the
same session and capture under the other slot or unit count, by a write of this host's own. Where every read
refuses the rewrite, the repair names a later capture, one that the medium holds, at the slot that holds
it. A rewrite that names a later capture, or that changes `page_cap` alone, is read by the parked client and
ends the park `Rerun::RoleChanged`. Whichever rewrite is chosen, the name is a capture that the medium holds, at
the slot that holds it, and no earlier than the one this host last read or adopted: the two checks read no
medium.

The repair ends the park, at the record's owner and `E` as they stand; the park compares no attempt count, so a
rewrite of `page_cap` that also raises `E` under the same owner ends it as well. One write that changes the name
and raises `E` is refused by the parked client, as a rewrite that keeps the capture is: the park ends
`Rerun::Records`, and the next incarnation restarts only over a watermark that holds no last-read checkpoint. The
park rereads its role once a view period,
whose length its caller sets and this runbook states no value for. Its first read that returns the restart
role, with this host still the record's owner past `E = 0` and the volume active, over a shard record that
passes the checks of `completable` ends the park `Rerun::RoleChanged` (`host/exit.rs`), and the next incarnation
runs the restart over the repaired record. Passing those checks admits that restart and promises no more: it can
refuse a later check, as `unheld` where nobody holds the reservation, and its entry then takes step 3's row for
that check.

Verify on the owner's entry for the shard record's current active volume, on reports of the host:

- The owner passes [the serving check](README.md#the-serving-check): the restart's bring-up reached service.
- It still reads parked with that check. The first report to judge is one issued more than one view period and
  `STALE_US` (3 s) after the rewrite. That report can still carry a status from before the park read the repair,
  where the link side delivered it late or a role read outlasted the wait, so read the next report before
  acting. Past `{recovery_wait}` the entry shows that the record still fails a check, that the park's role reads
  fail on a usable client, or that they return a retired role, as over a volume record that names another
  shard.
- It reads another check or another phase: return to step 2 with that entry.
- The report holds no entry of the owner for the volume. A live park leaves a report without its entry where
  the agent's last receipt of its status is older than `STALE_US`, as behind a role read that outlasts that
  bound, where a later status of the volume replaced it, or where other entries took the report's 128; and
  `producer-missing` counts a host's missing roles and names none. Past `{recovery_wait}` with no entry, the
  parked process hangs or is suspended, it ended, the next incarnation has published no entry, or the park's
  entry still finds no place in the report.

The parked status adds no silence to the host's health bit only while the agent's receipt of it is at most
`STALE_US` old, so only while the park publishes. A process that hangs or is suspended reads no repair and
publishes nothing, nothing reruns a process that has not ended, and a process that ended publishes nothing
either. Its last status is older than `STALE_US` after 3 s, and once the agent's silence clock for the volume
passes `RESTART_GRACE_US` (60 s) the process reads silent, as every silent process does
([What the code does](#what-the-code-does) states the rule and its clock). Where the shard record names a
standby on another host, the host's health bit then reads false, and that standby's detector reads a declared
failure and can take the shard over
once: over the record as it was refused its takeover refuses the record in its first step, and over a repaired
record it can complete while the old process still exists, so read the shard record's owner before waiting on
the old process. The bit can turn false behind a park that publishes too, where another process of the host
holds or falls silent. Escalate to
`{escalation_owner}` where the entry stays parked or the role stays missing past `{recovery_wait}`, with the
reports read, the two records and the state of the owner's process on its host.

A role read that fails on a withdrawn client, as behind a rewrite that keeps the capture, ends the park: the
parked entry leaves the reports, and the health bit follows the agent's silence rule on the statuses of the
reruns. A record repaired while the volume record names another shard does not end the park: that pair reads as
a retired role, which keeps the park and the entry of its refusal. The park ends at its first read of the
restart role behind the name's leaving; a volume that the shard record no longer names active reads retired
with the name gone as well. While the name stands the park still publishes that entry, to its stop where the
name never leaves, so the reports that seal it carry what `record-uncompletable` paged on.

## An owner that ended by a fault or a signal

`owner-ended-fault` (ticket) on an entry that reads `entries.phase` `serving`, and the halt `owner-ended` of a deploy
wave ([RB-wave](RB-wave.md#step-5-a-halted-wave) step 5). The owner's process ended, its supervisor started it
again on the same host, and the shard serves. The label `fault` stands on the entry for the whole tenure. It states
one of three ends: the owner's own exit on a fault, a death by a signal, or the end of a serving tenure that nobody
planned, as behind a lost device, port or lease, a failed metadata write or a record it could not read. The supervisor
gives each the same label at the next start. A crash, the kernel's kill for memory and a
person's SIGKILL each read so. A planned roll, an end ahead of serving that is rerun and a stop read other labels, and
behind a reboot or a new supervisor the entry reads none.

1. Read the supervisor's record on the owner's host: the owner binary's word `status` prints its newest end, and the
   record's `end` lines hold each one. `signal=N` with `label=none` is a death by signal `N`: 9 is a kill, by a person
   or by the kernel for memory, which the host's kernel log tells apart; 6 is an abort and 11 a bad memory access.
   `exit=N` with `label=fault` is the owner's own exit, whose text its output holds. `exit=3` with `label=rerun` is the
   end of a tenure with no plan, or of a start ahead of serving, and that text names its kind (`Rerun` in
   `host/exit.rs`); `exit=11` is a planned one. The read of that record on a
   deployed host is `TBD - BLOCKS EXECUTION`.
   Under the halt find the shards first, since `status.json` names neither of the two. An owner entry that reads
   `entries.ended` `fault` names one. The label stands for one tenure, so behind a later roll it is gone: then compare
   `attempts:` of each restarted shard's record with the tenure that the controller's log admitted its restart at. A
   shard two or more above it with no planned roll that explains the rise is a candidate, and the `end` lines of its
   host settle it. The halt names no time either, and the two ends can lie hours apart.
2. Count the ends: read `attempts:` of the shard record twice, `{recovery_wait}` apart, and the `end` lines of the
   last hour. A roll and a rerun raise `attempts:` too, so a rise alone proves no end.
3. One end, a named cause outside the build (a person's kill, another process that took the host's memory, an outage of
   the volumes or the store that other owners show at the same time) and no
   further one within the hour: record it and close the ticket.
   Two ends from outside, two kills by a person among them, halt a sound build. Where each of the two has a named
   cause outside the build, the way on is the `Resume` of [RB-wave](RB-wave.md) step 6, behind which the count starts
   at zero.
4. Two ends or more within the hour, on one shard or on several that run one `build.digest`: treat the build as the
   cause. Under a wave of that build, or within a day of its last `Done`, open [RB-rollback](RB-rollback.md) with the
   record of the ends. On the build that the zone ran before, or with no earlier build to go to, escalate to
   `{escalation_owner}` with the entries, the `end` lines and the shard records.
5. An end whose cause cannot be read counts as one of the build.
6. Owners that end within about 10 s of their open: the gate restarts an owner only on a tick whose fresh report shows
   it serving, and such an owner is down on too many of them, so a rollback by the gate alone does not end. The earlier
   build goes into the file that each owner's unit starts on every host of the zone that runs the build, one host at a
   time by [step B1](#step-b1-put-the-earlier-build-in-the-file-that-the-hosts-owner-units-start), whose proof 3 reads
   `TBD - BLOCKS EXECUTION` today, and the `Rollback` of item 4 goes out behind that. Each end then brings its owner
   back on the earlier build.

No standby takes over here: each return to `serving` ends the host agent's count of the owner's silence. The gate
counts these ends only while a release has a color short of `Done`; behind the last one this ticket is the one signal.
The ticket fires once on a run of labelled reports, so a shard whose owner is back inside one report period can raise
one ticket for several ends: step 2 counts them.

## A recovery attempt that runs too long

`recovery-stuck` fires when a recovery attempt has run for more than 900 s (an assumed number, ticket severity).
Read `entries.recovery.kind`, `entries.recovery.outcome` and `entries.recovery.attempts`. Device steps have
deadlines, and a step that ends without success refuses and holds, whatever deadline ended it; no deadline decides
safety ("No timing carries safety", `failover/restart.rs`).

- The outcome still reads `running`: escalate to `{escalation_owner}` with the entry.
- The outcome reads `completed`: the attempt reached its fencing boundary after the ticket. Read the shard record
  ([reading a store record](README.md#reading-a-store-record)). The owner it names passes
  [the serving check](README.md#the-serving-check): take the shard as recovered; record the entries and the record, and
  stop. It does not within `{recovery_wait}`: return to step 2 for that owner's entry and route it through
  step 3 by the rows above the two `recovery-stuck` rows. Where none of them matches, escalate to
  `{escalation_owner}` with the entry and the record, and stop.
- The outcome reads `refused`: return to step 3 and take the row of the check the entry names.

## A shard that stays recovering

`shard-recovering` (ticket, this slug) fires when a zone's status counts a shard in the class `recovering`
(`zones.classes.recovering`) in six statuses in a row (an assumed number). A status that counts none while its
store flag reads false leaves the run standing. The ticket names a writer's zone and no shard: the six counts
can come from different shards, so no row read below is shown to have caused the firing or to have stood in
the class for all six.
The class holds an owner entry at the record's tenure that reads a recovery in progress or a serving
state short of serving, and an entry that reads serving and carries a refusal (SERVED-ADMITS-READS in
`failover/report/status/build.rs`): that owner admits no read. An entry of phase `held` or `parked` reads blocked whatever
serving state it keeps, as does one that reads `entries.hold` `held` or `entries.metadata` `unloadable`. Any other
entry reads serving as the builder reads it
(`entry_class` in the same file): by `entries.serving` where the entry states one, and by `entries.phase`
where `entries.serving` reads null. This section reads every entry so, the phase first.

The section's bound is `{recovery_wait}` from its first read of `status.json`: a pass that stands open at the
bound escalates to `{escalation_owner}` with every record it made.

Read `status.json` whole ([reading the reconciler status](README.md#reading-the-reconciler-status)) and record
its `zone`, `format`, `complete.store`, `tick` and `observed_at_us`. The document is usable where its `zone` is
the alarm's, its `format` reads 4 or above and its `complete.store` reads true: a document below format 4
prints no `class`, and a tick whose `complete.store` reads false can have left a shard unread, which reads
`Silent` ([step 1](#step-1-find-the-blocked-shard)). An unusable document ends no pass and leaves the ticket
open: read the next document, new by step 1's rule, until one is usable or the bound escalates.
List every row of the usable document whose `class` reads `Recovering`, and take each through the branches
below. An empty list does not show that a shard recovered or that the read is later than the firing, since the
document's time and the alarm's are read on two clocks: read a second usable document, new by step 1's rule.
Where its list is empty as well, record both documents and end the pass, since two ticks that read the store
counted no shard in the class; where it holds a row, take each of its rows through the branches. The sealed
status holds an exception row (`zones.rows`) with
`age_us`, the time since the loop first read the shard in the class; the age starts again when a tick that read
the shard counted it in another class and the shard then returns; a tick that could not read the shard keeps the
class and its time, so the age resumes when a later tick reads the shard in the class
(`first_observed` in `failover/report/status/build.rs`). The sealed status keeps its 32 oldest rows
and counts the rest in `zones.omitted`, and `status.json` prints the two as `part.rows` and `part.omitted` from
`format` 5 on ([reading the reconciler status](README.md#reading-the-reconciler-status)), so a listed shard can
have no row and an age can stay unread: record the age where it was read and as unread otherwise, and go on. For each
listed shard read the shard record ([reading a store record](README.md#reading-a-store-record)) and the owner's
entry for the shard on its host report: `entries.serving`, `entries.phase` and `entries.refusal`. Where the
shard record names a standby, read first that standby's own wait entry in the last report of its host
([reading a host report](README.md#reading-a-host-report)), as the `standby-silent` row of
[RB-route-standby-capacity](RB-route-standby-capacity.md) defines it, and where two reports
of that host that advance (one `writer.boot`, a higher `sequence`) hold none, ask
the supervisor on that host whether the standby's process for the shard's active volume runs, and start it only where
it does not: a report can leave out the entry of a process that runs, as at its 128 entries, and one report can carry an
ended process's last status in its place. Where the supervisor's answer cannot be read, start nothing and escalate to
`{escalation_owner}`. The start matters: beside an owner whose
report reads `health` `unhealthy` and holds no serving entry of the shard, the loop reads no named standby
silent for a missing wait entry and names no other host, so the standby's nomination finds no process to take
the shard. Where the
read finds no entry of the owner for the shard, go to [step 2](#step-2-read-the-owners-recovery-fields) with
the shard record alone: step 2 makes the lookup and its Deviation, once. An entry that names another owner,
volume or tenure than the record is no entry of this shard: record the mismatch and escalate to
`{escalation_owner}`.

- The entry reads `entries.phase` `held` or `parked`: go to step 2
  with the entry, whatever `entries.serving` and `entries.refusal` read, since such an entry can keep the serving
  state of the tenure that ended. Step 2's Precondition admits this referral.
- The entry reads serving, `entries.phase` neither `held` nor `parked`, and `entries.refusal` reads null: that is what the owner's process published, and not its state at the seal or now. It does not show
  that a refusal cleared, and a host report is not ordered against a status by itself. Nor does one report show that
  the process still runs ([the serving check](README.md#the-serving-check)). Record the entry. The shard's pass ends on a later usable document, read from the same state directory and new by step 1's rule, whose row of the shard reads `class` `Served`, once the owner that the record names passes the serving check too: the class of an owner that withholds its reads is `Served` as well. Where the owner passes and the row stays `Blocked`, another blocker stands, such as an impaired volume: end this pass and take that blocker by [step 1](#step-1-find-the-blocked-shard). In every other case the pass stays open to the bound until both do.
- The entry reads another state than serving: the owner has yet to serve. Go to step 2
  with the entry; step 2's Precondition admits this referral. Where the entry names no
  `entries.recovery.check`, its `entries.recovery.outcome` reads `running` or `completed`, it reads neither
  withdrawn, closed, held nor parked, and no row of step 3's table matches it, the recovery is still in
  progress, as an attempt that still runs with no `recovery-stuck` ticket and a bring-up that has not ended
  are, and step 3's Deviation does not apply. An entry that names a check which no row of the table holds
  takes step 3's Deviation at once. Record the entry in progress with its `entries.recovery.outcome`, `.attempts` and `.age_us`, and read the
  owner's entry again on each report that is new by step 1's rule. An entry that gains a label of step 3's
  table goes to step 3 with it, and `recovery-stuck`, where it fires, opens
  [Stuck attempt](#a-recovery-attempt-that-runs-too-long). The shard's pass ends on a later usable document whose row of the shard reads `class` `Served`, once the owner that the record names passes the serving check too. Where the owner passes and the row stays `Blocked`, another blocker stands, such as an impaired volume: end this pass and take that blocker by [step 1](#step-1-find-the-blocked-shard). In every other case the pass stays open to the bound until both do.
- The entry reads serving and `entries.refusal` reads `admission`: the owner's serving window is closed.
  On a shard of single reach the window follows the owner's shard-record reads (RECORD-WINDOW in
  `failover/serving.rs`): where the entry's `entries.store.unavailable` rose, open
  [RB-store-degraded](RB-store-degraded.md). Otherwise escalate to `{escalation_owner}` with the entry, the row
  and each `age_us` read.
- The entry reads serving and `entries.refusal` reads another label: escalate to `{escalation_owner}`
  with the entry and the row.

## A stopped takeover

`takeover::Next::Stop` ends an attempt that committed nothing and issued no device command; the standby wait counts
the `takeover` attempt at its start, records `refused` with its check and `next = stop`, and waits again
(`host/recover.rs`). Where the wait's next role read publishes a status
([What the code does](#what-the-code-does)), that status carries the attempt as kind `takeover`
with outcome `refused`, its check and `next` `stop`, except where the publication sees three or more completed host-local checks in a row refused, whose refusal takes its place: that entry reads check `local`, no tenure and no count, and shows nothing of the stopped attempt. If a later host report includes a
tenure or final held entry built from the same process's recovery status for this volume, it shows the cumulative
count, not a history of stops. No row reads a stopped takeover as such. One check pages through its own row: a
takeover that stops on a record that names suffixes and no checkpoint (`Check::SuffixOnly` in
`failover/takeover.rs`) carries the check `suffix-only`, and the row `suffix-only` pages on the first report
that carries it. Go to [step X1](#step-x1-confirm-the-record) with that entry. The detector nominates the
standby again while the owner stays failed and the standby's agent reads its own clock trusted; with that clock
untrusted the agent nominates nobody (`Decline::ClockUntrusted` in `failover/arbiter.rs`), its reports show a
suspected peer in `detector.peers` beside a `detector.nominations` that stands still, no row names the cause,
and the operator writes down both fields from two reports of one writer boot for the escalation below. For
every other check no decision names an operator exit for a
stopped takeover: any operator step reads `TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with the shard's `target`
from step 1 and, if available, the standby host's `detector.nominations` from successive reports of one writer
boot. That count is for nominations across the host's shards, not for stopped takeovers of this shard.

## A host that serves below the record's tenure

`stale-serving` (page, from the ownership guide) counts a host whose fresh report reads serving for a shard at a
tenure below the shard record's `(g, 2E)` for longer than the fresh window (STALE-SERVING in
`failover/report/status/build.rs`), so a predecessor's last report from before a takeover or a restart ages out first.
A serving tenure withdraws when its own shard read shows another `(g, owner, E)` (`Cause::Flipped` in
`failover/serving.rs`; `entries.withdrawal` reads `flipped`); a host that keeps reporting serving has not read the
record since. The row fires where the zone's count starts and again at each status whose count is above the last one
read (`again` 0 of the row in `failover/report/alarms.json`), so a second pair pages beside the first. A counted pair
stays in the count while its host's reports have stopped, and leaves it once the loop reads the host lost, a later
report no longer holds the entry, or the directory leaves the host out. So a pair whose host stays silent on a running
instance keeps this page standing until a person brings one of those three ends about. A pair not yet counted when the
reports stop counts nothing. A status whose `complete` reads all four sources false, of a tick whose directory file
the loop refused or could not read, views no host: it carries `part.stale_serving` and `part.stale_oldest_us` as the
last tick that viewed the hosts left them, so judge each pair from the hosts' reports, and a pair whose host withdrew
meanwhile leaves the count on the first tick that admits a directory.

### Step V1: Compare the host with the record

- **Effect:** READ-ONLY
- **Precondition:** `stale-serving` paged for the zone: the evaluator read `zones.stale_serving` above 0.
- **Target proof:** each stale pair of host and shard, found from the reports: `status.json` prints the zone's
  count and its oldest age as `part.stale_serving` and `part.stale_oldest_us`
  ([reading the reconciler status](README.md#reading-the-reconciler-status)), and no member of the document names
  a host or a shard. Record both with the document's `tick`. The page carries no count: the alarm record
  names the row, the series, the time and the severity (`Fired` of the reference evaluator in `failover/report/alarm_tests/mod.rs`). A pair is a host entry
  that reads `entries.serving` `serving` with an `entries.tenure` `(g, a)` below the `(g, 2E)` of the shard record
  of its `entries.shard` ([reading a store record](README.md#reading-a-store-record)): a lower `g`, or the same `g`
  and a lower `a`. `kestrike-record 'shard#<shard>'` prints `g` in its `generation:` line and `E` in its
  `attempts:` line. An entry whose shard record cannot be read or decoded stays unjudged, and the Deviation's
  escalation applies.
- **Action:** take the hosts the directory lists for the zone, a retired host included (the command that lists them
  under the read role: `TBD - BLOCKS EXECUTION`; the directory file is unreadable to it), and keep those whose report
  advanced within the fresh window ([reading a host report](README.md#reading-a-host-report)). On each, list the
  entries that read `entries.serving` `serving`; read the shard record of each and compare the tenures. Where that
  finds fewer pairs than the count, do the same with the last report of each host whose report no longer advances: the
  count keeps a pair whose host fell silent. For each pair found, read the host's `entries.serving`, `entries.store`
  and `entries.withdrawal` over several reports; read `part.stale_oldest_us` in `status.json`, as the target proof
  states.
- **Expected invariant:** at least `zones.stale_serving` pairs, since a pair counts only after the loop has seen
  it for longer than the fresh window; the count is `part.stale_serving` of the document the target proof
  read. For each pair the record names a later generation, another owner or a
  later `E`. A flip writes `g + 1` with `E = 0` and the spare's host as owner (`flipped` in `failover/flip.rs`),
  which can be the host that owned the earlier generation, so a pair at the earlier generation is stale under
  the same owner. The host's store reads fail or lag.
- **Timeout:** `{stale_wait}`.
- **Deviation:** the host withdraws on its next report: the condition ended; record it. No fresh report of a pair's
  host arrives: the count keeps the pair, which has not ended, and its process can serve on. `host-silent` rings
  beside it and names no host, so keep this page open under the pair's host. It ends with a later report of that host
  that reads the shard withdrawn or not at all, or with the host's instance listed terminated. Until then escalate to
  `{escalation_owner}` with the last report that held the entry, the shard record and the instance's listing. No pair
  is found while the next status still counts one: escalate to `{escalation_owner}` with the status and the reports
  read. A document of a format below 5 prints no `part`: read the next tick's document, and where none of format 5 or
  above arrives inside the timeout, record the pairs found and that the count was not read, escalate to
  `{escalation_owner}` with the page and the reports read, and stop; a pair found still goes on to step V2 on its own
  record and entry, which that step reads again.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the record and the entries.

### Step V2: Stop the stale process

- **Effect:** IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED
- **Precondition:** step V1 holds past `{stale_wait}`; `{approver}`, not the requester, agrees.
- **Target proof:** for one pair of step V1, a shard-record read and two host reports that advance, all issued right before the
  stop, show two claims of service for the same volume (`entries.serving` `serving`, `entries.phase` neither `held` nor
  `parked`) at the one tenure step V1 recorded, below the record's
  `(g, 2E)`: one report alone can carry the last status of a process that ended, and two claims show no admitted read. The stop addresses the live incarnation of that tenure only. If the entry withdrew, changed tenure or volume, or the
  stop cannot be bound to that incarnation apart from a newer one on the host, do not stop; return to step V1.
  List the other shards the host owns whose records name a standby on another host. The host agent judges the
  stopped process by its own last synced record (HOST-HEALTH in `host/agent.rs`): while that record names the host
  owner of the volume and a standby on another host, the stop can turn the host-wide health bit false and move the
  stopped process's shard, each listed shard that the host's unhealthy heartbeat leaves out, and every listed
  shard once the host's heartbeats stop. The agent's record can read so when the shard record still names this host owner at a later `E`,
  and when the shard record names another owner or a later generation while the agent's sync is behind it, as the
  host's reads are in step V1. The host report holds no field of the agent's last synced records, so treat every
  stop as this case. Abort when the list holds more than `{stall_stop_max}` shards or a shard whose standby is not
  live: do not stop; escalate to `{escalation_owner}`.
- **Action:** stop the host's owner process for that shard: `TBD - BLOCKS EXECUTION` (no owner process or
  supervisor ships on this tree). A stop request ends the process `Exit::Stopped` after the turn's own status
  publication, and its teardown publishes nothing (`serve` and `teardown` in `host/serve.rs`), so the agent keeps
  the stopped process's last status, which reads `serving` for the process this step stops. Its next incarnation
  reads its role from the records: a host the record names standby or in no role enters the standby wait, a host
  the record still names owner at a later `E` runs the same-host restart, and a process whose volume a flip left
  behind at the earlier generation reads that volume retired and parks (`Role::Retired` in `host/recover.rs`,
  `Exit::Retired` in `host/exit.rs`): it keeps running with no device and rereads its role. In the case the
  target proof names, the health bit reads false once that last status is older than
  `RESTART_GRACE_US` (60 s, `healthy` in `host/agent.rs`) and no next incarnation has published a status of that
  volume, or as soon as the next incarnation's restart reports a hold. The standbys then take the listed shards
  over as in [a held owner on a live host](#a-held-owner-on-a-live-host).
- **Expected invariant:** `zones.stale_serving`, the zone's count of stale pairs (`finish` in
  `failover/report/status/build.rs`), no longer counts the stopped pair. The agent seals a process's status into
  the host's report only while the status is fresh, `STALE_US` (3 s) after it arrived (`seal` in
  `host/agent.rs`), so the stopped process's entry leaves the report then: a fresh report of the host no longer reads the
  shard serving below the record's tenure, and `part.stale_serving` of `status.json` falls by one while the
  other pairs of step V1 stand. A host with no fresh report shows neither: read it by step V1's Deviation. At most one takeover per nomination; the volume stays. While the host part's
  `health` reads `healthy`, the owners of the host's other shards keep serving.
- **Timeout:** `RESTART_GRACE_US` (60 s) plus `{takeover_wait}` for every stop: `health` can read `healthy` until the
  grace has passed and fall after it. A reported hold can turn it `unhealthy` before the grace ends.
- **Deviation:** the stopped pair still counts: a fresh report of the host still reads the shard serving below
  the record's tenure, or `part.stale_serving` did not fall while the other pairs stand:
  escalate to `{escalation_owner}`. A count above 0 that the other pairs of step V1 explain is no deviation.
  `health` reads `unhealthy` and no takeover follows: follow step H1's deviation.
- **Retry or reconcile:** do not repeat the stop on another host.
- **Rollback or roll-forward:** none. A committed takeover names the standby owner at `E + 1` with no standby
  (`taken_over` in `failover/flip.rs`), and restarting the stopped process returns none of it. Roll forward: the
  host's next incarnation reads its role from the records; a host the record no longer names owner takes no tenure.
- **Evidence:** both persons, the list of affected shards, the host part's `health` read after
  `RESTART_GRACE_US` has passed since the stop, the record before and after.

## A lost owner whose standby cannot gather a quorum

`quorum-unreachable` (page, slug `RB-quorum-unreachable`): a shard row reads `Protected` with the blocker
`QuorumUnreachable`. The loop reads the shard's owner lost or silent, and the hosts its named standby can draw probers from
stand in fewer than two partitions (QUORUM-PREMISE in `failover/zone_loop/plan.rs`; `QUORUM_MIN` is 2). A silent
owner is one whose host reads unknown with its last report silent past the fresh window, or in conflict, on a tick
whose read of that host's report answered (`Zone::quorum_unreachable`). A host that seals no report beside an
instance the control plane lists healthy reads unknown for as long as that lasts, and only its standby's takeover
ends its tenure. The
possible probers are the hosts outside the owner's partition, other than the owner and the standby, that do not
read lost; a retired host counts as one only while a shard record names it owner or standby and its instance
still runs. A prober counts only where it can answer, and
two readings take a host out beside a lost verdict. The first is a fresh report of the host that shows its
self-suspicion, `detector.self_suspect_us` above 0: such an agent answers a DEAD reading UNKNOWN
(PROBE-OUTSIDE-PARTITION in `host/agent.rs`), so the standby counts no vote of it. The second is an unknown
verdict with the host's report silent past the fresh window, on a tick whose read of that report answered: the
host seals no report, and the loop takes its agent for silent too (`probes` in the plan). A host whose datagrams
reach no peer while it hears every peer suspects nobody and not itself, and its reports arrive, so it stays
counted: only its peers' counts of suspected peers show it, and those name no host. Where such a host keeps a
standby from its quorum, the row reads `StandbyStalled` once the standby's nomination is due
([a lost owner whose standby does not act](#a-lost-owner-whose-standby-does-not-act)). Every valid quorum counts at least two
partitions, so the standby gathers fresh replies from fewer partitions than any quorum counts, and a nomination
can form only from votes it already holds within their lifetime. The page fires where the zone's count of such shards
starts and again at each status whose count is above the last one read (`again` 0 of the row in
`failover/report/alarms.json`), so it can stand for one shard more than the last page: step Q1 reads the rows. A failed
read of the owner's report takes the shard out of the count on that tick, unless the directory retired that
host. On a tick whose read of a host's report fails, the second reading does not hold for that host: it
counts as a possible prober, and a shard whose premise rests on its silence leaves the count on that tick
alone, under a `reports` flag that reads false. On the ticks that follow, a lost host whose report read failed
reads unknown behind answered reads until a silent window has been answered anew, and stays out through it, so
the row pages no second time for it. The blocker names
the condition: the loop plans
no step for it and moves no ownership. The loop's choice of a standby reads the same count: among the candidates
it can take, it names one whose possible probers span two partitions ahead of every one whose probers span fewer,
for a standby need and for a fresh need (`Zone::choose_under`). Ahead of that count it names a candidate whose
fresh report shows its self-suspicion behind each that does not: such a host publishes no nomination, whatever
its probers, and the count for it rests on hosts it does not hear. How many partitions a zone needs for the
premise to hold behind one host that cannot answer stands under
[the directory file's partitions](../../agents/reconciler.md#the-partitions-a-zone-needs). A named standby whose possible probers come to
span fewer than two partitions beside a live owner keeps its role: the loop designates no successor for it, and
its row reads `Protected` with no blocker until the owner reads lost or silent. Behind a restart of the
reconciler, an owner whose first report the new loop has not taken inside the fresh window reads unknown and
silent: where its standby cannot gather a quorum, the row reads `QuorumUnreachable` and the page can fire once,
and the blocker leaves the row on the tick that takes that owner's report. Where the takeover fence has ended the owner's attach already, the standby
needs no further nomination by its detector: behind the owner's mark its process starts a takeover at each role read
(`stand_by` in `host/recover.rs`), whatever its probers answer. The first one that finds each other displaced host of
the volume record marked as well, or its entry gone, takes the shard over, and each earlier one refuses `unfenced`
with no write, which keeps the fence going. The premise is the loop's view of the directory and the host evidence; it
reads neither the configured quorum, the agent's probe keys, its accepted placement nor the votes it holds. A
standby that suspects itself reads `SelfSuspect` ahead of this blocker
([a host that suspects itself](#a-host-that-suspects-itself)).

### Step Q1: Read the premise

- **Effect:** READ-ONLY
- **Precondition:** a shard row reads `Protected` with the blocker `QuorumUnreachable`.
- **Target proof:** the shard, named by its row.
- **Action:** read the shard's row and `verdicts` in `status.json` on later ticks
  ([reading the reconciler status](README.md#reading-the-reconciler-status)). Read the row's `closed` on each of
  them: where it reads `EntryCap`, the volume record has no row for a mark the takeover fence owes and the
  ticket `attach-closed` does not count the row, so open
  [RB-attach-slots step 1](RB-attach-slots.md#step-1-name-the-bound) beside this step.
  The zone's hosts and their
  partitions are the directory's; the command that lists them under the read role reads
  `TBD - BLOCKS EXECUTION`, since the directory file is unreadable to it.
- **Expected invariant:** while the blocker stands and the owner's latest entry reads live, the loop plans no step
  for the shard and the record keeps naming that owner. The blocker fences nothing. Where that entry reads ended,
  the fence has started: the loop goes on with it, and the record names the standby
  owner once the mark of every displaced host stands.
- **Timeout:** `{takeover_wait}`: the fence's mark, ahead of which no takeover writes, stands two settle
  periods and two ticks behind the loop's detach at the earliest, 620 s at the default configuration.
  Where the volume's listing already omits the instance the loop requests no detach, and no call starts that count: read the recorded mark and the listing, as [step T2](#step-t2-stop-the-stalled-owner-process) states.
- **Deviation:** the row reads `Unobserved`, or it reads another blocker or none on a document whose `complete.store`,
  `complete.instances` or `complete.reports` reads false: the document does not judge the premise, and the page does
  not ring a second time when the row returns. Keep this step open, take the unread source by its own ticket, and read
  on to the first document in which the three read true. The row no longer reads `QuorumUnreachable` on such a
  document: record it. For `SelfSuspect` follow the branch below;
  otherwise resume this shard's pass at step 1. If the pass reaches step 2, take its owner-entry read and use
  step 3 for the fields it obtains. A `Protected` row with no blocker is not itself a reading of that entry. The row reads `SelfSuspect`: follow [a host that suspects itself](#a-host-that-suspects-itself). The
  blocker stands past the timeout: go to step Q2.
- **Retry or reconcile:** read the next document.
- **Rollback or roll-forward:** none.
- **Evidence:** the rows and the verdict counts.

### Step Q2: Restore the standby's probers

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step Q1, with the blocker standing past its timeout.
- **Target proof:** the zone's hosts and their partitions.
- **Action:** `TBD - BLOCKS EXECUTION`. The remedy is open because the loop plans no step for this blocker: no
  command of this procedure moves the shard or gives the standby a prober. For the same owner and named
  standby, the premise clears when the owner's host reads live again or possible probers again span at least two
  distinct partitions outside the owner's partition. The loop excludes the owner and the standby; outside the owner's partition, possible probers are hosts
  that do not read lost, whose fresh report shows no self-suspicion and that do not read unknown behind an
  answered read with a report silent past the fresh window, and retired hosts not shown down by the evidence
  apart from retirement. This tree has no
  procedure that returns
  one lost host: [RB-host-replacement](RB-host-replacement.md) retires a host and needs a handoff and a capacity
  proof, and [RB-zone-return](RB-zone-return.md) returns hosts that stopped together. Where every remaining host
  stands in one partition, every lost or silent owner whose standby draws its probers there reads `QuorumUnreachable` until
  the directory lists hosts in more partitions. The directory's partitions, whose read is blocked, decide which
  case holds. Escalate to `{escalation_owner}` with step Q1's evidence.
- **Expected invariant:** ownership stays as the records name it.
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.

## A lost owner whose standby does not act

A shard row reads `Protected` with the blocker `StandbyStalled`. The loop reads the shard's owner lost, and its
named standby, on a host that reads live, does not take the shard over, for one of three causes that the row does
not tell apart (`Zone::orphaned` in `failover/zone_loop/plan.rs`). In the first, the standby's last report reads
`detector.clock` `untrusted`: its detector declines every nomination while its clock holds no trusted sample
inside the arbiter's clock age (`Decline::ClockUntrusted` in `failover/arbiter.rs`). In the second, no report of
the standby's host that the loop accepted inside the silence bound holds the standby's wait entry for the shard
and its active volume (`ZoneLoop::silent`), as where the standby's process has
stopped or its wait seals the entry of a refused local check. The second cause reads no clock: a report that
states `detector.clock` `trusted`, or no clock, gives the blocker all the same once the bound passes with no
wait entry. The wait entry is the proof of a wait (`evidence::waits` of the zone loop): an entry of the
shard and its active volume with `entries.phase` `standby`, `entries.role` `standby`, `entries.named` true and
`entries.readiness` other than `detached`. The blocker names the condition and moves no ownership, and no
alarm row reads its count, `zones.blockers.standby-stalled`. Inside the bound of the third cause the loop plans
no step for it. Past that bound the loop names another host for the standby's place
([the loop names another host](#the-loop-names-another-host-for-the-standbys-place)), whichever of the three
causes holds. The shard is unserved, so the rows of an unserved shard fire for it:
`shard-unserved` pages for it at its own bound, 1,083 s at the default configuration. A row
under QUORUM-PREMISE reads `SelfSuspect` or `QuorumUnreachable` ahead of this blocker
([a lost owner whose standby cannot gather a quorum](#a-lost-owner-whose-standby-cannot-gather-a-quorum)), and a
row whose active volume's record names another shard reads `ForeignVolume` ahead of it
([RB-shard-unserved](RB-shard-unserved.md#step-3-read-a-volume-record-that-names-another-shard)). A row whose
`closed` reads `EntryCap` carries `AttachClosed` in its place
([RB-attach-slots](RB-attach-slots.md#step-1-name-the-bound)). A tick whose
instance listing fails reads neither host lost nor live: its row carries another blocker, and the next tick
that lists the instances reads `StandbyStalled` again. The silence bound keeps counting through such ticks only while
the last survey that read both hosts lies inside the fresh window, 30 s at the default, so three failed
listings in a row at a tick of 10 s start the bound anew. The silence bound also starts anew where the owner's held
report reads `Unhealthy` with no serving entry of the shard, and where the owner reads live again. That return
starts it anew once for a silence: the standby reads `StandbySilent` only once a whole bound passes behind the
owner's first return with no wait entry, and a later return with no wait entry read since counts from the
first.

In the third cause, the standby's reports state no nomination of the shard's record for two silent windows and
one fresh window on the loop's clock, 150 s at a report period of 10 s (`ZoneBounds::nomination_due_us`), whatever keeps
the standby from one. The loop counts that time for one record `(g, owner, E)`, one standby and one active
volume. It counts under an owner that reads lost alone: a silent owner, which the quorum premise takes with a
lost one ([a lost owner whose standby cannot gather a quorum](#a-lost-owner-whose-standby-cannot-gather-a-quorum)),
starts no count, and neither does an owner that the directory lists `retired` while its instance runs with
passing checks, whether or not its reports arrive. The count starts at the first tick that reads the owner lost and the standby live with its pair
enrolled, where the standby's report states no nomination that the takeover's fence would act on and the owner's attach
of the active volume has not ended (`takes_over` in `failover/zone_loop/plan.rs`, `ZoneLoop::silent`). The time between two ticks in a row counts where both
read that state and lie at most one fresh window apart. A tick that reads the owner other than lost or the
standby other than live, or whose read of
the standby's report fails, adds nothing, and the third cause names the shard on no such tick. A
nomination that the report states, the end of the owner's attach, an owner that reads live, a standby that reads
lost or reports its own suspicion, and a row that reads `QuorumUnreachable` each end the count, and the next
tick that reads the state starts it at nothing. Another `(g, owner, E)`, standby or active volume starts it at
nothing too, and so does a reconciler that starts. The bound stands for the time a standby's detector needs:
one silent window for its onset count and one probe cycle, one more for a retry, and the fresh window for the
report that carries the refused takeover. The service reads no agent's detector window and compares nothing. In
a zone whose agents need longer, the row carries the blocker before the standby acts and loses it when the
nomination arrives.

The act goes by the cause. Read the standby host's fresh report
([reading a host report](README.md#reading-a-host-report)): `detector.clock`, and the entry of the shard's active
volume with `entries.phase` `standby`, `entries.role` `standby`, `entries.named` true and `entries.readiness`
other than `detached`. An `untrusted` clock takes the repair of that host's clock source. A wait entry that two reports of that host lack, of one `writer.boot` and a higher `sequence`, takes the start of the standby's process there, and only where the supervisor on that host answers that none runs: a standby that refuses at its local check runs on, and its entry reads `unrecorded` once three checks in a row refused. Where the clock reads trusted
and the wait entry stands, read that entry's `entries.recovery`. A `kind` `takeover` with the `outcome` `refused`
and a `check` other than `unfenced` is a takeover that stopped ahead of the fence's check, which the count reads
as no nomination: go to [a stopped takeover](#a-stopped-takeover). With the check `unfenced` the standby states
its nomination and the loop cannot date it, as where two reports of that host come more than one report period
and one tick apart: escalate to `{escalation_owner}` with the times of two reports. With neither, the third
cause holds: the owner's host is gone, the standby's host is live, its
process waits, and its detector publishes no nomination. Read `detector.peers` and `detector.nominations` of
that report in two reports a report period apart. `detector.peers` counts the peers that the standby's detector
counts as suspected for its own self-suspicion, of those it tracks, and names none of them. `detector.nominations` counts the
nominations it published since its agent started, over all its shards. Where `detector.peers` counts no
suspected peer, the standby's detector holds no such suspicion of the owner's host: the loop reads that host
lost by its reports and its instance, and the detector reads it by its heartbeats and its probers' votes. Where
it counts a suspected peer and `detector.nominations` stands still, the standby's arbiter declines the
nomination, as it does where it gathers no quorum of DEAD votes (`Decline::Quorum` in `failover/arbiter.rs`).
Then read each other host's fresh report. A `detector.self_suspect_us` above 0 is a host that suspects itself:
it answers a DEAD reading UNKNOWN, so the standby counts no DEAD vote from it
([a host that suspects itself](#a-host-that-suspects-itself)). A `detector.peers` that counts more suspected
peers than the hosts the loop reads lost, on each host that tracks the standby, fits a standby whose heartbeats
and probe requests reach no peer while its reports reach the store; the count names no host, so it shows that
and proves nothing more. Where the row reads `Enrolling` with the need `Fresh`, the loop is naming another host
and the shard is served once that host's takeover commits; read the row again one bound later. Where it reads
`Protected` with the blocker past the bound, one of the four states of the next subsection holds. No decision names the operator's act for any of the three repairs: each reads
`TBD - BLOCKS EXECUTION`; escalate to `{escalation_owner}` with the
shard's `target` from step 1, the standby's host and the readings. The row loses the blocker of the first two
causes once the standby's report holds the wait entry and states no `untrusted` clock, and of the third once
that report states the nomination or the count ends as stated above. A standby that nominates then takes
the shard over on its detector's nomination.

### The loop names another host for the standby's place

Past the same bound the loop acts (LOST-OWNER-SUCCESSOR in `ZoneLoop::silent`, `Zone::need` in
`failover/zone_loop/plan.rs`). The act and the
blocker share the bound because both wait for one thing, a sound standby's stated nomination, and a standby
that has stated none for that time is the one the row names. A shorter bound for the act, one silent window
and one fresh window, names another host beside a standby that is heard again and takes its shard inside the
blocker's bound (`a_standby_that_is_heard_again_inside_the_bound_takes_its_shard_with_no_blocker` in the fleet's
`lost_owner_tests`). The act's clock is the stricter of the
two. It counts an unbroken run of ticks that each read the state of the third cause and the report source whole
beside the standby's host: every report read answered, and every other host heard inside the fresh window or
read lost. A gap between two ticks past the fresh window, one read that fails or is refused, a second host that
is silent, another record, standby, volume, enrollment or boot of the standby's reports, a tick that reads the
shard in another state than `Protected` or `OwnerUnknown`, and a reconciler that starts each start the whole
bound anew. So an outage of the reports, whole or in part, moves no standby, and the row can carry the blocker
while the act still waits. A report that shows the standby's own suspicion ends the blocker's count and not the
act's: such a row reads `SelfSuspect`, and the loop acts on it once the bound has passed.

The act fails the standby for its census slot and nothing else. The loop reserves a host that holds no attach
entry in the active volume's record, records and requests its attach, and designates it by the shard record's
exact-version write once its pair is enrolled and its report holds its own wait entry; the row reads
`Enrolling` with the need `Fresh` and keeps the blocker until that write. Each step is planned on a tick that
reads the state again, and the reservation and the designation each read the record again: a standby that
states its nomination ahead of the designation keeps its name, the fence ends the owner's attach for it, and the
reserved host is designated for nobody. A standby that the record no longer names takes nothing over, since its
takeover's compare-and-swap names it and the fence follows the named standby alone. The record's
compare-and-swap, the detector's quorum, the device's generation and the takeover's fence decide who owns, as
before. The new standby has the whole bound for its own first nomination.

The active volume's record is the loop's memory of the hosts it tried. A lost owner drops no pair and this rule
ends no attach, so each host the record named standby under the loss keeps its entry until the takeover's
fence, and a reconciler that restarts reads the same entries. No host is named a second time, the first standby
among them. A volume holds three live attaches, the lost owner's, the first standby's and one successor's, so
one loss takes one successor; where a standby was replaced once beside a live owner
([a standby whose host is silent beside a healthy instance](#a-standby-whose-host-is-silent-beside-a-healthy-instance))
that replacement holds the third place, and a later loss beside a successor that states nothing gets no host.
That limit of one replacement a shard stands as it is for a live owner, where the capacity end frees a place.
The act's starts count with those of a silent standby's successor against one share of the attach start
window, half of `attach_starts_per_window`.

Five states stay with a person, and the row keeps the blocker of each:

- **The time inside the bound.** 150 s at the default, counted anew behind each gap. Nobody serves the shard.
- **A lost owner beside a standby whose host reads unknown.** The row reads `StandbyUnknown` with
  `LossUnconfirmed`, and the loop names nobody ([step 1](#step-1-find-the-blocked-shard)).
- **No eligible host.** Every other host is lost, retired, draining, under a move, at a limit, or holds an entry
  of the volume. The row reads `Protected` with `StandbyStalled` and an empty plan.
- **No free attach.** The volume holds three live attaches. The row reads the same, and the loop ends no attach
  for it: an attach leaves by the takeover's fence, or by the end of a host that reads lost or is retired.
- **A listing that omits the standby.** The provider shows no attachment of the standby's instance and refuses
  each new request for it. Each whole listing that omits the instance starts the bound anew, so the loop names
  nobody, and a host that stands reserved in the standby's place takes no step. The row reads `Enrolling` with the
  named standby and plans its `Attach` alone. Nobody serves the shard until that attach is listed.

A row under QUORUM-PREMISE, a row whose `closed` reads `EntryCap` and a shard at its move bound keep their own
blocker and get no successor.

## A standby whose host is silent beside a healthy instance

A row of state `StandbyUnknown` under the blocker `LossUnconfirmed`, whose owner reads live, can name a standby
whose host sends no report while its instance lists `running` with both status checks `ok`: its programs
stopped, or its paths to the store and to its peers are cut. Such a host reads unknown and never lost, so no
loss evidence ends the state. The loop ends it on its own clock (QUIET-HOST, which UNKNOWN-BLOCKS in
`failover/zone_loop/plan.rs` names). Once `standby_silent_us`, 93 s at the default, has passed on the loop's clock
behind that host's last accepted report, with the owner read live with its live attach of the active volume and
the report source read whole on every survey of that time, the row carries `StandbySilent` and the plan reserves
another host. The reserved host's attach, enrollment and designation follow as for a standby with no wait entry
([the `standby-silent` row](RB-route-standby-capacity.md#decision-table)). The silent standby stays named until
that designation. Its attach stays behind it as well: the rule ends no attach, so the volume then holds the
owner's attach, the silent host's and the successor's.

While the standby still reads unknown, each later step of the reserved host rests on the same reading: its
attach record, its attach and its designation are planned only on a survey that reads the standby silent in this
way. A standby whose host reports again and reads live is displaced by the older rule, which asks a live standby
and no such proof, and the reserved host's steps go on. A doubt of the report source behind the reservation
pauses them. The census entry stays, and the plan holds no step of the reserved host meanwhile. On a survey
that reads the shard's record the row reads `StandbyUnknown` with `LossUnconfirmed`, unless a state that the
plan reads ahead of the standby stands, as `VolumeImpaired` does; on a survey that reads no directory or leaves
the shard's record unread the row reads `Unobserved`. The pause stands on each survey that keeps the run of the
silence short of its proof: one that reads the owner live and the standby's host unknown beside a healthy
instance, and, behind such a survey, one that reads no directory, no instance listing or no record of the
shard. A survey that reads the owner other than live beside a whole instance listing ends the run and the pause
with it, as an outage of every host's report does once the owner's last report is older than the fresh window,
and the reserved host's clocks run from then. Each survey of the pause decides two things for the reserved
host's slot from what it reads itself, and keeps no reading of an earlier survey. It withholds the enrollment:
on a survey that reads the shard's record the slot holds no unit of `enroll_inflight_max`, whatever the row
shows, also where the reserved host holds an enrolled pair. And it stands the clocks of a reserved host that
holds no enrolled pair, the clock of its census slot and the clocks of its attach request, so that host is
charged none of that time. Two readings take a slot out of the pause for the survey that makes them. A
reserved host that the survey reads lost, or that the directory lists draining or retired, is judged by that
at any time: the clocks of its attach run inside a doubt as well, and the stuck bound makes its end eligible.
The bound ends no attach by itself, and an entry that binds an instance and that no pair key of another
entry pins waits for neither the bound nor a
listing: the plan ends it on the first survey that reads its host lost or listed draining or retired, an
enrolled pair beside an owner that does not serve deferring that end (`Zone::ended` in
`failover/zone_loop/plan.rs`, which asks `end_ready`). An entry that binds no instance ends at the stuck bound, and only where its end
binds one: the directory lists a row for the host whose instance no entry of the record binds, and a whole
listing of the volume holds no attachment ID that the record's entries leave unaccounted for. An end that has
its instance and reaches its read of the volume on a tick that
holds no listing of the volume waits `Unlisted` and goes on once a listing reads, and on a tick whose
write budget is spent it waits `Budget`. An end that binds nothing is refused with a listing or with none: the outcomes read
`Alarm(Binding)` on the `End`, or `Alarm(RowMismatch)` where a host's report contradicts its directory row, on
each tick that reads the shard's record outside warm-up and a transfer's hold of the shard;
the attach stays live and the capacity stays taken. Read that refusal and repair the binding or the listing as
[RB-attach-slots](RB-attach-slots.md) states; a wait ends no refusal, and neither does a listing read again. A host that the older road of the next
paragraph reserved keeps its clocks, its attach requests and its unit on each survey on which that road goes
on: the slot's clock still fails the named standby, the owner reads live and a whole listing of the volume
omits the standby's instance. A survey that shows that instance in the listing again ends the road, and the
pause holds from that survey. A survey that leaves the shard's record unread reads no such road: it stands
the clocks of a reserved host that it reads neither lost nor retired, whatever an earlier survey read of that
host. The steps go on once the bound has passed again behind the first survey that reads the
source whole.

One older road takes the role of a standby that reads unknown with no such proof: the attach bound of a named
standby whose instance a whole listing of the active volume omits (LISTED-STANDBY in
`failover/zone_loop/plan.rs`). Beside a live owner the slot's clock fails that standby `attach_stuck_us` behind
the first such listing, whatever its host reads, and the plan reserves another host
([RB-attach-slots](RB-attach-slots.md)).

The report source reads whole on a survey that read the directory, whose every report read returned a report
the loop accepted, the host's last accepted bytes again, or no report for a host of which the loop holds none,
and on which every other host of the zone holds a fresh report or reads lost beside a read instance listing
(REPORTS-WHOLE, the `Reports` of the loop). A host that the directory lists `retired` stands outside this
reading by that state alone: it publishes nothing, so a refused reply of its last bytes, a missing report of it
and its silence put the source in no doubt, on a survey whose instance listing failed as well. One unanswered
read of any host, one reply of a host outside that state that the loop refuses, a read that returns no report
for such a host whose report the loop holds, a second silent host, one failed instance listing beside a host
that reads lost by its ended instance, instance listings that fail for longer than the fresh window, and a new
loop each start the bound anew, counted from the first survey that reads the source whole again, so an outage
of the reports moves no standby. In `status.json`, a `complete`
that leaves out `reports` shows the first, a rise of a member of `events.refused` in the part marks the start
of the second where the journal's line `report of host <h>: refused` names a host that the directory does not
list `retired`, and `verdicts.unknown` above 1 shows the fourth.

Three limits. Two hosts of the zone silent at once move nothing, whichever shards name them. Each of the two
reads unknown, the report source reads in doubt beside both, and every shard that names one of them standby
keeps `StandbyUnknown` with `LossUnconfirmed` past the bound, with no `StandbySilent` and no reservation. A
person then reads, in `status.json`, `verdicts.unknown` at 2 or above beside a `complete` that lists `reports`
and `instances`, the count `zones.blockers.standby-silent` unchanged, and the same rows in every later document.
The act is on one of the silent hosts. Once one of them reports again or reads lost, the bound of the other
counts from the first survey that reads the report source whole beside it. The second limit: a host whose last
publication the loop refuses on every read keeps the source in doubt for the whole zone until that host
publishes a report the loop accepts or the directory lists it `retired`; the loop refuses a directory that
drops a listed host. The third: a report source that answers
a host's old bytes while that host publishes new ones reads as a stopped publisher, and the loop cannot tell
the two apart.

From the host's last report to the successor's designation the shard is one fault from no owner: its owner
serves, and no host waits to take it over. Five orders stay with a person, and the loop moves no role in any of
them:

- The owner is lost inside the bound. The row reads `StandbyUnknown` with `LossUnconfirmed` and the class
  `Blocked`, and the silent standby stays named.
- The owner is lost behind the reservation and ahead of the designation. The shard has no serving owner although
  a successor stands reserved, attached or enrolled, and the volume can hold three of its three attaches: the
  owner's, the silent standby's and the successor's. The row reads `StandbyUnknown` with `LossUnconfirmed` and
  the class `Blocked`, the record still names the silent standby, the `slot:` line of
  `kestrike-record 'standbys#<zone>'` names the successor, and the successor takes no further step, since the
  rule asks a live owner. Send this order to the escalation of step 1's Deviation at once, with the row, the
  record's owner and standby, the `slot:` line and the volume's attaches as read. The unserved state ends with
  any owner that the loop reads serving, and with nothing else. Three roads lead there: the silent standby's
  host reports again and its takeover commits; the owner's host returns and serves; or the silent host reads
  lost, behind which the shard has a fresh need and the loop designates a host for it, which takes the shard
  over. That host is the reserved one where it still stands on its slot, and another eligible host where the
  reserved host reads lost too or has failed for the slot: the loop then reserves, enrolls and designates the
  other. Follow the fresh need and the host that the `slot:` line names on each read, since that host can
  change. A verdict alone shows no service, a lost reading of the silent host among them. No runbook
  retires the
  silent host for this order: the
  steps of [RB-host-replacement](RB-host-replacement.md) ask that the owner of each shard whose record names the
  host standby serves, and refuse it here.
- The owner was lost first. The named standby takes the shard over where its takeover commits before its host
  falls silent. Otherwise the row reads as in the first order.
- The owner reads unknown or in conflict ahead of the reservation, or its attach of the active volume stands
  ended by a takeover's fence. The rule does not stand, the row keeps `StandbyUnknown`, and the bound starts
  anew on the first survey that reads the owner live with its live attach. Beside an ended attach of the owner
  the named standby is the one host that can finish that takeover.
- The owner is not ready behind the reservation. The reserved host's attach record waits `OwnerNotReady`, and
  where the owner reads other than live the row reads `StandbyUnknown` and the reservation stands.

In each of the five the act is on the silent host or on the owner's host.
[A lost owner whose standby does not act](#a-lost-owner-whose-standby-does-not-act) gives the readings of the
standby's host, and the Deviation of step 1 gives the escalation for a `StandbyUnknown` row of class `Blocked`.

A host that returns behind the designation holds no role. The shard record names another standby, a takeover of
that host refuses on that record, and the host serves and writes nothing for the shard. Its attach stays until
the host reads lost or retired, or until the capacity end of a full volume ends it for the successor of a later
standby ([RB-attach-slots](RB-attach-slots.md)). On a volume that already holds three attaches when the standby
falls silent, the row carries `StandbySilent` from the bound on. The capacity end then ends the attach of a host
that the record names in no role, where another host can take the place, and where no host can the row keeps
the blocker and every attach stays.

## A host that suspects itself

`self-suspect-host` (page, from the network guide): at least `self_suspect` peers held a suspicion at one tick with
no veto, no fresh declared reading and no return from a silent suspicion (a healthy heartbeat with fewer than two empty windows behind it, or as many as the heartbeat's delivery bound spans; a returned suspect counts all the same while `self_suspect` or more silent suspects have been heard healthy since their suspicion began), so the host suspects itself until a successful tick counts fewer at or after the deadline that the last such tick set, the arbiter's dwell behind it. Until then it publishes no
nomination, refuses revalidation and reports its repair demand (SELF-SUSPICION in `failover/detect/host.rs`). The
shards it stands by for keep their owners, but for a shard whose takeover fence has started: the loop goes on with
a fence that ended the owner's attach, and this host's process takes that shard over once the fence has marked
every displaced host, which reads no detector (`stand_by` in `host/recover.rs`). A failed owner whose fence has not started gets no takeover
from this host while the suspicion holds, and the reconciler shows the blocker `SelfSuspect` on such a shard.

Where most hosts of a zone page at once, they have one cause: their peers fell silent together. In a simulated zone
of 50 hosts that lost half of them, one a tick, the 47 hosts that then reported paged on one status, and no other
page came before the first shard passed its unserved bound 19 minutes in. Take such pages as one. Read
`part.hosts.silent` and `part.hosts.self_suspect` of `status.json`
([reading the reconciler status](README.md#reading-the-reconciler-status)) and record both in the first page with the
other hosts' names. Take step N1 once for the zone and escalate to `{escalation_network}` once. The ticket
`fresh-held-zone-host` says that the loop holds new attaches for the whole zone, and `shard-unserved` is the page that
names each shard whose service is gone.

The peers are the distinct hosts, other than the observer, named as owner or standby in the shard records of
its last accepted sync. A host lost earlier can count alongside one lost later: at the same tick both must
hold a suspicion without an ALIVE veto, a fresh declared reading or recovery from a declared hold, and a silent
suspect that returned counts only as the paragraph above states. Each tick
that counts at least `self_suspect` such peers starts the arbiter's dwell again.

### Step N1: Read the suspicion and its reach

- **Effect:** READ-ONLY
- **Precondition:** `detector.self_suspect_us` above 0.
- **Target proof:** the host part of the alarm's host.
- **Action:** read `detector.peers`. Read the shard rows whose `blocker` is `SelfSuspect`, and keep those whose
  shard record names the alarm's host as standby ([reading a store record](README.md#reading-a-store-record)):
  the plan sets the blocker for the standby the record names (`host_side` in `zone_loop/plan.rs`), and the row
  does not name that host, so the shards of another standby that suspects itself read the same.
  `kestrike-record 'shard#<shard>'` prints the record's standby in its `standby:` line, a host number or `none`.
  Keep a row whose record cannot be read or decoded as possibly this host's, and say so in the escalation.
  Read `closed` on each kept row: where it reads `EntryCap`, the volume record has no row for a mark the
  takeover fence owes and the ticket `attach-closed` does not count the row, so open
  [RB-attach-slots step 1](RB-attach-slots.md#step-1-name-the-bound) beside this step.
- **Expected invariant:** while the dwell lasts, the host starts no takeover but at the mark of a fence that has
  already ended the owner's attach. Read the owner entry of that shard and the volume record of its active volume
  ([reading a store record](README.md#reading-a-store-record)) ahead of calling a new owner a fault.
- **Timeout:** the arbiter's dwell.
- **Deviation:** a shard with a failed owner reads `SelfSuspect` past the dwell: escalate to `{escalation_network}`
  with the host and the zone of the `status.json` whose rows were read (its `zone` field). The host's partition
  is the directory's, and neither a host report nor the status holds it; the command that lists it under the
  read role reads `TBD - BLOCKS EXECUTION`, since the directory file is unreadable to it (step Q1): say in the
  escalation that the partition was not read.
  The count can fall below the threshold when a lost peer returns and its suspicion clears, or when an accepted
  sync no longer names a counted peer on any shard. If the count stays below the threshold, the reading clears
  on the first successful tick at or after the deadline set by the last tick that met the threshold. While the last
  accepted sync leaves `detector.peers` at 0 of 0, the agent has no detector deadline; do not wait for its reported
  dwell to fall. A row outlasting the dwell does not diagnose a network fault. If `verdicts.lost` is positive, or
  nothing read shows a network fault, include that zone count and send the escalation to `{escalation_owner}` as well.
  It does not identify this host's counted peers.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the fields.

### Step N2: Repair the network

- **Effect:** `TBD - BLOCKS EXECUTION`
- **Precondition:** step N1.
- **Target proof:** the host and the zone step N1 recorded; the host's partition, whose read is blocked as in
  step N1.
- **Action:** `TBD - BLOCKS EXECUTION`: no code consumes the host's repair demand, and the network repair is
  outside this repository. Escalate to `{escalation_network}`.
- **Expected invariant:** ownership stays as the records name it, but for a takeover whose fence had started (step N1).
- **Timeout:** none.
- **Deviation:** none.
- **Retry or reconcile:** none.
- **Rollback or roll-forward:** none.
- **Evidence:** the escalation record.
