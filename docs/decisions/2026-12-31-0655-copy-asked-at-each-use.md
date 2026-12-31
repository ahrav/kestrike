# 2026-12-31. Ask a copy for its commit and its identity at each use

The row judge and the pre-push checks ask a worktree that they made, ahead of
each use that a judgment or a removal rests on, whether it is still that
worktree and whether it still holds its commit.

This adds to the entry [Keep a row's removals and writes inside its scratch
copy](2026-12-30-1502-row-scratch-copy.md), which asks for the identity behind
a run's children, ahead of a check and ahead of the removals.

The commit: `departure` of
`crates/kestrike-tools/src/verify_receipts/pointer_sides.rs` compares a
worktree's `HEAD` and each entry that the commit lists with the commit, and
three places call it:

- the Loom lane's recipe, behind the last reading of Cargo's configuration and
  ahead of the lane's receipt, as `stepped` already did behind the lane's
  steps;
- the plan of a row of exact tests and of a mutant run, behind Cargo's listing
  of the packages in a copy that the plan then drops;
- the pre-push checks, ahead of each check, of a tip and of a base.

Reason: each of the three names a commit in what it says, a receipt, a
target's place or a check's result, and a process that ran in the copy, or
that a check left there, could have changed a tracked file or the commit since
the last comparison.

The row judge takes each file as the commit stores it. The pre-push checks
take it as Git's checkout leaves it: a file that the checkout's attributes
convert is compared through Git's own reading of it, and a submodule's entry
is passed over. Reason: the row judge refuses such a copy where it makes it,
and the pre-push checks judged such a tip before and still do. A push of an
annotated tag is compared with the commit that the tag leads to.

The identity: `strayed` of
`crates/kestrike-tools/src/tools/pre_push_checks/devices.rs` answers for each
use. It compares each directory with the one that was made ahead of listing
any of them, so a directory that another one replaced is not walked. It reads
the worktree's `.git` and the `gitdir` of the directory that Git keeps for it
at each question, since Git finds each of the two by the other's file. And it
asks of Git's directory wherever the worktree holds a `.git` file, also behind
an add that failed or was stopped: Git writes that file ahead of the checkout,
so such an add can have registered the worktree. Without the file Git's
removal refuses the worktree by its own validation and takes nothing.

The question stands at three more places: in the row judge directly behind the
add, ahead of the copy's first use, and in the pre-push checks directly behind
the add of a base, ahead of the reading of its marker file, and once more
behind the last Git child ahead of the base's build. The tip's marker is read
of the tip's commit, since a check has run in its worktree by then.

The recursive removal of the pre-push checks runs only where Git's failed, and
only while the directory that was made stands at the name: a worktree that Git
has removed leaves its name to the next one that is made. The row judge's own
recursive removal stays: it takes the scratch directory with the lane's home,
build and evidence, which Git does not remove.

The copy also stays behind a reading of Cargo's configuration whose output was
not read to its end: one past the bound, one that failed and one whose reader
gave nothing. Reason: the output's end is what shows that no process holds it.
A signal that arrives in the wait for that end, behind the kill at the limit,
ends the reading as that signal. The mutant's file takes its mode ahead of its
name, and its staging name keeps within the 255 bytes of a name.

What a caller sees: a sound tree is judged as before. A check of the hook
whose worktree an earlier check changed does not run and fails the push, and
so does a base's. A row whose plan's copy or whose Loom copy left the commit
ends at exit 2 with no receipt. The reason why a worktree stays is one line,
whatever the entry's name holds.

Limits: a child that changes a tracked file or `HEAD` and puts it back ahead
of the question is not seen, and neither is a process that acts between the
question and the use. The attributes by which the pre-push checks read a
converted file are the worktree's own by then, and a change that the
conversion takes back, as of a line's end under `text`, is not seen. A checkout
under a clean or a smudge filter is not judged by the comparison, and this
repository's attributes set none. The comparison waits for its Git children
with no look at a signal, so a filter that stalls there holds the hook. A
worktree that an add
registered and in which it wrote no `.git` file is not asked of, and Git's
retry behind the row judge's removal takes that registration.

The cases:
`the_copy_is_held_to_the_commit_behind_the_last_reading_of_the_configuration`
of `row_loom_tests.rs`, the two rows of
`crates/kestrike-tools/tests/verify_receipts_replay/row.rs` whose reading of
the targets changes a file of the plan's copy,
`a_checkout_that_converts_a_file_stands_as_checked_out_until_a_file_changes`
of `pointer_sides_tests.rs`,
`a_copy_that_was_moved_during_its_add_is_handed_to_no_work` of
`row_copy_tests.rs`,
`a_worktree_whose_pointer_was_rewritten_is_named_by_that_file_at_each_question`,
`a_worktree_whose_registration_is_gone_is_named_by_a_file_that_leads_to_another`,
`a_hard_link_to_the_worktree_s_git_file_is_not_taken_for_it`,
`the_directory_of_an_add_that_failed_is_asked_of_where_the_worktree_names_it`
and `a_replaced_directory_is_named_with_none_of_its_entries_read` of
`devices_tests.rs`,
`an_output_that_was_not_read_to_its_end_shows_no_end_of_its_writers` and
`a_signal_in_the_wait_behind_the_kill_ends_the_read_as_that_signal` of
`merged_tests.rs`,
`an_entry_s_name_leaves_the_reason_one_line` of `worktree_tests.rs`,
`a_name_of_the_most_bytes_is_written_through_a_sibling_of_no_more` and
`a_stated_mode_stands_on_the_sibling_ahead_of_the_rename` of `write_tests.rs`,
and
`no_check_starts_in_a_worktree_that_an_earlier_check_left_at_other_files_or_another_commit`,
`a_base_s_worktree_that_does_not_hold_the_base_decides_no_comparison`,
`a_base_s_worktree_that_is_replaced_while_its_marker_is_read_gets_no_build` and
`a_directory_that_takes_the_name_of_a_removed_worktree_stays` of
`crates/kestrike-tools/tests/pre_push_checks/row_place.rs`.
