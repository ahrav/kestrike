# 2026-12-26. `MOUNT_CASE` of `scripts/rust-lane.sh` lists fifty-six cases: two cases of the covering rule on real mounts join the fifty-four

The two, of `bind::identity_real_mounts_tests` in
`crates/kestrike/src/bind/identity_real_mounts_tests.rs`:
`a_lookup_through_a_descriptor_link_to_a_file_a_later_mount_hides_is_refused`
and
`a_base_below_a_working_directory_that_a_mount_covers_answers_for_no_entry`.
Each runs through `run_body`, so the workspace lane's step `unheld_case`
runs its body outside the hold and requires its `body ran` line. The
word `unheld` of `lane-read` requires fifty-six names and refuses a list
of another count with `MOUNT_CASE lists N cases that mount, not
fifty-six`.

Reason: each case mounts in user, process and mount namespaces of a
forked copy. The copy mounts a `tmpfs` as its root directory with a
fresh `proc` below it and changes root into it. The first case then
binds a file over an entry of that `proc` and hides the bind behind a
bind of `proc/sys` on itself or behind a second `proc`. The second
mounts a `tmpfs` below `proc` and a `tmpfs` over its working directory.
Under the lane's Landlock
hold each ends at its first mount and passes through its `not run`
path, and no step outside the hold required its body. So no lane
checked the refusal of a lookup through a descriptor link to a file
that a later mount hides, or of a base spelled from a working directory
that a mount covers.

What the two ask of the lane's host, cases of the list ask already:
user, process and mount namespaces that the lane's user can make and a
mount of `proc` in them, as the case of
`bind::walk_thread_capability_tests` does, a change of root, as the
cases of `bind::configfs_pin_tests` do, and mounts of a `tmpfs` and
binds.

Two further cases of the same file mount as well and stand outside the
list: `a_base_held_on_the_lower_of_two_stacked_proc_mounts_answers_for_no_entry`
and `an_entry_whose_parent_step_enters_a_mount_on_the_root_directory_is_refused`.
Held, each passes without its body, and no lane runs those two bodies.
The comment above the list says that the suite holds cases that mount
and are not listed.

The count. This replaces the count of the entry of 2026-12-29 in
[Decisions](../DECISIONS.md), under "Judges and receipts", that opens
"`MOUNT_CASE` of `scripts/rust-lane.sh` lists fifty-two cases". That
entry states fifty-two, and the list held fifty-four ahead of this
change: two cases of `bind::boot_mark_tests`,
`a_lay_whose_file_is_bound_over_its_replaced_name_is_refused_at_its_look`
and `a_removal_unlinks_no_entry_under_a_mount_from_another_mount_namespace`,
joined it on 2026-12-30 with no entry of the record. This change's step
is the one from fifty-four to fifty-six. The step from fifty-two to
fifty-four is not this change's.

The date is that of the change's first commit that put a case of the
covering rule into the list. The count is the list's at the change's
merge of the main branch on 2026-12-31, and the other sentences of the
entry it replaces stand.
