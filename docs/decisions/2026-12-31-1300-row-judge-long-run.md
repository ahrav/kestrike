# 2026-12-31. The row judge serves the job `long-run`

`verify-receipts row` has an arm for the job `long-run`, in
`crates/kestrike-tools/src/verify_receipts/row_long_run.rs`, and `admit` reads
a row's link to a record of that job. The two entries of 2026-12-23 in
[Decisions](../DECISIONS.md) brought the arms of `loom` and `tlc` in the same
way. Reason: records of this lane state claims on seeded histories that no
`workspace` case makes, and no row could name one.

- **The recipe is typed, as in the arms of `workspace`, `loom` and `tlc`.** The
  steps are those of the checkout's workflow; a row judged at an older commit
  runs today's steps. A case holds the text to the hosted job: it fails on a
  change of the job's lines ahead of the step that saves the evidence, its
  steps, conditions, runner and environment among them, of the
  workflow's own keys, and of the names in its `env` block. The pins and the
  counts of Cargo's jobs and of test threads are read from the judged commit's
  workflow. Reason: a reader of the job's lines was tried in the text's place,
  and each form of YAML that it learned to refuse left another that it passed,
  such as a condition, a prefix or an input that changes what the step runs.
- **A lane that the inventory does not declare judges no row.** With no
  `qualified` entry the catalog takes a record of the job over ordinary tests,
  so `row` asks for the entry ahead of a stored run too, and `admit` refuses a
  row's link to a record of the job for the same gap.
- **A credit rests on the lane's rule for its own cases.** `admit --base REF`
  compares the lane's `qualified` entry, with the rows that hold one of the
  record's tests or a test of its controls, beside the record. `admit` alone
  checks the row's link and has no earlier text to compare, so its pass says
  nothing of a change under a credit. With the base, a change of a
  witness of such a row under a credit asks for a new judgment, and so does a
  case that is added to such a row: the ledger's row goes back to `open` ahead
  of it. A row that holds none of them is left out, so a separate row added to
  the lane leaves this record's item as it stands. A project that freezes the
  inventory, and the lane's own judgment of its next run, are apart from that.
- **A mutant run reruns the record's `tests` in order;** an entry of `controls`
  adds none. The target is the one that the
  inventory's `qualified` entry names, built by its package alone, as the lane
  builds it, and the run stops at the first test that fails with the row's
  expected text. The text counts only in the message that ended the test, and
  the first line of it that holds the text has to be one that the report can
  carry. For each lane whose tests the command reruns, that message stands
  behind the last panic line of the test's own output, up to the hook's note or
  a backtrace. A last panic with neither behind it gives none: the hook prints
  the note behind the first panic of a process alone, and a test can catch a
  later one and print more. Nor does a test give one that says it returned an
  error or did not panic as it should. Where the output does not show that the
  last panic ended the test, the judge gives no verdict. The harness of this
  lane's target prints no panic line there. Behind the failed case's header it
  prints the error that the case returned, or its panic's place and text, and
  nothing else, so there the message is that line. A case over several roots
  returns the failed ones alone and prints the report of all ahead of it. A line
  that the test printed on its way counts in neither form: the changed code can
  print it and then fail at another check, which no run of the unchanged code
  shows. Declined for that reason: a second run with the old text in place. A
  mutant run judges no witness line, so a mutant that changes such a line alone
  counts as survived.
- **Two mutant runs are refused, at exit 2 and ahead of the lane.** One is of
  the record `grace-other-seed-traces-replay`, whatever its tests are named, and
  of each other record that lists its test,
  `grace::traces_of_sixteen_other_seeds_replay_against_the_grace_words`, in
  whatever package and target: the test starts `quint` and a
  trace writer, which the lane's script installs or clears the caller's name
  of, and a rerun would start the caller's. The refusal goes by the two names
  and may be too wide: a test of that name that starts no tool is refused as
  well, which credits nothing. The other is of a lane whose
  target is an integration test named `lib`, the word by which the reproducer
  takes a package's library.
- **A run from a clean tree needs the network.** It runs the lane under a fresh
  home, and the lane installs the pinned Quint tools there, also for a record
  whose tests start no Quint. A caller whose own home holds that install gains
  nothing by it.

The receipt of a `long-run` lane now binds the digest of `commit.txt`, as the
receipts of `workspace`, `loom` and `tlc` do, since `row` holds a stored run to
that digest. This narrows the sentence of the entry of 2026-12-28 by which the
other lanes' receipts keep their form: it holds no more for this lane.

What a caller sees: a receipt of the lane saved ahead of this change, an
otherwise whole import over evidence whose `commit.txt` names the same commit,
differs
from the one derived again, so `credit --receipt` and `aggregate` refuse it as
`unbound-input`. Evidence of a run that ended and left no `commit.txt` gives the
receipt it gave, which
`credit` refuses as `unbound-revision` as before. And a receipt step over
evidence of another commit is refused
and writes no receipt, where it wrote one that `credit` then refused. A
`receipt.json` that stood there ahead of the step stays.

The cases: `each_row_of_the_long_run_lane_ends_as_it_states` of
`crates/kestrike-tools/tests/verify_receipts_replay/row_long_run.rs`, those of
`row_long_run_tests.rs`, and
`a_long_run_record_s_items_hold_the_lane_s_settings_and_the_rows_of_its_own_cases`
of `pointer_tests.rs`.
