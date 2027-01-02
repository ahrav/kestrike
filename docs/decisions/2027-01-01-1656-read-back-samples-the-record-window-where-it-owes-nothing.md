# 2027-01-01. The soak's read-back samples the record window where it owes nothing, and leaves a withdrawal it sees there to the close

This adds to one sentence of an entry of
[the decision record](../DECISIONS.md) and leaves the entry in place: the
entry of 2026-12-23 that opens "A soak's receipt opens with the run's line
and ends with a line that states how the run concluded". The bullet quotes
the entry's words and says what holds beside them.

- 2026-12-23: "A key that cannot be read while the record window reads
  closed fails the run `Unrenewed`". That holds, and it is the verdict of a
  pass of the read-back that is blocked. It is no longer the read-back's
  only sample of the window. On the record basis a pass that owes nothing
  and is not blocked, which is the pass that ends the read-back, samples
  the record window before it returns (`read_back` in
  `crates/kestrike/src/soak/mod.rs`). Where that sample reads closed and
  no withdrawal stands behind it, the run fails `Unrenewed`. The sample
  can be the first to see a withdrawal, as a suspend is seen at a reading
  of the serving clock: the pass then records nothing, and the withdrawal
  is left to the close's own precedence of failures. The read-back's
  return is the boundary. That sample is the soak's last check for
  `Unrenewed`, and it is not its last look at the window: each poll that
  the close takes behind the return, in its collection, its drain and the
  volume's stop, samples the window where a read or the open fill is
  still live, and counts a closure it sees. No step behind the return
  fails a run `Unrenewed`, so a window that closes there fails no run by
  that closure.

Reason: the read-back returned where it owed nothing with no sample of the
window. A run whose record window closed inside the read-back, with each
record it held already whole, recorded no failure, though the soak's help
text says that a run whose record window closed ahead of the read-back's
end, with no withdrawal of the run's authority by the check that finds it
closed, fails `Unrenewed`. Three cases of
`crates/kestrike/src/soak/reach_tests.rs` hold the three parts:
`a_window_that_closes_with_the_read_back_s_read_owed_on_a_key_already_whole_ends_the_run_unrenewed`
reads the failure at the read-back's own return,
`a_suspend_that_the_read_back_s_last_sample_is_first_to_see_fails_the_run_withdrawn`
holds the withdrawal, and
`a_window_that_closes_just_behind_the_read_back_s_return_yields_no_unrenewed`
holds the boundary. Limits: every case runs over the simulated device,
and no run on a device stands behind this entry.

Two further decisions of the same change stand here, because they decide
what the same samples report.

**Each pause check and each `Unrenewed` verdict of the soak takes one
sample of the record window, and its answer tells a withdrawal from a
closed window.** `sample` in `crates/kestrike/src/soak/mod.rs` answers
open, closed or withdrawn. A withdrawal that stands ahead ends the call
with no reading of the serving clock, and the function asks for the
withdrawal again behind its sample. The three places that record
`Unrenewed` record it for the answer closed alone: the close's entry, a
blocked pass of the read-back and the pass that ends it. For the answer
withdrawn they record nothing, and a blocked pass goes to the head of the
read-back's loop, which reports the withdrawal, so no `Inconclusive` for
a spent patience stands ahead of it. The help text and the runbook say so
in their sentence on `Unrenewed`, which excepts a withdrawal of the run's
authority by the check that finds the window closed, and they promise
nothing less by it: the run fails in each case, and their sentence on a
withdrawal says with which word.

Reason: a suspend closes the window and withdraws the authority at one
reading of the serving clock, and any sample of the soak can be that
reading. The close's entry and a blocked pass asked for a withdrawal
ahead of their sample alone, so a run whose entry or blocked pass was
the first to see a suspend failed `Unrenewed`, which a later `Withdrawn`
does not replace. One suspend has one verdict, whichever of the three
sees it first.

The soak's other looks at the window ask whether a turn is paused
(`paused`): the turn's own check, the samples that count a closure
behind a poll and behind a collection's takes, a refused write, refused
bytes and a refused publication in `advance`, a refused read, and a read
that ends `Quiesced`. There a window that a withdrawal closed at the
check's own sample goes on reading as closed, and a withdrawal that
stood ahead reads as not paused; neither changed. Asking for the
withdrawal behind the sample at these checks too would differ in two
things. A turn whose check is the first to see a suspend would run one
action of the workload on a withdrawn volume, where it counts as paused
and draws none. A refusal at such a check would be recorded at that
call, as `Withdrawn` once the run has served, where it records nothing
there. The run ends `Withdrawn` either way.

**A deadline's collection samples the window behind its takes in two
cases and in no other** (`collect_ready`). The first is a held grant that
it attempted. The second is an open fill that is not paused and holds a
write that the volume refused with no device failure. At a sample that
reads closed the collection counts the closure and pauses that fill, as
a poll does. It judges no fill that an earlier turn paused.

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
window and abort it with no failure where the next turn's poll fails it
`Overdue` for its age. A fill that an earlier turn paused is serviced at
a poll alone: judged again behind the takes, its write could read past
the patience that the poll read it inside.

Cases of `crates/kestrike/src/soak/reach_tests.rs`. For the sample's
answer:
`a_suspend_that_the_close_s_entry_sample_is_first_to_see_fails_the_run_withdrawn`,
`a_suspend_that_a_blocked_pass_of_the_read_back_is_first_to_see_fails_the_run_withdrawn`,
and for the pause checks
`a_turn_whose_pause_check_is_first_to_see_a_suspend_is_paused_and_draws_no_action`,
`a_refused_receive_at_the_first_sight_of_a_suspend_is_the_pause_s`,
`a_refused_publish_at_the_first_sight_of_a_suspend_is_the_pause_s`,
`a_refused_read_at_the_first_sight_of_a_suspend_is_the_pause_s` and
`a_quiesced_read_that_ends_at_the_first_sight_of_a_suspend_is_the_pause_s`.
For the collection:
`a_held_grant_refused_at_a_closure_the_next_read_renews_ends_its_read_as_the_pause_s`,
`a_write_that_a_take_applies_behind_the_window_s_end_pauses_its_fill_at_the_collection`,
`a_collection_with_no_grant_to_attempt_leaves_a_fill_past_its_patience_to_the_next_turn`
and
`a_fill_paused_on_an_earlier_turn_is_not_judged_behind_the_grants_of_a_later_collection`.
No case reaches the pause check at a refused write in `advance` with a
suspend first seen there: each poll and each collection of the soak that
applies such a refusal pauses the fill at its own sample, and `advance`
asks nothing of a paused fill. Limits: every case runs over the
simulated device, and no run on a device stands behind these decisions.
