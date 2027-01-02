# 2027-01-01. The first raise of a receipt ceiling takes an entry of its own in step 2 of the activation runbook

On 2027-01-01 we chose to give a standalone raise of `RECEIPT_WRITE_MAX` or
`RECEIPT_JUDGED_WRITE_MAX` of `crates/kestrike/src/failover/loss.rs` an entry
of its own, the receipt ceiling entry of step 2 of
`docs/runbooks/failover/RB-activation.md`, from Revision 307 of that runbook
on. A standalone raise is a change that raises one of the two ceilings above
the value that `main` holds, a restore behind a takeback among them, and does
nothing else that owes a step of that procedure or a retake behind step 13's
signature. The rows Outcome, Applies to, Entry conditions and Entry points send
such a change to that entry alone, ahead of its landing, on a closed gate
where no signature of step 13 stands. On an open gate, and behind step 13's
signature on a closed one, no row of that revision admits a raise of either
ceiling: step 2's read of the two ceilings refuses it, and it waits for a
decision of its own. A change that raises a ceiling and owes a step or a retake
besides is split: the raise lands by the entry, and the rest takes its steps,
with none waived for the raise.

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
  entry's record says so with the two reads that show it and the directory's
  version it read. Both reads are taken again in the hour of the landing, and
  the raise lands only where they read as the record has them. Reason: the
  rest of step 2 speaks of a loop that acts, and it binds from the change that
  lets a loop act. A raise on a closed gate has no loop to read those parts
  on.
- **Whose word it is.** `{runbook_owner}` executes and `{approver}` checks,
  with no signature of step 13, as the row Execution ownership has it for an
  entry that is taken alone. The two check the entry's record directly; the
  tool `activation-records` reads the record of steps 1 to 13 and is no check
  of it. Step 13 of the change that lets a loop act reads the entry's record
  with step 2's evidence. Reason: step 13 decides a change that opens a gate
  or ships behind one, and a standalone raise does neither.
- **How long it holds.** For the raise alone. The change that lets a loop act
  takes step 2 whole once more, the seven premises among its reads. Reason: a
  premise reads the builds, the disks and the hosts of a zone, and each can
  change between the raise and that change.
- **Once for each raise of each ceiling.** The entry is taken once for each
  raise of each of the two ceilings and not once for both, a restore behind a
  takeback among the raises, and its record names its ceiling, the value
  raised to, the commit that landed the raise and the entry's result. Reason:
  the judged tenure's ceiling is the one that the disks of one host's reach
  write under, so its raise does not rest on an earlier pass for the fence
  mark's ceiling.

What the entry ends in: a premise whose value differs, and a read that cannot
be made, holds the raise, and the change that raises the ceiling does not
land. The runbook's sentences that such a premise keeps the gate closed stay
word for word.

What the later change owes: a change that takes step 2 whole raises neither
ceiling. Step 2 reads both ceilings at the tip of `main` that the change is
merged onto and at the change's own commit, and refuses a change in which one
differs. For each ceiling that this tip holds raised, it names the record of
the entry that passed for that ceiling and that value, and shows by
`git log -1 -G` over that ceiling's line, in the form the runbook gives for
each ceiling, that the commit the record names is the last commit of that
tip's history that changed the line. A record for the other ceiling, for
another value, of an entry that did not pass or of a raise that a later commit
took back or made again counts for nothing. Step 13 takes both reads and each
record's command again at its signature, against the tip that the change is
merged onto then, and a ceiling that this tip holds raised with no counted
record holds the signature.

What the reader of a running build owes: the section "A single-reach shard" of
`docs/runbooks/failover/RB-retirement.md` keeps its one record, the signed
record of step 13 whose change opened both, and with no such record the gate
is taken as closed. From its Revision 135 on it adds one sentence: where the
raise of `RECEIPT_JUDGED_WRITE_MAX` landed ahead of that change by the entry, a
signed record counts as one whose change opened both only where its own step 2
names the ceiling at the value that the running revision holds and names the
entry's passing record, and an entry record beside no such signed record
leaves the gate closed. The running revision is the first line that the file
at the unit's path prints for `--version`, started by its whole path, once its
SHA-256 equals that of `/proc/PID/exe` of its process, and where that line
does not read the gate is taken as closed. Reason: the raise lands ahead of
the change that opens the gate, with no signature of step 13. That change
takes step 2 whole, whose evidence names the ceilings' lines and the entry's
record, so the two persons of step 13 sign over the raise as well, and no
build reads as open over which no two persons signed for both.

Limits.

- `RECEIPT_CAUSE_WRITE_MAX`, the third ceiling, stands outside the entry.
- Premise 1 reads each build's source revision by a read that step 11 of the
  runbook marks as blocking. In a zone with a disk of one host's reach the
  entry therefore makes the raise wait for that read.
- The entry of 2026-12-26 on receipt format 3 sets two conditions on the raise
  of either ceiling: the stop on the first list in step 1 of
  `docs/runbooks/failover/RB-wave.md` and the runbook's entry for a reconciler
  executable each take the receipt's formats first. On this tree both are
  open: neither names the receipt's formats. The receipt ceiling entry names
  both, and while either is absent no raise lands, in a zone that owes no
  premise as well. Each of the two is a change of its own.
- No code holds the entry. Rows of
  `crates/kestrike-tools/tests/readiness_words/tables/RB-activation.json` hold
  its sentences under the case
  `a_raise_of_a_receipt_ceiling_takes_step_2_s_receipt_ceiling_entry_of_the_activation_runbook_first`,
  and one row of that case counts the lines of the two constants in `loss.rs`.
  A raise turns that row red and so names the entry to its author. The check
  of the premises stays a person's.
