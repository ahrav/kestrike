# 2026-12-31. The provision's cases of two owners ask a provision once behind a wait for each owner's lock, and their listing holds each entry to the file that stood

Two helpers of `Rig` in `crates/kestrike/src/host/provision_tests.rs`
change.

`Rig::each` asks the provision once. Ahead of the ask it waits, through
`Rig::unheld`, until each owner's lock reads as free: it asks for the
lock on an open file of its own, for at most the ten seconds of
`once_free`, and ends its take by an unlock. It asked the provision
again while the answer held the words of a held lock, whichever owner
the answer named. A provision that refused once with a held lock of the
wrong owner, or with no lock held, and answered as expected at the next
ask passed every case that asked through it. Of the two forms that were
open, a predicate that tells a transient answer from a wrong one was not
taken: the cases' answers differ, and a wait for the locks that a
provision is to find free needs no reading of its answer. The wait hides
a provision whose earlier run left an owner's lock held for less than
those ten seconds: the ask that such a lock would refuse is made only
once the lock reads as free.

`Rig::all` holds every entry of each directory, the entry under the
lock's name among them, by its device and inode, its type and mode and
its bytes, read with no link followed, and lists what stands below a
directory the same way. It keeps a pin of each entry while the listing
lives, so no file made behind the listing takes those numbers. It left
every lock file out, since the first lock of a directory makes its own,
so a step that removed or replaced a lock file that stood still matched
the listing it was compared with; and it held every other entry by its
name, mode and bytes alone, and a directory by its name, so a step that
replaced a file by the same bytes or changed an entry of the store
directory matched as well. A comparison across a step that takes a
directory's first lock leaves out, through `Stood::since`, what a first
lock makes, an empty regular file of mode 0600 under the lock's name, in
a directory that the step is to lock and in which no entry stood under
that name, and no other entry; the files directory, which no step locks,
is never among them.

Reason: both helpers stand under comparisons that say a provision or a
reset answered as expected and changed nothing, and each let a wrong
provision or reset pass. A planted provision that refuses once with a
held lock of the wrong owner fails the cases that ask through
`Rig::each`, and a planted reset that makes a lock file again fails the
comparisons of `Rig::all`; with the earlier helpers both passed. The
cases
`the_listing_of_a_root_of_two_owners_holds_each_lock_file_and_allows_the_one_a_first_lock_makes`,
`the_listing_of_a_root_of_two_owners_holds_each_entry_to_its_file_and_lists_what_stands_below_a_directory`
and
`the_listing_of_a_root_of_two_owners_allows_under_the_lock_s_name_a_first_lock_s_empty_file_alone`
hold the listing's rule.

The case of the reset of two owners keeps its own waits and asks.
