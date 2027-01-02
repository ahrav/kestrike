# 2027-01-02. A status the host agent received within three status periods keeps its entry in the reports, also behind a reset that emptied the supervisor's record

This corrects one clause of an entry of [the decision record](../DECISIONS.md)
and leaves the entry in place: the entry of 2026-12-30 that opens "The
supervisor's shell offers a line of its own to its error stream once, its
record states the cause of a withdrawal only from an entry that is the status's
own, and where its record reads shorter than the shell's own appends left it,
its agent drops the statuses it holds of the volume ahead of its next seal".
The change that entry records delivered three things: the supervisor's line
that is offered once, the withdrawal's cause taken from the status's own entry,
and `Agent::erased` with the supervisor's reading of an emptied record. The
text of the third ends here in one point. Every sentence of that entry that is
not named here stands.

**The clause.** Under (3) the entry says that where the record reads emptied
"the agent drops what it holds of the record's volume from the statuses it
took: the volume's row, its latch with the grace that runs on it, and what it
kept of an ended incarnation or tenure for a later report", and that "no
report sealed behind a reading of the emptied record carries an entry of a
status the agent took ahead of that reading". With it the record
`host-report-authenticated-bounded-and-authority-free` of
`verification/obligations.json` gained an exception to its sentence on a fresh
status: a status the agent received ahead of the word "seals no entry behind
that word".

**What holds in its place** (`Agent::erased` and `Agent::seal` in
`crates/kestrike/src/host/agent.rs`, ERASED-ON-RESET in
`crates/kestrike/src/bind/supervise/agent.rs`):

- A report carries one entry for each status the agent received within three
  status periods that carries its owner's report entry, also behind the
  agent's reading of an emptied record. The entry is the status's own: its
  volume, shard, tenure, phase and exit label as the status gave them. It
  stands until the status is three status periods old from its receipt, or
  until the agent takes a later status of the volume, which ends it as a
  status that takes a row ends the row's entry.
- What ends at the reading stays as the entry of 2026-12-30 has it: the
  volume's latch with each count that runs on it, and what the agent kept of
  the volume for a later report, which is an exit, a final status and a last
  status. A final held status seals from its latch alone, so it seals no entry
  behind the reading. The agent keeps nothing anew of the status that stays:
  the volume's row leaves the rows, so a later status of another tenure finds
  no row to keep a last status of.
- The reset is context and decides nothing. Such an entry says what its
  status said of the store ahead of the reset and nothing of the store behind
  it. A report names no incarnation and no receipt time, so the report does
  not tell the two apart. Two things beside the report do. The supervisor's
  record: the reset emptied it, each line in it is of the cycle behind the
  reset, and it holds no `status` line of a status taken ahead of the
  emptying. And one line that the supervisor's shell says on its error
  stream, once, in the turn that reads the emptying: the count of the entries
  of the erased cycle that the agent still holds behind that turn, with their
  volumes (`Emptied`, which `Sealer::turn` returns). No field of the report
  and no persistent write says it. No store act and no device act follows from
  the entry, from the record's reading or from the line: the supervisor's seal
  goes to the report file of its state directory alone, its agent is given no
  sync and sends no heartbeat, and the reconciler's service is given no host's
  report.
- A zone loop that is given such a report joins an entry to a shard only
  where the shard's record names the entry's tenure and volume
  (`Zone::reported` in `crates/kestrike/src/failover/zone_loop/observe.rs`).
  An entry whose tenure the record no longer names is joined to no shard. A
  lab reset starts the store's numbers anew, so the first record of the new
  cycle can name the tenure and the volume of the last status of the erased
  cycle's child: the loop then reads that status's entry as the owner's at
  the record's tenure (`Zone::owner_entry` in `plan.rs` of that directory)
  until the agent takes the new child's first status, for those three status
  periods at most. From it the loop reads that the owner serves, a hold of
  the owner's and a retirement request from the entry's flip flag. Of the
  loop's readings found, the retirement request is the one that can start an
  act, on the new cycle's volume. The rollout gate joins an owner's entry to
  a record by the same tenure and volume (`owner_entry` in
  `crates/kestrike/src/failover/rollout/grade.rs`) and admits an action on
  the shard, a transfer to its standby among them, where that entry reads in
  service (`usable` in `gate.rs` of that directory). This is the limit of the
  sentence on a fresh status.
  The operator's text of a lab `reset` in `RB-activation.md` orders the wait
  that covers it: no start of the new cycle on that volume until three status
  periods have passed since the last status of the erased cycle's child, or
  until the supervisor was started anew behind the `reset`. An entry that
  names its cycle would close the road, and would change what a report
  carries.
- No health rule moves. The receipt of a later status, the health bit and a
  heartbeat read no row of the volume behind the reading, as before: the
  status that stays is read by the seal alone.

**What stays as it was.** An agent that is given no such word seals as it did.
A status that reaches the agent only behind the emptying is received as the
new cycle's. A late status of an earlier incarnation is dropped behind the
reading as ahead of it. The four limits of ERASED-ON-RESET stand.

Reason: the sentence on a fresh status is older than the change of 2026-12-30
and stands whole. That change closed another fault, a latched entry of an
erased store that stood in the reports until a later child reported, and that
fault stays closed. Dropping the row as well took away an entry that the
sentence promises: a final status that the agent took between two seals and
ahead of a reset reached no report at all.

The cases:
`a_reset_s_emptied_record_ends_the_latch_and_leaves_a_fresh_status_its_entry`
of `crates/kestrike/src/bind/supervise/tests.rs` plays three histories through
a sealer's reports, the turn that reads the emptying among them, with what
that turn returns for the shell's line and the line's words, and
`erased_ends_the_latch_of_its_volume_alone_and_leaves_a_fresh_status_its_entry_for_three_status_periods`,
`a_fresh_row_beside_a_held_load_s_latch_seals_its_own_entry_behind_erased`,
`a_status_that_stays_behind_erased_ends_at_the_next_status_of_its_volume_and_is_kept_as_no_last_status`
and `erased_leaves_host_health_no_row_of_its_volume_under_a_sync`
of `crates/kestrike/src/host/agent_tests.rs` hold the function at the agent.
`a_reset_s_emptied_record_leaves_the_fresh_entry_of_each_range_and_a_later_status_brings_its_own`
of `crates/kestrike/src/bind/supervise/volumes_tests.rs` holds it over two
ranges of a shared drive.
`the_shell_says_once_that_its_record_reads_emptied_and_what_its_agent_still_holds`
and `the_shell_says_once_which_entry_of_an_erased_cycle_its_agent_still_holds`
of the supervisor's cases run a supervision through the line, over an agent
that holds no entry and over one that holds the entry of its child's status.
`a_full_report_seals_the_fresh_rows_entries_ahead_of_a_status_that_stays_behind_erased`
fills a report to the entry cap behind the word: the status that stays
stands behind the fresh rows of its pass, whose order stands, and is the one
that gives way.
`RB-blocker.md` says what ends at the emptying, what stays and what the line
reads, and `RB-activation.md` orders the wait behind a `reset`.

Limits: the statuses of the cases are the cases' own, and no owner, no store
and no reset command runs in them. In the two cases that run a shell through
the line the emptying is the case's cut of the record's file.
Under a sync, which no caller of the word
gives, the health bit and a heartbeat read no row of the volume while the seal
still carries the entry. No shipped build runs a supervisor's host agent.
