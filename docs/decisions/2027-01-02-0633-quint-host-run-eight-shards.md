# 2027-01-02. A host run of the `quint` lane has eight shards, and a run of the workflow keeps its two

The kind of a run says how many shards it has. A host run, whose name
`bash scripts/tool.sh judge-quint host-run` mints and `QUINT_HOST_RUN`
holds, has eight shards, the indices 0 to 7. A run of the workflow, which
`GITHUB_RUN_ID` and `GITHUB_RUN_ATTEMPT` name, has the two that the matrix
of the job `quint-shard` starts. `Run::shards` of
`crates/kestrike-tools/src/judge_quint/run.rs` gives the list, and each
reader takes it from the run it holds: the listing of a shard's cases, the
artifact's name, the identity record and the join. No operand, no variable
of the environment and no setting states a count.

What changed:

- `judge-quint shard --shard N` reads the run from the environment, as
  `artifact` and `identity` do, and lists by that run's count. With no run
  named it ends at exit 2 with the line of the run's reader. It lists by no
  count of its own: a host shard listed by two would hold other cases than
  its join asks of it.
- The run holds the index. `--shard` takes a decimal integer, and an index
  that the run's kind does not have is refused by one line that names the
  index, the kind and its count, at exit 2: index 2 of a run of the
  workflow, index 8 of a host run. Each `--shard` of one command line is
  held to the run, in the order given, and the last names the shard.
- The lane, `scripts/rust-lane.sh quint`, holds no count. Its dispatch takes
  the words `0`, `1` and `join`, and no word, in every shell, as it did. It
  takes `2` to `7` where `QUINT_HOST_RUN` is set and not empty and neither
  `GITHUB_RUN_ID` nor `GITHUB_RUN_ATTEMPT` is set. Every other word, and a
  second one, ends the lane at its usage line with status 2. The lane has
  started no tool of `scripts/tool.sh` and written nothing by then, so the
  evidence of an earlier run stands, as it stood where the lane turned `2`
  away with two shards. The usage line names the words of the shell it
  stands in. Behind the dispatch the judge holds the index to the run, and
  the lane has no other rule of its own.
- A shell that names no one run ends the shards `0` and `1` as it did:
  behind the lane's removal of the earlier records, at the judge's line,
  with a recorded failure.
- A join reads the names of its shards from its run. A host join that holds
  the two directories a host run had, a join of the workflow's run that
  holds eight, and a join that lacks one of its own are each incomplete, by
  the list of the run's own names.

Two things stay. The rule that gives a case its shard is unchanged but for
the count: the last byte of the SHA-256 of the case's name, modulo the
count of the run's shards (`shard_cases` of
`crates/kestrike-tools/src/judge_quint/registry.rs`). So shard 0 of two is
the shards 0, 2, 4 and 6 of eight, and shard 1 the other four. A shard's
runner keeps its deadline, `SHARD_DEADLINE_MINUTES`, and a host shard's
start keeps its window behind the second that its run's name states.

Reason: two shards of today's registry passed the deadline on a host:
measured, record held by the campaign. A shard that the deadline cuts off
ends the lane red, so a host could no longer finish the lane in two shards.
One whole host run in eight shards stands: each shard ended at 0 and the
lane's judge credited the join. It earns credit at the commit it was made
at alone, as every stored run does.

Rejected:

- Eight shards for every run. The workflow's matrix names the shards of its
  run, and the judge holds a join of that run to the matrix. This change
  leaves the workflow as it is.
- An operand, a variable or a setting for the count. A shard's listing and
  its join would each be told a count, and a join could be asked for
  another count than its shards were listed by.
- A question to the judge about the index ahead of the lane's first write.
  A start of the judge builds the tools, which writes. A start that fails
  says nothing about the index, and a lane that read such a failure as
  leave to go on removed an earlier run's evidence for a word it then
  refused.
- A longer deadline. It lets a case that hangs hold a host for longer, and
  the registry outgrew each deadline the lane has had.
- A split by measured seconds. It needs a table that the lane, the judge
  and each host hold alike and that goes stale with each change of a model.

What this leaves: the two shards of the workflow's run can still pass their
deadline. A run of the workflow that does ends red. Until the workflow's
run has more shards, which is one change to its matrix and to the list of
its kind in `Run::shards`, the lane finishes on a host. A host join's
receipt credits at `verify-receipts credit --job quint --receipt` and in
the acceptance and readiness judges, and the workflow's aggregate credits a
receipt of the workflow's run alone.

