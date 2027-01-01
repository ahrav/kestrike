# 2026-12-31. Ask a copy for its identity and its commit ahead of what rests on them

The row judge and the pre-push checks ask two questions of a worktree that they
made. One is whether it is still that worktree. The other is whether it still
holds its commit.

This adds to the entry [Keep a row's removals and writes inside its scratch
copy](2026-12-30-1502-row-scratch-copy.md), which asks for the identity behind
a run's children, ahead of a check and ahead of the removals.

Where each is asked:

| Place | Identity | Commit |
| --- | --- | --- |
| the row judge, behind the add, ahead of the copy's first use | yes | yes, by `Scratch::differs` and not by `departure` |
| the plan of a row of exact tests or of a mutant run, behind Cargo's listing of the packages | yes | yes |
| the Loom lane, behind the last reading of Cargo's configuration, ahead of the lane's receipt | ahead of the comparison and behind it | yes |
| the pre-push checks, ahead of each check in a tip's worktree | ahead of the comparison and behind it | yes |
| the pre-push checks, ahead of the build in a base's worktree | ahead of the comparison and behind it | yes |
| either tool, ahead of a removal | yes | no |

A removal asks for no commit: a worktree that a child changed is still the
tool's own and is removed.

The commit: `departure` of
`crates/kestrike-tools/src/verify_receipts/pointer_sides.rs` compares a
worktree's `HEAD` and each entry that the commit lists with the commit.
Reason: each of the places names a commit in what it says, a receipt, a
target's place or a check's result, and a process that ran in the copy, or
that a check left there, could have changed a tracked file or the commit since
the last comparison.

A file is compared with the bytes that the commit stores, and the comparison
starts no filter of Git's. A file that a checkout converts, by the attributes
of its path or by the caller's own configuration of line ends, is therefore
named as one that differs, and no check runs over it. This repository's
attributes convert none. An earlier form asked Git for the blob that the
converted file would be stored as. That starts the caller's clean filters in
the worktree that is judged, and one of them can change a file that was
compared already. The two tools differ by a submodule's entry alone: the row
judge refuses such a copy where it makes it, and the pre-push checks pass the
entry over, as they judged such a tip before. A push of an annotated tag is
compared with the commit that the tag leads to.

The identity: `strayed` of
`crates/kestrike-tools/src/tools/pre_push_checks/devices.rs` answers for each
place. It compares each directory with the one that was made ahead of listing
any of them, so a directory that another one replaced is not walked, and once
more behind its walks. It reads the worktree's `.git`, which has to lead to the
directory that Git keeps for it, and that directory's `gitdir`, which has to
name `.git` in the worktree, since Git finds each of the two by the other's
file. Where the worktree is gone it reads neither file. Where Git's directory
is gone it reads the worktree's `.git` alone, and names it where it leads to
another directory. And it asks of Git's directory wherever the worktree holds a
`.git` file, also behind an add that failed or was stopped: Git writes that
file ahead of the checkout, so such an add can have registered the worktree.
Without the file Git's removal refuses the worktree by its own validation and
takes nothing.

The markers of a base and of a tip, by which the pre-push checks tell whether a
base can be compared, are read of the two commits. A file that a checkout left
at a marker's name is none of the commit's. The listings run ahead of the
base's add. They write into files that are made and unlinked in the new
directory ahead of the first of them, and both files are closed by the add. Reason: a
network file system keeps an unlinked file that is still open as an entry of
its directory, and Git adds a worktree to an empty directory alone.

The pre-push checks add each worktree with `core.sparseCheckout` off. Reason:
Git gives a new worktree the sparse patterns of the one that it is added from
(read on Git 2.50.1), and the comparison asks for each file that the commit
lists, so a worktree of a sparse checkout would be refused by the first file
outside its patterns. The row judge's add takes no such option: the command
refuses a checkout whose index marks an entry as skipped, at its opening
comparison and ahead of any copy.

Where the line on a worktree that stays names Git's removal, the command
stands behind every condition under which it takes the worktree alone, and
that the worktree's `.git` and the `gitdir` of Git's directory lead to each
other is one of them. A worktree that stays because one of those two files
leads elsewhere is named with that file and the path that it holds, and with
no command: the tool asks Git for no removal of it and makes none itself, and
the line says to find out who wrote the file ahead of any removal by hand.

