# 2027-01-01. A raise of the fence mark's receipt ceiling takes an entry of its own in step 2 of the activation runbook

On 2027-01-01 we chose to give a standalone raise of `RECEIPT_WRITE_MAX` of
`crates/kestrike/src/failover/loss.rs` an entry of its own, the receipt
ceiling entry of step 2 of `docs/runbooks/failover/RB-activation.md`, from
Revision 307 of that runbook on. The entry covers the fence mark's ceiling
alone. It replaces no entry of [Decisions](../DECISIONS.md): the entry of
2026-12-29 on the fence mark's confirmation, with the limit it keeps the
raise under, and the entry of 2026-12-26 on receipt format 3 stand as
written. So does `docs/runbooks/failover/RB-retirement.md`, which this choice
leaves as it stood.

Reason: the entry of 2026-12-29 has the raise of `RECEIPT_WRITE_MAX` land "as
a change of its own ahead of that change", the change that lets a loop send a
detach. Step 2 asked a person to check seven premises ahead of the first
raise, and no row of the runbook admitted a change that only raises the
ceiling. The one end the runbook stated for a failed premise was that the gate
stays closed, and on a gate that is closed already that end held no raise.

The entry rests on five choices.

1. **One ceiling.** The entry admits a raise of `RECEIPT_WRITE_MAX` and of no
   other ceiling. `RECEIPT_JUDGED_WRITE_MAX` and `RECEIPT_CAUSE_WRITE_MAX`
   stand outside it. Reason: the reader of a running build in RB-retirement
   takes a loop's gate as open on one signed record of step 13 whose change
   opened both the gate and the judged tenure's writer, and a judged raise
   that landed ahead of that change would leave no change that opened both.
2. **What the entry takes, and whose word it is.** The seven premises of step
   2 alone, in each zone. A zone with no disk of `Instance` or `Attached`
   reach and no shard record of such a reach owes no premise, and the entry's
   record shows the two reads. `{runbook_owner}` executes and `{approver}`
   checks, with no signature of step 13; the two check the entry's record
   directly, and the tool `activation-records` is no check of it. A premise
   whose value differs, and a read that cannot be made, holds the raise: the
   change does not land. The runbook's sentences that such a premise keeps
   the gate closed stay word for word. The entry holds for the raise alone,
   and the change that lets a loop act takes step 2 whole once more. The
   entry credits the landing of the raise in the source and no build that
   writes under the raised ceiling, in a zone that owed no premise as well.
   Reason: the rest of step 2 speaks of a loop that acts, and a raise on a
   closed gate has no loop to read those parts on.
3. **The raise is named by values in trees.** The one who lands the raise
   records the landing merge's commit: the ceiling's value in its tree is the
   raised one, and the value in its first parent's tree is the lower one. A
   change that takes step 2 whole does not raise the ceiling. Where the tip
   of `main` that it is merged onto holds the ceiling raised, step 2 walks
   `main`'s first parents from that tip backwards and takes the latest commit
   whose value differs from its own first parent's: that commit has to be the
   recorded landing merge, and its value the one that the entry passed. Step
   13 takes the reads and the walk again at its signature. Each of the two
   steps writes the tip down by its full commit id, so that nobody searches a
   moving tip. A value is read
   from a revision's tree through the format constant that the ceiling's line
   names, and a revision with no one such line has no value and is refused.
   Reason: a search of patch text reads no change that a merge's resolution
   makes and takes a comment for a change, so a raise that was lowered and
   made again could pass on an older record.
4. **The facts hold until the raise is on `main`.** Ahead of the merge the
   record holds each zone's directory version, its list of shard records, the
   inputs of each premise that the zone paid, and that no signature of step 13
   stands. `{runbook_owner}` lets no change of these through from the last
   reading until the merge, and the landing merge's first parent is the tip
   of `main` at which they were read. Where one of them moved, or another
   change landed first, the raise does not land and the entry is taken again.
   Reason: a reading that is repeated near the landing leaves a window in
   which a zone gains a disk, or an input of a paid premise changes, ahead of
   the merge.
5. **The permitted difference.** A standalone raise differs from the tip it
   lands on by a higher value of `RECEIPT_WRITE_MAX`, with the words and the
   tests that state that value or name the entry. A change that holds
   anything else is not the entry's. A lowering is not the entry's and waits
   for a decision of its own. Behind a signature of step 13 the whole change
   that holds a raise waits for a decision of its own and is not split. Step
   6 is not taken for the entry, also where each zone's `{config}` stands.
   Reason: step 6 reads the room above the registrations that a fleet in
   operation makes, and its one end is that the gate stays closed. A raise on
   a closed gate makes no registration and moves no bound, and the change
   that lets a loop act takes step 6 with every other step.

Limits.

- Premise 1 reads each build's source revision by a read that step 11 of the
  runbook marks as blocking. In a zone with a disk of one host's reach the
  entry therefore makes the raise wait for that read.
- The entry of 2026-12-26 on receipt format 3 sets two conditions on the
  raise: the stop on the first list in step 1 of
  `docs/runbooks/failover/RB-wave.md` and the runbook's entry for a reconciler
  executable each take the receipt's formats first. On this tree both are
  open: neither names the receipt's formats. The receipt ceiling entry names
  both, and while either is absent no raise lands, in a zone that owes no
  premise as well. Each of the two is a change of its own. Two rows of the
  case below read the stop on the first list and the status reader entry as
  they stand, with no word of a receipt: a change that makes either take the
  receipt's formats turns the case red and is so led to the entry's sentence
  that both are open.
- No code holds the entry. Rows of
  `crates/kestrike-tools/tests/readiness_words/tables/RB-activation.json` hold
  its sentences under the case
  `a_raise_of_a_receipt_ceiling_takes_step_2_s_receipt_ceiling_entry_of_the_activation_runbook_first`.
  The rows hold words: they count no reader that runs and read no history.
  One row counts the ceiling's line in `loss.rs`: a literal edit of that line
  turns the case red and so names the entry to its author, and the row shows
  nothing more. The premises, the hold and the walk stay a person's.
