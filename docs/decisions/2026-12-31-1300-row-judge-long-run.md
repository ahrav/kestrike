# 2026-12-31. The row judge serves the job `long-run`, whose recipe it reads from the workflow

`verify-receipts row` has an arm for the job `long-run`, in
`crates/kestrike-tools/src/verify_receipts/row_long_run.rs`, and `admit` reads
a row's link to a record of that job. The two entries of 2026-12-23 in
[Decisions](../DECISIONS.md) brought the arms of `loom` and `tlc` in the same
way. Reason: records of this lane state claims on seeded histories that no
`workspace` case makes, and no row could name one.

- **The recipe is read and not typed.** The arm takes the job's two steps, the
  lane's and its summary's, from the workflow of the judged commit, where the
  arms of `workspace`, `loom` and `tlc` hold theirs as text that a case
  compares with the checkout. Reason: a change of the step's limit then needs
  no change of the arm, and a row judged at an earlier commit runs that
  commit's step.
- **The arm takes the lines of the job that it knows and refuses every other
  one**, at exit 2 and ahead of the lane: a key of the job or of a step outside
  its list, an environment entry other than `EVIDENCE`, a `run` in a form other
  than one line or an even folded block, and a command other than the job's own
  four. Reason: a list of what to refuse, as the arm held it first, let through
  what it did not name, such as a step that sets a count through
  `${{ github.env }}`. The cost is that a new step or a new key of the job also
  needs a line in the arm; the unit case that reads the checkout's own workflow
  fails until it has one. The arm reads lines and no YAML.
- **A mutant run reruns the record's cases** in the target that the
  inventory's `qualified` entry names, by its package alone, as the lane builds
  it. It reads whether a case passed and none of its witness lines, so a
  mutant that changes such a line alone counts as survived. That errs on the
  safe side: no mutant counts as rejected by it.

The receipt of a `long-run` lane now binds the digest of `commit.txt`, as the
receipts of `workspace`, `loom` and `tlc` do, since `row` holds a stored run to
that digest. This narrows the sentence of the entry of 2026-12-28 by which the
other lanes' receipts keep their form: it holds no more for this lane.

What a caller sees: a receipt of the lane saved ahead of this change differs
from the one derived again, so `credit --receipt` and `aggregate` refuse it as
`unbound-input`; and a receipt step over evidence of another commit ends with
no receipt, where it wrote one that `credit` then refused.

The cases: `each_row_of_the_long_run_lane_ends_as_it_states` of
`crates/kestrike-tools/tests/verify_receipts_replay/row_long_run.rs`, and those
of `row_long_run_tests.rs`.