The recursive removal of the pre-push checks runs only where Git's failed, and
only while the directory that was made stands at the name: a worktree that Git
has removed leaves its name to the next one that is made. The row judge's own
recursive removal stays: it takes the scratch directory with the lane's home,
build and evidence, which Git does not remove.

The copy also stays behind a reading of Cargo's configuration whose output was
not read to its end: one past the bound, one that failed and one whose reader
gave nothing. Reason: the output's end is what shows that no process holds it.
A signal that arrives in the wait for that end, behind the kill at the limit,
ends the reading as that signal. The mutant's file takes its mode behind its
bytes and ahead of its name, and its staging name keeps within the 255 bytes of
a name and is never the file's own.

What a caller sees: a sound tree is judged as before, but for one whose
checkout converts a file and one with a tracked file of more than 1 GiB, which
the comparison does not read. A push from a sparse checkout is judged over the
whole commit, and the row judge refuses such a checkout, as it did. A check of the hook whose worktree an earlier check
changed does not run and fails the push, and so does a base's. A row whose
plan's copy or whose Loom copy left the commit ends at exit 2 with no receipt.
The reason why a worktree stays is one line, whatever the entry's name holds.

Limits: a child that changes a tracked file or `HEAD` and puts it back ahead
of the question is not seen, and neither is a process that acts between the
question and the use. The comparison waits for its Git children with no look
at a signal. A worktree that an add registered and in which it wrote no `.git`
file is not asked of, and Git's retry behind the row judge's removal takes that
registration. On a host other than Linux the pre-push checks start the contract
check with no comparison ahead of it.

The cases:
`the_copy_is_held_to_the_commit_behind_the_last_reading_of_the_configuration`
of `row_loom_tests.rs`, the two rows of
`crates/kestrike-tools/tests/verify_receipts_replay/row.rs` whose reading of
the targets changes a file of the plan's copy,
`a_comparison_starts_no_filter_and_names_a_file_that_a_checkout_converted`
of `pointer_sides_tests.rs`,
`a_copy_that_was_moved_during_its_add_is_handed_to_no_work` and
`a_copy_whose_file_leads_elsewhere_is_refused_with_no_command_that_removes_it` of
`row_copy_tests.rs`,
`a_worktree_whose_pointer_was_rewritten_is_named_by_that_file_at_each_question`,
`a_worktree_whose_registration_is_gone_is_named_by_a_file_that_leads_to_another`,
`a_hard_link_to_the_worktree_s_git_file_is_not_taken_for_it`,
`the_directory_of_an_add_that_failed_is_asked_of_where_the_worktree_names_it`,
`a_replaced_directory_is_named_with_none_of_its_entries_read` and
`a_directory_that_is_replaced_during_the_walk_is_named_behind_it` of
`devices_tests.rs`,
`an_output_that_was_not_read_to_its_end_shows_no_end_of_its_writers` and
`a_signal_in_the_wait_behind_the_kill_ends_the_read_as_that_signal` of
`merged_tests.rs`,
`an_entry_s_name_leaves_the_reason_one_line` and
`a_worktree_whose_file_leads_elsewhere_stays_with_no_command_that_removes_it` of
`worktree_tests.rs`,
`a_name_of_the_most_bytes_is_written_through_a_sibling_of_no_more`,
`a_drawn_name_that_is_the_target_s_own_is_drawn_again` and
`a_stated_mode_stands_on_the_sibling_ahead_of_the_rename` of `write_tests.rs`,
and
`no_check_starts_in_a_worktree_that_an_earlier_check_left_at_other_files_or_another_commit`,
`no_check_starts_in_a_worktree_that_was_moved_during_its_comparison`,
`a_push_from_a_sparse_checkout_runs_its_checks_over_the_whole_commit`,
`a_base_s_worktree_that_does_not_hold_the_base_decides_no_comparison`,
`a_marker_that_stands_in_the_base_s_worktree_alone_is_not_the_base_s`,
`a_base_s_worktree_that_is_replaced_while_its_marker_is_read_gets_no_build` and
`a_directory_that_takes_the_name_of_a_removed_worktree_stays` of
`crates/kestrike-tools/tests/pre_push_checks/row_place.rs`.
