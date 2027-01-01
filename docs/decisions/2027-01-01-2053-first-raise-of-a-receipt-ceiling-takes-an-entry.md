# 2027-01-01. The first raise of a receipt ceiling takes an entry of its own in step 2 of the activation runbook

On 2027-01-01 we chose to give a change that raises `RECEIPT_WRITE_MAX` or
`RECEIPT_JUDGED_WRITE_MAX` of `crates/kestrike/src/failover/loss.rs` for the
first time an entry of its own, the receipt ceiling entry of step 2 of
`docs/runbooks/failover/RB-activation.md`, from Revision 298 of that runbook
on. The rows Outcome, Applies to, Entry conditions and Entry points send such
a change to that entry alone, ahead of its landing, on a closed gate as on an
open one.

Reason: step 2 asked a person to check seven premises ahead of the first raise
of either ceiling, and no row of the runbook admitted a change that only
raises one. The author of such a change was sent to no check. The one end the
runbook stated for a failed premise was that the gate stays closed, and on a
gate that is closed already that end held no raise.

This continues two entries of [Decisions](../DECISIONS.md), and both stay as
written. The entry of 2026-12-29 on the fence mark's confirmation has the
raise of `RECEIPT_WRITE_MAX` land "as a change of its own ahead of that
change". The entry of 2026-12-26 on receipt format 3 calls the raise "a step
of activation". Neither said which step a raise takes.

The entry rests on four choices.

- **What the entry takes.** The seven premises of step 2 alone, in each zone.
  A zone whose directory lists no disk of `Instance` or `Attached` reach and
  whose store holds no shard record of such a reach owes no premise, and the
  entry's record says so with the two reads that show it. Reason: the rest of
  step 2 speaks of a loop that acts, and it binds from the change that lets a
  loop act. A raise on a closed gate has no loop to read those parts on.
- **Whose word it is.** `{runbook_owner}` executes and `{approver}` checks,
  with no signature of step 13, as the row Execution ownership has it for an
  entry that is taken alone. Step 13 of the change that lets a loop act reads
  the entry's record with step 2's evidence. Reason: step 13 decides a change
  that opens a gate or ships behind one, and a raise does neither.
- **How long it holds.** For the raise alone. The change that lets a loop act
  takes step 2 whole once more, the seven premises among its reads. Reason: a
  premise reads the builds, the disks and the hosts of a zone, and each can
  change between the raise and that change.
- **Once for each ceiling.** The entry is taken once for each of the two
  ceilings and not once for both. Reason: the judged tenure's ceiling is the
  one that the disks of one host's reach write under, so its raise does not
  rest on an earlier pass for the fence mark's ceiling.

What the entry ends in: a premise whose value differs, and a read that cannot
be made, holds the raise, and the change that raises the ceiling does not
land. The runbook's sentences that such a premise keeps the gate closed stay
word for word.

What the later change owes: a change that takes step 2 whole holds no raise of
its own. For each of the two ceilings that its tree holds raised, step 2
records the commit of `main` that holds the raise, shows by
`git merge-base --is-ancestor` that it is an ancestor of the commit the change
is cut from, and names the entry's record. A change that holds the raise
itself, and a raise with no record of its entry, does not pass step 2.

Limits.

- `RECEIPT_CAUSE_WRITE_MAX`, the third ceiling, stands outside the entry.
- Premise 1 reads each build's source revision by a read that step 11 of the
  runbook marks as blocking. In a zone with a disk of one host's reach the
  entry therefore makes the raise wait for that read.
- The entry of 2026-12-26 on receipt format 3 sets a condition on the raise of
  either ceiling: the runbook's entry for a reconciler executable takes the
  receipt's formats first. The receipt ceiling entry names that condition.
  Step 11, which holds the entry for a reconciler executable, states no such
  read yet, and its sentence is a change of its own.
- No code holds the entry. Rows of
  `crates/kestrike-tools/tests/readiness_words/tables/RB-activation.json` hold
  its sentences under the case
  `a_raise_of_a_receipt_ceiling_takes_step_2_s_receipt_ceiling_entry_of_the_activation_runbook_first`,
  and one row of that case counts the lines of the two constants in `loss.rs`.
  A raise turns that row red and so names the entry to its author. The check
  of the premises stays a person's.
