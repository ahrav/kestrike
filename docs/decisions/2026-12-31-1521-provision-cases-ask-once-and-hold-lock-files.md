# 2026-12-31. The provision's cases of two owners ask a provision once behind a wait for each owner's lock, and their listing holds each lock file to the file that stood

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
provision is to find free needs no reading of its answer.

`Rig::all` holds the entry under the lock's name in each directory by
its device and inode, its type and mode and its bytes, read with no link
followed, and keeps a pin of it while the listing lives, so no file made
behind the listing takes those numbers. It left every lock file out,
since the first lock of a directory makes its own, so a step that
removed or replaced a lock file that stood still matched the listing it
was compared with. A comparison across a step that takes a directory's
first lock leaves out, through `Stood::since`, the lock file of a
directory that the step is to lock and in which none stood ahead of it,
and no other; the files directory, which no step locks, is never among
them.

Reason: both helpers stand under comparisons that say a provision or a
reset answered as expected and changed nothing, and each let a wrong
provision or reset pass. A planted provision that refuses once with a
held lock of the wrong owner fails the cases that ask through
`Rig::each`, and a planted reset that makes a lock file again fails the
comparisons of `Rig::all`; with the earlier helpers both passed. The
case
`the_listing_of_a_root_of_two_owners_holds_each_lock_file_and_allows_the_one_a_first_lock_makes`
holds the listing's rule.

The case of the reset of two owners keeps its own waits and asks.
