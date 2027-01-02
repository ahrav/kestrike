# 2027-01-01. The soak's read-back samples the record window where it owes nothing, and leaves a withdrawal it sees there to the close

This adds to two sentences of an entry of
[the decision record](../DECISIONS.md) and leaves the entry in place: the
entry of 2026-12-23 that opens "A soak's receipt opens with the run's line
and ends with a line that states how the run concluded". Each bullet
quotes the entry's words and says what holds beside them.

- 2026-12-23: "A key that cannot be read while the record window reads
  closed fails the run `Unrenewed`". That sentence is NOT KEPT in one
  case: where the check of the blocked pass is itself the first to see a
  withdrawal of the run's authority, as a suspend is seen at a reading of
  the serving clock. The run then fails `Withdrawn`, and it passes in no
  case. The case
  `soak::reach_tests::a_suspend_that_a_blocked_pass_of_the_read_back_is_first_to_see_fails_the_run_withdrawn`
  shows it. In every other case the sentence holds, and it is the verdict
  of a pass of the read-back that is blocked. That pass is no longer the
  read-back's only check of the window. On the record basis a pass that
  owes nothing and is not blocked, which is the pass that ends the
  read-back, samples the record window before it returns (`read_back` in
  `crates/kestrike/src/soak/mod.rs`). Where that sample reads closed and
  no withdrawal stands behind it, the run fails `Unrenewed`. The sample
  can be the first to see a withdrawal: the pass then records nothing,
  and the withdrawal is left to the close's own precedence of failures.
  That sample is the boundary, and not the moment at which the read-back
  returns: it is the close's last check for `Unrenewed`, and a window
  that closes behind it fails no run `Unrenewed`. It is not the soak's
  last look at the window: each poll that the close takes behind it, in
  its collection, its drain and the volume's stop, samples the window
  where a read or the open fill is still live, and counts a closure it
  sees.
- 2026-12-23: "at the close a read is cancelled with its bytes unchecked,
  which records no failure". That is NOT KEPT where the cancelled read
  holds bytes: the soak compares the bytes it was given, and where they
  are not the first bytes of the content of the read's key and
  generation, or are more of them than the record holds, the run fails
  `Bytes`, as the case
  `soak::reach_tests::a_read_that_the_close_cancels_with_a_wrong_first_part_fails_the_run_as_bytes`
  shows.

Reason: the read-back returned where it owed nothing with no sample of the
window. A run whose record window closed inside the read-back, with each
record it held already whole, recorded no failure, and a run whose
read-back was blocked at the same closure failed `Unrenewed`. Three cases
of `crates/kestrike/src/soak/reach_tests.rs` hold the three parts:
`a_window_that_closes_with_the_read_back_s_read_owed_on_a_key_already_whole_ends_the_run_unrenewed`
reads the failure at the read-back's own return,
`a_suspend_that_the_read_back_s_last_sample_is_first_to_see_fails_the_run_withdrawn`
holds the withdrawal, and
`a_window_that_closes_just_behind_the_read_back_s_return_yields_no_unrenewed`
holds the boundary. Limits: every case runs over the simulated device,
and no run on a device stands behind this entry.

Three further decisions of the same change stand here, because they
decide what the same samples and the reads they end report.

**Each pause check and each of the close's three checks for `Unrenewed`
takes one sample of the record window, and its answer tells a withdrawal
from a closed window.** `sample` in `crates/kestrike/src/soak/window.rs`
answers open, closed or withdrawn. A withdrawal that stands ahead ends
the call with no reading of the serving clock, and the function asks for
the withdrawal again behind its sample. The close's three checks record
`Unrenewed` for the answer closed alone: the close's entry, a blocked
pass of the read-back and the pass that ends it. For the answer
withdrawn they record nothing, and a blocked pass goes to the head of
the read-back's loop, which reports the withdrawal, so no `Inconclusive`
for a spent patience stands ahead of it. This changes the word a run
fails with, and not whether it fails: a run whose check is the first to
see a withdrawal fails `Withdrawn` where it failed `Unrenewed`. A due
shard-record read is the soak's other place that records `Unrenewed`,
at the third read in a row that leaves the window closed (`renew`); it
takes no sample of this kind. The help text and the runbook name the
close's three checks in their sentence on `Unrenewed` and say no more.

Reason: a suspend closes the window and withdraws the authority at one
reading of the serving clock, and any sample of the soak can be that
reading. The close's entry and a blocked pass asked for a withdrawal
ahead of their sample alone, so a run whose entry or blocked pass was
the first to see a suspend failed `Unrenewed`, which a later `Withdrawn`
does not replace. The close now reports such a suspend as a withdrawal
under its rules for the first failure: it ends the run `Withdrawn` where
no other failure stands ahead of it, and it joins a failed receipt line
that was recorded first.

The soak's other looks at the window ask whether a turn is paused
(`paused`): the turn's own check, the samples that count a closure
behind a poll and behind a collection's takes, a fill that reads failed,
refused bytes and a refused publication in `advance`, a refused read,
and a read that ends `Quiesced`. There a window that a withdrawal closed
at the check's own sample goes on reading as closed, and a withdrawal
that stood ahead reads as not paused; neither changed. Asking for the
withdrawal behind the sample at these checks too would differ in two
things. A turn whose check is the first to see a suspend would run one
action of the workload on a withdrawn volume, where it counts as paused
and draws none. A refusal at such a check would be recorded at that
call, as `Withdrawn` once the run has served, where it records nothing
there. The run ends `Withdrawn` either way.

