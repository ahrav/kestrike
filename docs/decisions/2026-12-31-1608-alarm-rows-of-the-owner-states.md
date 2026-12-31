# 2026-12-31. The alarm catalog's `version` numbers its grammar and reads 2, `fresh-refused` keeps its filter, a serving claim of the zone status is an entry in present service, and the stall step is stated as it reads

Four rulings on the alarm rows of the owner states. Paths that start
with `failover/`, `host/` or `net/` stand under `crates/kestrike/src/`,
and Decisions is [the shared page](../DECISIONS.md).

**The catalog's version.** The `version` of
`failover/report/alarms.json` is the number of the catalog's grammar:
the members of its head, the keys of a row, and the conditions with the
members and the window that each takes. A change raises the version by
one where a reader of the grammar as it stood cannot evaluate a row of
the changed catalog as the catalog means it: a new condition, a new key
of a row or of the head, a new member of a condition or of a filter, a
new unit of a window, a new missing policy. A change inside the grammar
raises nothing: a row added or removed, another signal, label, filter
value, number, route or runbook of a row, and the schema or the digest
of a pinned contract, which the contract numbers itself. Version 1 is
the fifteen row keys and the conditions `in`, `positive`, `full`,
`ratio`, `above`, `delta` and `absent`. Version 2 adds the row key
`again`, with the count 0 that a `delta` or a `positive` row over one
report may state, and the condition `flat`. The catalog states 2. A
reader that finds a version above the highest it knows refuses the
catalog.

This replaces one clause, "The catalog's `version` stays 1", of three
entries of Decisions: the entry of 2026-12-22 that opens "The status
counts a volume as lost through a run of failed volume listings", the
entry of 2026-12-26 that opens "A `positive` row of the alarm catalog
over one report may state `again` 0", and the entry of 2026-12-26 that
opens "The status counts under `zones.volumes.lost` a volume the loop
last judged lost". Their other sentences stand, among them that step 5
of `docs/runbooks/failover/RB-activation.md` holds the deployment's
evaluator to the rows.

Reason: the two readers of this tree treat a condition they do not know
in two ways. The validator (`validate` in
`failover/report/alarm_tests/mod.rs`) refuses it: `validate_condition`
ends in two arms that refuse every operator outside its list, with
`<op> reads an absolute gauge value` over a gauge and with
`condition <op> on a <kind> signal` over every other signal. The
reference evaluator of the same file refuses nothing. `Rule::meets`
answers false for an operator outside its arms and `evaluate` takes
such a row through its last arm, so the row fires on no value, and
under the missing policy `breach` on a missing one. An evaluator built
to that form reads a catalog with a condition it does not know in part
and reports nothing, and the version read 1 before and behind `again`
and `flat`, so it told no such reader apart. The other choice was to
keep the version for the head's shape alone and to ask each evaluator
to refuse a condition it does not know. It rests on a refusal that the
reference itself does not make, and the row shape had already changed
under the number 1.

What holds it: `validate` takes a version from 1 to its own
(`VERSION`), refuses any other with `record or version`, and refuses
each row that uses a part of a later version than the catalog states
(`grammar`), as in `the condition flat needs version 2 of the catalog,
which states 1`. The case
`failover::report::alarm_tests::a_catalog_whose_version_is_below_the_grammar_a_row_uses_is_refused_for_that_row`
states 1 over the shipped rows and requires a refusal of
`owner-stalled` and of the fifteen rows that state `again`, and of no
other row. Step 5 of RB-activation states the number and keeps each of
its confirmations: the version tells a reader of version 1 that it does
not hold every row, and tells nothing of what an evaluator does with a
row it holds.

Limits: one number stands for two additions that landed apart, since no
catalog stated a number between them. The reference evaluator reads
rows and no version, and still answers with silence for an operator it
does not know; in every case of this tree the validator stands ahead of
it. No evaluator of a deployment ships on this tree, so no run shows a
reader that refuses a higher version.

**The role filter of `fresh-refused`.** The row keeps its filter:
`entries.recovery.kind` `fresh` beside `entries.recovery.next` `stop`,
and no `entries.role`. A refused first acquisition is reported under
the role `owner` alone, so a role filter would repeat what the pair
says. Were an entry of another role to carry the pair, the row would
fire on it, since it reads no role. The lines that show the one role:

- An entry's recovery part is the last attempt of its volume's recovery
  status (`RecoveryStatus::recovery` in `failover/report/recovery.rs`).
  An attempt reads the kind `fresh` in three places: `recover` starts
  the fresh sequence for the role `Fresh`, `recover` resumes a first
  acquisition behind a restart whose check read `unheld` (both
  `recovery.start(RecoveryKind::Fresh, now_us)` in `host/recover.rs`),
  and `begin` refuses the role `Fresh` over a record of single reach
  ahead of the sequence (`host/incarnation.rs`).
