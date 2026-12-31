# 2026-12-30. Keep a row's removals and writes inside its scratch copy

A run of `verify-receipts row` removes and writes inside its scratch copy
alone: it removes nothing of a copy that holds a directory of another device
than its own, or at one of whose names another entry stands than the directory
that the run made, and it writes a mutant's text, the output of each child and
the reruns' directories as new entries.

This adds to the entry of 2026-12-24 in [Decisions](../DECISIONS.md) that
opens "`verify-receipts row` takes its receipt's place behind its own words",
which keeps the command's one receipt out of the checkout, its Git directories
and the evidence: the command's removals and its writes beside that receipt
now stay out of them too.

The removal: `Scratch` of
`crates/kestrike-tools/src/verify_receipts/row_copy.rs` reads the device and
the inode of its directory and of the worktree's at their making, and of the
directory that Git keeps for the worktree in the repository's own behind the
add, and `removal` asks `strayed` of
`crates/kestrike-tools/src/tools/pre_push_checks/devices.rs` ahead of Git's
removal of the worktree and of the recursive one behind it: whether every
directory below the first and below Git's stands on that directory's own
device, and whether the three names still lead to the directories that were
made, whose descriptors the run holds open, so that no later directory takes
the inode number of one of them. Where one does not, or cannot be read, a
directory that the run may not list among them, or the `.git` file of a
worktree that Git added does not name Git's own directory, the run ends at
exit 2 by that entry's name with the copy left whole, whatever its judgment
said, and says how the copy is cleared. Reason: neither removal read a device,
so a file system that was mounted in the copy while a judgment ran lost its
files; and Git's removal goes through a link at the worktree's name, so where
a child of the run had moved the worktree or the copy and left a link, it
emptied the directory behind the link, and the run ended credited. Git's
removal also empties the directory that Git keeps for the worktree, so the
same is asked of that one.

The run asks the same question behind each of its children as well, the Cargo
that reads the configuration among them, ahead of every later step and ahead
of the lane's receipt, and there holds too that the three names lead
somewhere. Where that Cargo was not seen to end, or a process still held its
output open when the time of the reading was over, the copy stays, as behind a
child of the arm; the reader says which (`Unread` of
`crates/kestrike-tools/src/tools/cargo_config/merged.rs`). Reason: a
comparison with the judged commit passes through a link to any worktree that
stands at it, and the mutant's text was then written into that worktree; and
the lane's receipt, which the command itself saves in the copy, would replace
a file of a file system that a lane left mounted there.

The mutant: `rerun` of `row_workspace.rs` writes the text through
`hit_gate::write_receipt`, a new file that is renamed over the target, and
gives it the target's mode. Reason: the text was written through the target's
name, so where a child of the run had made the target a second name of another
file, as a hard link to the checkout's own file does, that file changed.

The other names that the command gives a child beside the worktree: the two
files of a child's output and the directory of a rerun are made new, and a
name that is taken ends the run at exit 2 ahead of that child; the build
directory of a mutant run is held ahead of each child to a directory of the
caller's alone, as the home and the temporary directory already were. That
holds the name alone: a link that an earlier child left below the build
directory is not looked for, and the next build writes through it. Reason: the
command opened the output files by their names and truncated them, so a link
or a second name that an earlier child had left there emptied a file outside
the copy, the checkout's own lane script among those tried; and through a link
at one of the two directories' names the reproducer's files and the build went
outside it.

The pre-push checks: a worktree of a pushed tip and one of a base commit are
removed by the same two steps, and any commit's code runs in them, so
`removals` of `crates/kestrike-tools/src/tools/pre_push_checks/worktree.rs`
asks the same question by the same function. Such a worktree stays whole and
registered, one line on standard error names it with the reason, and the exit
of the hook stays the result of its checks. The hook asks the same ahead of
each check that it starts in a worktree, since it writes files of its own
there first: a check whose worktree does not stand by then does not run and is
one of the push's failures.

Limits: the question is asked behind the end of the children that the caller
started, and a process that is still running then, as one that left its
child's group, can mount a file system or move a name between the question and
the removals, which is not seen; a bind mount of the copy's own file system
has the copy's device and passes, so the files behind it can go and the copy
can stay behind in part; data of the same file system that a child moved below
a held directory goes with the copy, and a receipt that a child left in the
evidence directory is replaced; and what a child writes by itself, the
reproducer inside its own directory among them, is no write of the command and
is held to nothing here.

Left as they are: twelve other calls of `remove_dir_all` in the tools
crate's sources outside test code, none of which looks below its directory for
another file system. In none of their directories does the code of another
commit run. The checkout's own code runs beside four of them: build scripts
and procedural macros under two, a `cargo test` that is handed the directory
in its `PATH` under one, and the suite, whose runner is given the directory's
path, under one.

Left as well, though a commit's code runs in their worktrees: the tools
`red-green` and `mutants-diff`, which remove a worktree by Git and what is
left of it by the crate's own walker, the tool `start-form-overlays`, which
removes one by Git and the directory above it by `remove_dir_all`, and the
plants' runner, which removes one by Git alone. None of the four asks the
question ahead of Git's removal.

The cases:
`a_copy_with_an_entry_of_another_device_is_refused_with_nothing_removed`,
`a_copy_that_was_moved_is_refused_with_nothing_removed`,
`a_copy_is_removed_by_the_bytes_of_its_path`,
`the_directory_that_git_keeps_for_a_copy_is_asked_of_and_seen_to_go`,
`no_copy_stands_under_a_path_that_a_line_cannot_hold`,
`a_copy_stays_only_behind_a_reading_that_can_still_run`,
`a_copy_that_cannot_be_made_takes_nothing_that_it_did_not_make` and
`a_run_whose_copy_leads_to_another_file_system_ends_refused_and_takes_no_file_there`
of `row_copy_tests.rs`,
`a_reading_of_the_configuration_leaves_the_copy_as_it_was_or_is_refused` of
`row_loom_tests.rs`,
`the_reading_ahead_of_a_removal_reaches_each_directory_below_the_tree`,
`a_worktree_s_git_file_is_a_regular_file_that_names_a_directory` and
`a_made_directory_is_held_open_so_no_later_one_takes_its_number` of
`devices_tests.rs`,
`a_tip_s_worktree_with_an_entry_of_another_device_stays_and_the_checks_decide_the_exit`,
`a_base_s_worktree_with_an_entry_of_another_device_stays_and_the_checks_decide_the_exit`
and `the_recursive_removal_takes_nothing_where_no_question_passed` of
`worktree_tests.rs`,
`a_worktree_moved_behind_a_link_stays_whole_and_the_checks_decide_the_exit`,
`no_check_starts_in_a_worktree_that_is_not_the_one_the_tool_added` and
`a_worktree_whose_directory_of_git_was_replaced_stays_and_the_checks_decide_the_exit`
of `crates/kestrike-tools/tests/pre_push_checks/row_place.rs`, which run the
hook, and the rows of
`crates/kestrike-tools/tests/verify_receipts_replay/row.rs` whose child leaves
a second name of the checkout's own file at the mutant's target, a link or a
second name at one of the command's own names, a link at the name of the
worktree that it moved, no entry at that name, or another directory in the
place of the one that Git keeps.
