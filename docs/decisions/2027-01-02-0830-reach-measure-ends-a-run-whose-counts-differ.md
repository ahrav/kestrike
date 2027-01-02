# 2027-01-02. `reach-measure batches` ends with exit 2 a run whose record would state a count that its sweep did not show

The inline program that `reach-measure batches` replaced copied its
operands `RESTARTS` and `LONG` into the `counts` of the run's record and
read no count from a manifest or from a root's output. The tool did the
same, with `EXTENT` for `cluster-extent` beside them. It now makes two
comparisons ahead of its first write and ends with exit 2, one line on
standard error and no file written where the two sides of one differ. A
run that the program passed, and that the tool passed until this change,
is turned away in these two cases:

- **A manifest that does not state the record's count.** For each name
  among `PROFILES` that the record states a count for (a name of
  `RECOVERY`, `cluster-long`, `cluster-extent`), each count `key=value` of
  that name's operand is compared with the line `key = value` of
  `SCRATCH/manifests/<name>.manifest`. A manifest that states another
  value for the key, or none, ends the tool with `measure.sh: the manifest
  of the sweep <name> states <key> = <value> where the run states
  <key>=<value> (<manifest>)`, or with `no <key>` in the place of the
  manifest's value.
  A name of `RECOVERY` that is `cluster-long` or `cluster-extent` has the
  operand `LONG` or `EXTENT` alone, as in the record.
- **A root that does not state the record's count.** The worker prints
  three of the counts of the manifest that a root ran under, `turns`,
  `same_time` and
  `no_progress`, as the lines `declared_<key>` of the root's block. For
  each name among `PROFILES` that the record states a count for, each
  count of its operand with one of those keys is compared with that line
  in each root of each of the name's batches: of the script's counts,
  `turns` of `cluster-long` and `same_time` of `cluster-extent`. A root
  that states another value, or none, ends the tool with `measure.sh: the
  batch <profile> <first>: root <root> declares <key> = <value> where
  the run states <key>=<value>`, or with `no <key>`; a root that prints
  the line twice ends it with `prints` and the line's name, as a second
  `code` does.

A name outside `PROFILES` keeps the program's rule: its count in the
record is the operand as stated, compared with nothing.

Reason: a reader of the register takes the record's `counts` as the
counts the sweeps ran under, and the program wrote the operand whatever
ran. A sweep that the supervisor froze at its default limit, or a pool
that handed a batch the manifest of another root, left a record that
stated the script's count. The decision of 2026-11-27 under "Tooling" in
`docs/DECISIONS.md` makes a change to what a ported tool checks a
decision of its own; this is that decision for these two comparisons.

## The recorded row that the tool now turns away

`crates/kestrike-tools/src/tools/reach_measure/recorded.json` holds 91
rows of the two inline programs. One of them is such a run, the row
`batches: a recovery profile and the long profile share a name`: its
`PROFILES` are `upload cluster`, its `RECOVERY` is `cluster-long upload`,
its `RESTARTS` is `restarts=7`, and the manifest of `upload` that the row
recorded states no `restarts`. The program ended with 0 and left
`run.json`, `merge.list` and `violations.txt`. The tool ends with 2 and
`measure.sh: the manifest of the sweep upload states no restarts where
the run states restarts=7 (scratch/manifests/upload.manifest)`, and
leaves none of the three.

`recorded.json` keeps every byte. Two cases of
`crates/kestrike-tools/src/tools/reach_measure/tests.rs` stand for the
row:

- `the_recorded_row_of_a_recovery_sweep_without_its_count_ends_with_2_and_no_file`
  runs the row as it was recorded and holds the tool to that exit, that
  line and no entry under the three names.
- `each_recorded_step_ends_as_the_program_did_and_leaves_its_files`, the
  replay of all rows, compares the row's program with the tool under
  another input: the row's files with the line `restarts = 7` behind the
  recorded lines of the manifest. That comparison shows that the tool
  judges the row's batches and writes its three files as the program did
  once the count is stated. It is no run of the recorded input.

No other row names a counted profile among its `PROFILES`.

## What the comparisons do not show

The first compares the operand with the file that stands at the
manifest's path when the tool reads it, behind the last batch. The second
holds the counts that the worker prints for a root and no other. So for
`restarts` of a recovery sweep and for `records` and `bytes` of
`cluster-long` the tool reads no line of a root, and a batch that ran
from another manifest with another value of one of them, and a manifest
that was another file while the batches ran, pass.

This replaces no decision.