- The statuses that carry such a refused attempt are built with
  `role: Some(RecordedRole::Owner)`. `early_end` of `host/recover.rs`
  builds the final status of a refusal that reruns
  (`fresh_rerun_status`) and the parked request to retire
  (`fresh_request_status`), whose next step reads `flip`.
  `single_refused_status` of `host/incarnation.rs` builds the park over
  a record of single reach. The supervisor's final status keeps the
  role of the last entry its process published (`Gone::status` in
  `host/gone.rs`).
- A waiting host's entry reads the role `standby` or `unrecorded`
  (`standing` in `host/recover.rs`). Its recovery part is the part of
  its last takeover, `Recovery::LOCAL_REFUSED`, whose kind is
  `takeover`, or none: `stand_by` hands `standing` what
  `RecoveryStatus::takeover` returns, which is `None` behind an attempt
  of another kind, and a role that runs no sequence starts no attempt.
- A serving owner's entry takes its role from the last accepted shard
  record, so it can read `standby`, `unrecorded` or `replacement`
  (`recorded` in `net/owner_view.rs`, `Owner::report_entry_at` in
  `net/owner.rs`). Its recovery part is the status of the sequence that
  acquired its tenure, which `recover` ended with
  `recovery.complete()`, so its outcome reads `completed`.

The case
`host::standby_tests::a_waiting_host_s_entry_carries_no_refused_first_acquisition_so_fresh_refused_reads_an_owner_s_alone`
runs a wait whose process finds a refused first acquisition as its
volume's recovery status. Each entry the wait publishes reads the role
`standby` and no recovery kind, and three reports of it leave the row
silent, where the owner entry of the refusal's own final status fires
the row once. Limits: the row reads the report and no producer, and the
case holds the producers of this tree. A change that gives a waiting
host's or a replacement's entry a recovery part of the kind `fresh`
reopens this ruling.

**A serving claim of the zone status.** `Builder::host` of
`failover/report/status/build.rs` collects a serving claim only for an
entry in present service, by `VolumeEntry::in_service`: the serving
state `serving` under no phase, or under a phase other than `held` and
`parked`. So `zones.stale_serving` counts no parked and no held entry,
a counted claim leaves the count on the first fresh report that shows
its entry under either phase, and the page `stale-serving` fires for an
owner in service alone. The builder's other reader of the claims
follows: the count under `zones.blockers.replacement-exhausted` ends on
a tick that judges the volume lost and reads the row `Protected` only
where the owner's fresh report holds its entry at the record's tenure
in present service. This narrows the words "an entry that reads serving
for the shard at the record's tenure" of the entry of 2026-12-28 in
Decisions that opens "The reconciler status counts a shard under
`zones.blockers.replacement-exhausted`".

Reason: a parked status keeps the entry of the tenure that ended, with
the serving state that tenure's last turn left, and a held process
serves nothing whatever state its entry carries. The count held such a
stopped process once the loop had read it below the record's tenure
for longer than the fresh window, and the page named an owner that
served nothing. The admission, the release and the grader already read
the phase ahead of the serving state. The invariant this keeps:
STALE-SERVING counts a host that claims service below the record's
tenure until the loop has read that the claim ended, and no entry of a
process that serves leaves the count, since `in_service` is false
under the phases `held` and `parked` alone. The cases
`a_serving_entry_below_the_record_s_tenure_reads_stale` and
`a_shard_counted_exhausted_stays_counted_while_its_volume_counts_lost_and_no_row_decides_otherwise`
of `failover/report/status_build_tests.rs` hold both readers.

**The first step of the stall procedure.** The entry of 2026-12-20 in
Decisions that opens "The alarm row `owner-stalled` of
`crates/kestrike/src/failover/report/alarms.json` holds its window as
six consecutive reports of one tenure" says of step T1 of the stall
procedure of `docs/runbooks/failover/RB-blocker.md`:

> the step confirms a stall only where the owner process's own counts
> also show work outstanding with no progress

The step asks for more, and this is the sentence that is true of it:
the step confirms a stall only where one named read, still unanswered,
is linked to its receipt by the tenure's process and has waited on the
owner's work for the whole window, counted from that receipt, while
`entries.served`, `io` and `completions` stayed flat over that window
with `pending` above zero. The owner process's own counts are
supporting evidence beside that link and do not stand in for it. The
entry keeps its text, as existing entries stay in place, and its other
sentences stand. Reason: a `pending` above zero does not show that
this owner received the unanswered read, and flat counts beside it
show an idle owner as they show a stalled one, so the counts alone
confirm nothing that the link does not.
