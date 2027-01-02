# 2026-12-30. Run the `quint` lane's cases in eight shards

The lane ran its cases in two shards. It runs them in eight: `SHARDS` of
`crates/kestrike-tools/src/judge_quint/run.rs` holds the indices 0 to 7,
and the matrix of the job `quint-shard` in
`.github/workflows/agent-checks.yml` names the same eight. Two things
stay. The rule gives a case the shard of the last byte of the SHA-256 of
its name, modulo the count of shards (`shard_cases` of
`crates/kestrike-tools/src/judge_quint/registry.rs`). A shard's runner
has 600 minutes, its step 640 and its job 665.

Reason: the 600 minutes no longer hold two shards on every host. On
hosts of 64 cores two shards ended at 75 percent of the deadline. On a
16-core host the CI guide's reckoning puts the longer shard at 99
percent of it. On the host of a forecast shard 0 passes it by either of
the forecast's two figures and shard 1 by the second. A registry that
grows passes it sooner. The
whole run: the registry of 3,870 cases at `a856559db33e` ran on 30
December 2026, two shards beside each other on one host of 64 cores, on
two such hosts, and the longer shard took 447 and 440 minutes. The
reckoning: by the minutes that 16 cores and 64 cores took at
`b047608e677d`, that shard comes to about 595 minutes on a 16-core host,
99 percent of the deadline, and no shard of that registry has run on 16
cores. The forecast: one run of two
shards beside each other on one x86-64 host at `795d8e46fdd5`, whose
registry holds 3,885 cases, measured 650 cases, and the rest are
forecast from earlier runs. The two shards come to 646 and 593 minutes,
and to 881 and 788 with the ratios measured so far applied to the cases
still to run. A shard that the deadline cuts off ends the lane red. By
the same table the eight shards hold 490, 498, 477, 457, 505, 546, 471
and 441 cases and take 166, 155, 123, 136, 195, 175, 162 and 127
minutes, and 246, 200, 168, 189, 235, 225, 231 and 173 with the ratios.
The longest of those ends at 41 percent of the deadline.

Rejected:

- Four shards. Under the same rule they are the eight joined in pairs:
  0 with 4, 1 with 5, 2 with 6 and 3 with 7. By the sums of the table's
  seconds, rounded to minutes behind the sum, they come to 361, 329, 285
  and 264 minutes, and to 482, 426, 399 and 362 with the ratios, so the
  longest ends at 80 percent of the deadline. The registry held 3,053
  cases in the entry of 2026-12-28 and holds 3,885 at `795d8e46fdd5`, so
  four shards would meet the deadline again soon.
- A longer limit. The entries of 2026-12-28 and 2026-12-29 raised it
  from 360 minutes to 410 and then to 600. Within two days of each the
  registry outgrew 410 and, by the forecast above, passes 600. On a
  16-core host, by the reckoning above, it stands at 99 percent of
  600. A limit that holds 881 minutes is more than half a
  day a shard.
- A split by measured seconds. The rule reads a case's name and the
  count of shards alone, so at one count every host and every commit
  gives a case the same shard with no table to keep, a new case moves no
  other case, and the judge holds a join to its shards by their names. A
  change of the count moves cases, as this change does. A split by
  seconds needs a table that the lane, the judge and each host run hold
  alike and that changes with each case and each host. Seconds are
  measured for 650 of the 3,885 cases. The eight shards of the rule lie
  between 123 and 195 minutes, so a balanced split buys no margin that
  the deadline needs.

Limits. The forecast is one run on one host, with 650 cases measured
and the rest forecast, and the figure for 16 cores is reckoned. One
whole run in eight shards stands, and it is not behind the figures for
eight shards, which stay the forecast's. On 31 December 2026 one host
ran the eight shards at `7ee720860fc7`: each shard ended at 0, the
4,068 cases of that commit's registry ended as the registry declares
them, the join ended at 0, and the lane's judge credited the run at
that commit. The run earns credit at that commit alone. Between that
commit and `d515c942e546`, the head on which this was written, the
registry, the runner, the judge and the lane script differ. No model
differs, and the workflow does not. The registry there holds 4,072
cases, four more, and pins another version of Node. The run held none
of the four. The first run in eight shards on a host, at
`029f74258402`, ended with shard 7 red on one case,
`keyops-RemovalLegal`. That case passed when run alone at the same
commit on the same host, and it passed in shard 7 of the whole run at
`7ee720860fc7`. Its log in the red run was not read, so the cause is
not known. Where the case falls again, the lane ends red, as for any
case. The
figures for four shards are sums of the table and no measurement. A
stored run in two shards earns credit at the commit it was made at
alone, as every stored run does: the judge holds a run to the tools
crate and the workflow of the judging checkout. A host run still starts
each shard within 605 minutes of the second its name states.

This amends five entries of [the decisions page](../DECISIONS.md):

- 2026-12-28, "A shard's runner of the `quint` lane has 410 minutes,
  where it had 360": its rejection of a third shard no longer stands.
- 2026-12-29, "A shard's runner of the `quint` lane has 600 minutes, the
  lane's step 640 and its job 665": the minutes stand, and its
  rejection of a third shard no longer does.
- 2026-12-05, "A Quint shard run outside GitHub names a host run": the
  join it credits holds eight host shards, where it held two.
- 2026-12-17, "The Quint join's evidence artifact carries both raw
  shard runs to the gate": the artifact carries eight raw shard runs.
- 2026-12-08, "The `quint` lane builds the tools binary in a directory
  of its own": one premise of its reason changes. The reason says that
  the two shards of a host run start side by side in one checkout. A
  host run has eight shards, which start together or in smaller groups.
  Each shard still builds into a directory of its own, and that
  decision stands.
