# 2027-01-02. The two stops that a raise of a receipt ceiling waits for stand in the runbooks

The entry of 2026-12-26 in `docs/DECISIONS.md` that opens "Format 3 of the
replacement receipt holds the judged tenure" sets a condition on the raise of
either ceiling of the receipt's writers: the stop on the first list in step 1
of `docs/runbooks/failover/RB-wave.md` and the entry of
`docs/runbooks/failover/RB-activation.md` for a reconciler executable take the
receipt's formats first. That condition is met by the sections below. This file
replaces no entry, and that entry stays as it is.

**The sections.**

- `RB-wave.md`, step 1, the Action's paragraph on the two lists. The first
  list's stop holds on receipt formats 2, 3 and 4 beside volume format 4 and
  shard record format 4: a build of the list that declares writes of a receipt
  format outside the receipt read range of the target's set, or of the set of a
  reconciler of the zone, ends the wave, and so does a range of a reconciler
  that cannot be read. The words are those of step 1 of `RB-rollback.md`. The
  Outcome row and the step's Expected invariant name the stop, and "The code at
  step 1" says what a build of this revision declares.
- `RB-activation.md`, step 11, the status reader entry, under "The receipt
  read". Ahead of each install of a reconciler executable, on a closed gate and
  on an open one, the executable's receipt read range is held against the
  format of each stored receipt, by the scan of `RB-wave.md` step 1, and against
  each receipt format that a build of the first list declares writes of. A
  format outside the range, or a read that cannot be made, holds the install and
  nothing else: no run is ended and no start is held. The step's Deviation and
  Evidence and the Required access row name the read.
- `RB-activation.md`, step 11, the paragraph on the put-back that completes a
  failed entry. Behind the put-back a person makes the same scan against the
  returned file's receipt read range. A receipt outside the range, or a read
  that cannot be made, escalates at once, names the shards that stand still,
  and says that no isolated loss is decided in that zone until a file that
  reads them is installed. Nobody puts the failed file back to reach them. The
  read holds no put-back and no start.
- `RB-rollback.md`, step 1, Rollback or roll-forward. A forward wave behind a
  rollback that ended on an unread receipt read range of a reconciler ends at
  its own step 1 as well.

**Reason.** The scan of a wave reads the receipts that stand at its moment. A
build can have written a marked receipt that stands no more, since a raise of
the attempt writes a receipt of format 2 in format 1, and a restore of the
store can bring one back. The list of the builds that ran against the store
shows such a writer where the scan does not. The entry for an executable read
the status schema and, on an open gate, declared sets, and no stored record, so
a file that reads receipt format 1 alone passed it over a marked receipt.

**Why the put-back takes a read and no stop.** The text before this change
put the replaced file back with no read at all, so the read asks more than it
did. Under the read the returned loop reads such a shard as `Unobserved`, takes
no step for it and decides no isolated loss in the zone: it withholds, and it
serves nothing wrong. Under a stop the whole zone has no loop, no status and no
gate, and every put-back would be held while the record of the first list
cannot be read. So the stop was not taken.

**What holds the words.** Two cases of the word tables under
`crates/kestrike-tools/tests/readiness_words/tables/`:
`a_committed_wave_ends_ahead_of_a_target_or_a_reconciler_that_leaves_out_a_receipt_format_a_listed_build_wrote`
in `RB-wave.json` and
`a_committed_install_of_a_reconciler_executable_holds_its_receipt_read_range_to_the_stored_receipts_and_to_the_formats_its_history_wrote`
in `RB-activation.json`. Each refuses the wording that names a write range in
the place of the read range, and each pins the three write ceilings of
`crates/kestrike/src/failover/loss.rs` at format 1: both texts say that a build
of this revision writes format 1 alone, and the change that raises a ceiling
turns both cases red until those sentences are written again.

**The bound of words stays.** The hand row of the case
`a_committed_rollout_runbook_holds_its_steps_to_a_bound_of_words` for
`RB-wave.md` is as it was. Three sentences of step 1's Action that give nobody
an act went, word for word and with their rows of the word tables, to "The
code at step 1", behind its sentence on the line `family=SuffixBound` of two
builds: the one that opens "An owner admits a planned restart by the charge",
the one that opens "The link is a second ground since link version 11" and
the one that opens "The order also holds a rule that the zone's loop and a
host's agent keep between them". They stood between the sentence on that line
and the step's sentence "On one host the agent moves ahead of the host's first
owner process", which stays.

**What this does not say.** The record that holds the first list is still a
blocked read of `RB-wave.md` and `RB-rollback.md`, so the receipt read holds
each install until that record can be read. Neither ceiling is raised here,
and no write limit, no code and no premise of `RB-activation.md` step 2
changes.