**A deadline's collection samples the window behind its takes in two
cases and in no other** (`collect_ready`). The first is a held grant that
it attempted. The second is an open fill that is not paused, a write of
which one of the collection's own takes ended with no success and no
device failure. The collection reads the second from the fill's counts
ahead of its first take and behind its last: more units left the
outstanding ones than joined the completed ones, and no device failed a
write. It does not read it from the fill's progress, which reads failed
wherever the window admits no fill at the volume's latest sample, also
for a fill whose every write succeeded. At a sample that reads closed
the collection counts the closure and pauses that fill, as a poll does.
It judges no fill that an earlier turn paused.

Reason: both can be the first to meet the window's end where no poll
stands to sample it, and the next turn's shard read can reopen the
window before a poll does. A held grant's submit is refused at the
window's end, and with no sample there the closure went uncounted and
the refused read's `Quiesced` end failed the run `Read`. A take applies
a write's terminal behind a deadline pass of the volume, which can be
the first to read the window's end: the volume then refuses the write,
no device failed it, and with no sample there the next turn read the
refusal on a reopened window and failed the run `Fill` with cause
`Write`. A sample in any other collection would pause a fill at a closed
window and abort it with no failure where the next turn judges it: a
fill past its patience fails `Overdue` there, and a fill whose writes
all succeeded is published and read back, so a write that the device
changed under a reported success is met by the read-back. A fill that
an earlier turn paused is serviced at a poll alone: judged again behind
the takes, its write could read past the patience that the poll read it
inside.

**The bytes that a read was given are compared whatever ends the read**
(`done`). A read that ends `Complete` is compared whole. A read that ends
`Quiesced` is compared ahead of each ground that makes such an end the
pause's, the window that reads closed where the soak hears of the end
and the closure counted since the read's admission. A read that the
soak's own cancel ends is compared where it ends. The bytes are the
first bytes of the content of the read's key and generation, and no more
of them than the record holds. Where they are not, the run fails
`Bytes`, as a complete read of those bytes does. The key is not marked
whole, the rest that never came is no failure, and a read that was given
no byte has nothing to compare.

Reason: the soak checks every byte it reads against content it
generates itself, and the end of a read takes no byte it was given out
of that. The closure that a collection counts behind a held grant made
a `Quiesced` end the pause's where it had failed the run `Read`, and a
read that already held bytes of another record then left the ledger
with no failure. A read that the close cancels left so all along. A
buffer joins a read only whole: the soak copies a chunk that the volume
verified and handed over, in a poll or in a take, and nothing else
writes a read's bytes. A completion that a cancelled read left at the
device is not asked for, so its bytes stay unchecked, as the help text
states.

Cases of `crates/kestrike/src/soak/reach_tests.rs`. For the sample's
answer:
`a_suspend_that_the_close_s_entry_sample_is_first_to_see_fails_the_run_withdrawn`,
`a_suspend_that_a_blocked_pass_of_the_read_back_is_first_to_see_fails_the_run_withdrawn`,
and for the pause checks
`a_turn_whose_pause_check_is_first_to_see_a_suspend_is_paused_and_draws_no_action`,
`a_refused_receive_at_the_first_sight_of_a_suspend_is_the_pause_s`,
`a_fill_that_reads_failed_at_the_first_sight_of_a_suspend_is_the_pause_s`,
`a_refused_publish_at_the_first_sight_of_a_suspend_is_the_pause_s`,
`a_refused_read_at_the_first_sight_of_a_suspend_is_the_pause_s` and
`a_quiesced_read_that_ends_at_the_first_sight_of_a_suspend_is_the_pause_s`.
The pause check of `advance` for a fill that reads failed is reached
with no write ended: a window that closed inside the turn makes the
fill's progress read failed at the volume's latest sample. Its case
holds it with a write still at the device and with a ready fill, which
the pause ends there and which does not go on to its publication.
For the collection:
`a_held_grant_refused_at_a_closure_the_next_read_renews_ends_its_read_as_the_pause_s`,
`a_write_that_a_take_applies_behind_the_window_s_end_pauses_its_fill_at_the_collection`,
`a_collection_with_no_grant_to_attempt_leaves_a_fill_past_its_patience_to_the_next_turn`,
`a_fill_past_its_patience_whose_write_succeeded_ahead_of_a_take_at_the_window_s_end_ends_overdue`,
`a_write_the_device_changed_that_succeeded_ahead_of_a_take_at_the_window_s_end_fails_the_read_back`,
`a_fill_paused_on_an_earlier_turn_is_not_judged_behind_the_grants_of_a_later_collection`
and
`a_paused_fill_whose_write_returns_in_the_close_is_aborted_in_the_read_back_with_no_failure`.
For the bytes a read was given:
`a_read_that_a_closure_ends_with_the_first_part_of_its_content_is_the_pause_s_and_not_whole`,
`a_read_that_ends_at_the_window_s_end_with_a_wrong_first_part_fails_the_run_as_bytes`,
`a_read_that_ends_at_the_window_s_end_with_more_bytes_than_its_record_fails_the_run_as_bytes`,
`a_read_that_ends_behind_a_renewed_closure_with_a_wrong_first_part_fails_the_run_as_bytes`,
`a_read_that_the_close_cancels_with_a_wrong_first_part_fails_the_run_as_bytes`,
`a_read_that_the_close_cancels_with_the_first_part_of_its_content_is_no_failure`
and `a_read_that_the_close_cancels_with_no_byte_is_no_failure`.
Limits: every case runs over the simulated device, and no run on a
device stands behind these decisions.
