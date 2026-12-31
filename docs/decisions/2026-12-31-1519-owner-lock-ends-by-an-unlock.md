# 2026-12-31. An owner lock's lock of `bind.lock` ends by an unlock at the last drop of the lock and its shares, in the process that took it

`OwnerLock` of `crates/kestrike/src/bind/lock.rs` and each
`OwnerLockShare` hold the locked file through one hold, `FileHold`,
behind an `Arc`. The hold's drop runs when the last of them drops. In
the process that took the lock it unlocks the file ahead of the close;
in any other process it closes the file and unlocks nothing.
`OwnerLock::share` clones no descriptor and returns the share itself.
The lock's text states the rule as LOCK-END.

This replaces, in the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "Behind the lock of its
`bind.lock` file", the words "a forked copy keeps the `flock` of the
lock file in both cases". Behind the last drop a forked copy keeps
neither the file's lock nor the directory's. Behind a holder that ends
with no drop a copy keeps both until it closes its descriptors, as that
entry says. The case that stated the earlier end by its name,
`a_forked_copy_keeps_the_lock_file_s_lock_and_no_lock_of_the_directory_behind_its_parent_s_drops`
of `crates/kestrike/src/bind/lock_state_path_tests.rs`, is now
`a_forked_copy_keeps_no_lock_of_the_lock_file_or_of_the_directory_behind_its_parent_s_last_drop`.

Reason: a child forked while a guard or a share is open holds a copy of
the lock's open file until its exec or its exit, and the file's lock
with it. Behind the guard's drop the directory then read as held with
no owner alive. No program this repository builds leaves such a copy
behind a guard: each of them forks through `Command::spawn` on the
thread that holds the guard, which returns behind the child's exec, or
forks with no guard open, or forks nothing. A program that embeds the
library can. The C header lets its process fork where a start was
refused ahead of any native step, and a start that is refused as
`Config`, naming `mappings`, has taken the lock of the mappings'
directory and gives it back. A thread of that program that forks during
such a start copies the guard's file. The corrected start, which the
start's text allows in the same process, is then refused at its one try
of the lock, and so is a bind, a release or a check of that directory in
another process, until the child's exec or exit. This was found by
reading; no run shows it in an embedding program.

The earlier end had one reason, which stands: a share keeps the lock
behind its owner lock's drop. An unlock through any descriptor frees the
lock in every copy of the open file, so an unlock at each holder's drop
would take the lock from a share. The one hold keeps the share's lock,
as `DirectoryHold` keeps the directory's byte for it.

The hold keeps the process of its take for the other direction. A forked
copy of the process that goes on and drops its own image of a guard
would otherwise free the lock while the parent's guard lives, and a
second owner could take the directory. `DirectoryHold` and
`RouteStepHold` keep no such process and are left as they are.

What stays: a guard or share that is never dropped keeps the lock until
its process ends, and a copy in a child then keeps it until that child's
exec or exit. Three places keep one so: `settled` of the owner binary
behind a held release and behind a device it left, `guarded` of the
hosted client, which keeps a share, and `polling` of the hosted start
behind a release that did not run to its end or that ended with its
network function in reach. A process that a signal ends with a guard
open unlocks nothing either.

The cases, of `crates/kestrike/src/bind/`: a duplicate of the lock
file's descriptor refuses no acquisition behind the owner lock's drop
(`lock_name_tests.rs`); a forked copy keeps no lock behind the last drop
of its parent's lock and share, and the share keeps the file's lock
until then; and a forked copy that drops its image of the guard leaves
the lock to its parent (`lock_state_path_tests.rs`).
