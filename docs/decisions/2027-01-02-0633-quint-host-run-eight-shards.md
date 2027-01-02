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
  workflow, index 8 of a host run.
- The lane, `scripts/rust-lane.sh quint`, takes the words `0` to `7` and
  `join` and holds no count. Ahead of its first write it asks the judge for
  the artifact's name of its index. Where the judge refuses the index of a
  run that it takes, the lane ends with the judge's line and status 2, and
  the evidence of an earlier run stands byte for byte. A second operand ends
  the lane at its usage, where the lane dropped it.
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

For a host run this replaces the count of the entry of 2026-12-05 on
[the decisions page](../DECISIONS.md). Of five entries of that page, by
kind of run:

- 2026-12-28, the entry that opens "A shard's runner of the `quint` lane
  has" and raised the runner's deadline: its rejection of a third shard
  stands for a run of the workflow, where the judge turns index 2 away. It
  no longer holds for a host run. The entry below it replaced its deadline.
- 2026-12-29, the entry with the same opening that sets today's deadline
  for the runner, the lane's step and its job: the three limits stand for
  both kinds. Its rejection of a third shard stands for a run of the
  workflow and no longer holds for a host run.
- 2026-12-05, "A Quint shard run outside GitHub names a host run": a host
  run's join holds eight shards, where it held two, so a host no longer
  finishes the lane "in two shards, as the workflow does". The seven
  refusals of that entry stand for both kinds. What the judge leaves
  unshown stands too: where and when a host run ran, that its shards ran in
  one attempt, and that a shard ran once.
- 2026-12-17, "The Quint join's evidence artifact carries both raw shard
  runs to the gate": it speaks of the workflow's join and stands whole. A
  host join uploads no artifact.
- 2026-12-08, "The `quint` lane builds the tools binary in a directory of
  its own": the decision stands for both kinds. One premise of its reason
  changes: a host run's shards are eight, which start together or in
  smaller groups, and each still builds into a directory of its own.