One limit comes with the words `2` to `7`. Where `QUINT_HOST_RUN` holds a
value that is no host run's name and neither variable of the workflow's
run is set, the lane takes them, removes the records of an earlier run and
ends at the judge's line with a recorded failure, as it does there for `0`
and `1`. With two shards the lane ended `2` to `7` in that shell at its
usage line, and the earlier evidence stood. The dispatch reads no name's
form: the judge alone holds it.

For a host run this replaces the count of the entry of 2026-12-05 on
[the decisions page](../DECISIONS.md). Of five entries of that page, by
kind of run:

- 2026-12-28, the entry that opens "A shard's runner of the `quint` lane
  has" and raised the runner's deadline: its rejection of a third shard
  stands for a run of the workflow, where the lane turns the word `2` away
  and the judge the index. It no longer holds for a host run. The entry
  below it replaced its deadline.
- 2026-12-29, the entry with the same opening that sets today's deadline
  for the runner, the lane's step and its job. The runner's 600 minutes
  stand for both kinds, since the lane gives them to the runner. The step's
  limit and the job's are limits of the workflow's job and hold a run of
  the workflow alone: a host starts the lane with no step and no job around
  it, so a host shard whose tools and build take long can end behind either
  while its runner ends inside its own. Its rejection of a third shard
  stands for a run of the workflow and no longer holds for a host run.
- 2026-12-05, "A Quint shard run outside GitHub names a host run": a host
  run's join holds eight shards, where it held two, so a host no longer
  finishes the lane "in two shards, as the workflow does". The entry's
  sentence on what the judge refuses stands as that entry has it, and this
  file says none of it again. Of its seven refusals the first five belong
  to a run of either kind. The last two, on a host shard's registry and on
  the start of a host shard's runner, belong to a host run alone: a shard
  of the workflow's run records no registry and has no window. What the
  judge leaves unshown stands too: where and when a host run ran, that its
  shards ran in one attempt, and that a shard ran once.
- 2026-12-17, "The Quint join's evidence artifact carries both raw shard
  runs to the gate": it speaks of the workflow's join and stands whole. A
  host join uploads no artifact.
- 2026-12-08, "The `quint` lane builds the tools binary in a directory of
  its own": the decision stands for both kinds. One premise of its reason
  changes: a host run's shards are eight, which start together or in
  smaller groups, and each still builds into a directory of its own.

The ledger `verification/checkpoint-recovery/ledger.json` holds the lane's
script and the directory of the receipt verifier under its frozen paths,
and this change edits the script and one comment line of
`crates/kestrike-tools/src/verify_receipts/row_quint.rs`. Its eight rows
were credited over the lane as it stood, so they read `open` again, each
with no claim, and `verification/checkpoint-recovery/CLAIM.md` is rendered
over them: `d-buffer-held-until-its-terminal`,
`d-cancelled-command-keeps-custody`, `d-closed-release-recovers-intact`,
`d-ended-fill-keeps-its-accepted-writes`,
`d-held-write-extent-refuses-reservation`,
`d-late-terminal-leaves-recovery-unchanged`,
`d-stale-attempt-on-reused-extent-serves-no-byte` and
`d-write-right-holds-its-extent`. This follows
[the decision of 2026-12-31 that opened the rows of the two verification ledgers again](2026-12-31-2240-ledgers-open-again.md)
and takes back the credit that
[the decision of 2027-01-02 on that ledger's credit](2027-01-02-0159-checkpoint-recovery-credited.md)
records. The receipts of that credit stay as history, and the rows are
judged again at a commit that holds the new lane. The opening is a
proposal: it lands with the yes of the ledger's keeper and falls away
where the keeper opens the rows by a change of his own. The ledgers
`verification/invariants/ledger.json` and
`verification/recovery-and-handoff/ledger.json` hold the two files under
their frozen paths as well, and this change edits no row of either.

The count of a host join is a changed rule, and this file states it and
does not settle it. The entries of 2026-12-28 and 2026-12-29 turned a third
shard away for every run, and a host join counted two shards, each with the
cases of a whole parity. It now counts eight, each with the cases of one
residue. Two questions stand open, and two readers who wrote neither this
file nor the change answer them ahead of any landing. Is there a set of
case results that a host join of eight credits and a host join of two
refused, apart from time and the size of one log? Is there one that a host
join of two credited and a host join of eight refuses? Two differences of
the first kind are known, and the join holds neither older bound over the
four residues of a parity together: each residue may use the runner's
minutes that a whole parity had, and each of four logs may use the bound
that one log had. Until both questions are answered, the older entries'
words are the rule for what a host join earns.
