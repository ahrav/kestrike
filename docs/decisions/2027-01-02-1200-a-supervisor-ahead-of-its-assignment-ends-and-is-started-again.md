# 2027-01-02. A supervisor that starts ahead of its host's assignment ends and is started again

**The rule (STARTS-ASSIGNED).** A lab supervisor of one owner (`kestrike-owner supervise`, the shell in
`crates/kestrike/src/bind/supervise/shell.rs`) starts no child while, at its one read of the state
directory's host key and assignment (`keyed.rs` beside it), the directory holds no host key or no
assignment, or another process holds the owner lock. It builds no agent, seals no report, writes no line
into its record, says one line on standard error and ends with status 1:

- `kestrike-owner: supervise: the state directory holds no host key: the supervisor starts no child and
  ends, and its next start reads again`;
- the same line with `no assignment`, which it says where a host key stands;
- the same line with `the state directory's lock is held` ahead of its colon.

The start whose read finds both files under a free lock builds its agent and starts the owner.

**Reason.** On a host whose volume the zone's service attaches later, the bind writes the mappings, the unit
starts the supervisor within a second, and the operator's `init` signs the assignment only behind the bind,
since it signs for the volume that the mappings name. The shell reads the key and the assignment once in a
supervision (ONE-READ of `keyed.rs`). A supervisor that started between the bind and `init` said `agent none:
host key` or `agent none: assignment` and went on with no agent to its end, also once its children served:
no agent of that host heard the zone, and the host nominated nobody. A supervisor that started while `init`
held the owner lock said `agent none: lock` and went on the same way.

**Why the supervisor does not wait by itself.** Its unit does that already. `kestrike-owner@.service` starts
the supervisor again a second behind every end but the statuses of a refusal and of a store cycle's end,
with no limit on its starts, and a host with no volume is carried so today: its supervisor ends on mappings
that record no volume and is started again. A wait inside the shell would be a second mechanism for that
one job, with a period, a stop and an end of its own, and it would make the read of the two files a loop
where every rule of the shell rests on one read. An end keeps that rule as it stands: each start of the
process reads once, and a supervision that read both files reads them no more.

**The rule takes no host's service.** A child reads both files itself, under its own owner lock, ahead of
its store client and of its stage (`admitted_binding`, called in
`crates/kestrike-aws/src/bin/kestrike-owner/run/start.rs`), and ends with status 1 where either is absent or
the lock is held. No child of such a supervision could serve.

**Absent is absent and nothing else.** The lock's reader gives one class for a file that is absent and for
one that stands and does not read. Behind a refusal of the class `host key` or `assignment`, which it gives
only once its directory check has passed, and under the same lock, the read looks once at that entry's own
metadata (`HeldDirectory::link_metadata`). The look comes behind the one read, opens nothing for data,
follows no link and is no second read of the file. `NotFound` alone is absent. A file that stands and does
not read, verify or fit its instance or volume, a link to nothing, a directory that fails its check, and a
failure of the lock other than another holder keep `agent none:` with their class's word and their
supervision, word for word.

**The held lock is the acquisition's `WouldBlock` alone.** `init` holds the lock across its writes and
syncs while a start comes each second, so the order is the ordinary one on a host that is being assigned;
the same follows where a child of an earlier supervisor is still on its way out; and no child can take a
lock that another process holds.

**What stays open, each with its loss.**

- A file that arrives between the read and the look reads as standing. That supervisor says `agent none:`
  with the class's word and has no agent until its next start.
- A supervisor of several owners of one drive keeps `agent none: host key`, `agent none: assignment` and
  `agent none: lock` and its supervision: a range's owner reads the two files of its own directory, so the
  root's say nothing of whether it can serve. Such a supervisor that started ahead of its key, or beside
  the lock's holder, has no agent until its next start.
- A stop request that stands at the read changes no end of the three: the supervisor ends with status 1
  behind its line and has started no child.

**Nothing of a running supervision changes.** A key or an assignment that leaves behind the read, and a
lock that another process takes behind it, end no supervision and stop no child: no start of a child reads
the two files for the shell again.

**What an operator sees change.** Behind a bind and ahead of `init`, the unit's journal holds the line of
the absent file once a second in the place of one `agent none:` line and the ends of children at status 1,
and the supervisor's record holds no start. `docs/runbooks/failover/RB-activation.md` names the act behind
each of the three lines: the unit stays, `init` runs behind the first two, and the third waits for the
lock's holder.

**Cases.** In `crates/kestrike/src/bind/supervise/keyed_tests.rs`:
`a_supervision_ends_ahead_of_its_first_child_where_the_host_key_or_the_assignment_is_absent`,
`a_supervision_ends_ahead_of_its_first_child_where_another_holder_has_the_owner_lock`,
`a_supervision_that_names_ranges_says_each_of_the_three_refusals_in_one_line_and_supervises`,
`a_key_and_an_assignment_that_leave_behind_the_read_end_no_supervision_and_stop_no_child`,
`each_fault_of_the_state_directory_refuses_the_read_as_its_class` and
`a_refused_read_is_said_in_one_line_and_the_child_is_supervised_as_any_other`. In the lab cases of the owner
program, `supervise_tests::supervise_starts_no_child_behind_a_held_state_directory_or_a_stop_request_ahead_of_its_first_start`.
