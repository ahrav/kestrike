# 2027-01-02. Every start but the first follows the supervisor's first backoff again, also behind a planned end of a long run

`Core::end` of `crates/kestrike/src/host/supervise.rs` takes the policy's
backoff of the streak behind every end. A planned end sets the streak to
zero, so the wait behind it is the policy's first backoff
(`Terms::backoff_us`), whatever the length of the run. `Policy::new` turns a
first backoff of zero down (`PolicyError::ZeroBackoff`), so no policy names a
wait of zero behind any end. Rule 3 of the judge in
`crates/kestrike/src/host/supervise_rules.rs` keeps its name, "a backoff
above zero precedes each start", and holds each start and each wake to the
first backoff behind every end, planned or not.

**What this ends.** The entry of 2026-12-28 in
[the decision record](../DECISIONS.md) that opens "The supervisor's core sets
a backoff of zero behind a planned end".
That entry delivered two things: a start with no wait behind such an end,
and a judge that took zero as the wait owed there. Neither holds from this
change on. The entry and its intake row stay as they were written. The entry
of 2026-12-26 that opens "A planned end of a serving tenure resets the
supervisor's backoff streak" holds whole again, its sentence "Every start but
the first still follows the first backoff" included. The entry of 2026-12-27
on the streak is as it was.

**Reason.** The core's third rule is older than the zero: every start but
the first follows a backoff above zero, and no count ends the retries. Where
the code and an older rule differ, the code gives way. The zero's reason:
two starts with such an end between them are 50 s apart already. That
is true of a child that ends as planned in a loop, and it says nothing of a
reader that counts on a wait between a child's last status and its
successor's first one.

**What the wait costs.** A planned roll of a run of 50 s or longer leaves
its shard with no owner one first backoff longer than its restart needs.
The next start's own work is unchanged: it reads and writes what it did.
The publish tries of a final status that the ended child returned
unpublished run inside the wait, as they do behind every other end, so a
hand-over that closes inside the first backoff adds no time of its own.
Nothing else that the next start needs is moved into the wait, and this
change builds nothing for that.

**Who counts on the wait, and who counted on its absence.**

- The host agent's clock of silence counts on a wait at or below the cap:
  GRACE-SUM of `crates/kestrike/src/host/supervise.rs` sums the run-behind
  bound, the cap and the start bound, and `Policy::new` holds the first
  backoff at or below the cap. It never counted on the wait's absence.
- The volume's status cell holds one status, and the supervision's agent
  takes from it in a turn of the shell's loop. Behind a wait the ended
  child's last status stands the first backoff or longer before its
  successor's first status can take its place.
  `docs/runbooks/failover/RB-route-recovery.md` says so of the count of
  refused starts: "the next start's first status takes that status's place a
  backoff of 1 s or more and the launch behind the end". That sentence did
  not hold behind a planned end of a long run while the zero stood, and it
  holds again under the shell's policy, whose first backoff is the second
  that it names.
- The zone's loop reads a rolled shard with no serving owner one first
  backoff longer. Its silent window is several report periods. The loop's
  cases read the same results with this change as without it.
- The roll's planner reads the start's spacing, not the wait:
  `Core::spaced` asks for 50 s between two starts, and a wait only widens
  that.
- The sizing page counts on the wait's absence. Its rule for an owner that
  rolls once a tenure counts no wait of the supervisor's behind a tenure of
  50 s or longer, and its table of two workloads and the sentences beside it
  follow from that. With the wait in it, the share of the time in which such
  an owner answers nothing grows by the first backoff over the tenure. The
  page keeps each of those sentences and rows as written, with a mark
  directly behind it and the words or rows that hold behind the mark, and
  the case `host::plan::sizing::tests::the_sizing_page_states_the_plan_s_figures`
  computes both. One stated share is given up there: over the rule's region
  the session store's count of owners by its keys no longer answers nothing
  for under 1 in 100 of the time.
- The fleet's simulation steps the same core
  (`crates/kestrike/src/net/takeover_history_tests/fleet/supervised.rs`),
  and so does the loop of a process that holds several owners
  (`crates/kestrike/src/host/owners.rs`). The cases of both read the same
  results with this change as without it.
- The two bounded proofs over the core run it under the judge. They were
  not run for this change.

**What stays open.**

- A supervisor that starts anew holds no end of the supervisor before it,
  so its first start follows no wait of the core's. The rule excepts the
  first start. Behind a supervisor that an operator starts by hand, a child
  can follow the last child's end by less than the first backoff.
- The unit's own restart is the unit's wait and not the policy's:
  `crates/kestrike-aws/kestrike-owner@.service` holds `Restart=always` and
  `RestartSec=1`, so the unit waits one second ahead of a new supervisor.
  This change reads those two lines and adds no case on them.
- The wait counts readings of `CLOCK_BOOTTIME`, which counts a suspend, and
  the shell repeats its last reading where the clock refuses one. By the
  clock's readings the wait stands; in time awake a start can follow its
  end by less.

**Limits.** No process and no device was timed for this change. The cases
of the core state each wake behind a planned end on either side of the
50 s, and `a_child_that_ends_as_planned_starts_again_behind_the_first_backoff`
of `bind::supervise::tests` takes planned ends of short runs through the
supervisor's shell. No committed case takes a planned end of a run of 50 s
through the shell: the core reads no length of a run for its wait.
