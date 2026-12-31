# 2026-12-31. An owner lock ends by an unlock at the last drop of the lock and its shares, in the process that asked for it

`OwnerLock` of `crates/kestrike/src/bind/lock.rs` and each
`OwnerLockShare` hold the locked file through one hold, `FileHold`,
behind an `Arc`, as they hold the directory's byte through
`DirectoryHold`. Each hold's drop runs when the last of them drops. In
the process that asked for the lock it unlocks ahead of the close; in
any other process it closes its descriptor and unlocks nothing. The
drop discards an unlock's error. `OwnerLock::share` clones no
descriptor and returns the share itself. The lock's text states the
rule as LOCK-END.

This replaces, in the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "Behind the lock of its
`bind.lock` file", the words "a forked copy keeps the `flock` of the
lock file in both cases". Behind a last drop whose unlocks succeed, a
forked copy keeps neither the file's lock nor the directory's. Behind a
holder that ends with no drop a copy keeps both until it closes its
descriptors, as that entry says. The case that stated the earlier end
by its name,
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

Both holds keep the process that asked for the lock, for the other
direction. A forked copy of the process that goes on and drops its own
image of a guard would otherwise free the file's lock or the directory's
byte while the parent's guard lives, and a second owner could take the
directory. `DirectoryHold` unlocked in whatever process dropped it; it
now follows the rule of `FileHold`, so LOCK-END holds for the whole
lock. `RouteStepHold`, a bind's hold of the route step's lock, keeps no
such process and is left as it is.

The process is known by two values: its process ID and the inode of its
PID namespace's file, `/proc/self/ns/pid`, the file that
`Host::in_initial_pid_namespace` of `crates/kestrike/src/bind/host.rs`
reads under its host's `proc` root. A process ID is one process's
within its PID namespace alone: a copy forked as the first process of a
nested namespace reads process ID 1, as a taker that is the first
process of its container does. The acquisition reads both values ahead
of its first lock request and builds the file's hold as soon as it has
the file's lock. A copy forked inside the acquisition, which goes on
with it, then holds for its parent and unlocks nothing, and a refused
acquisition gives the lock back through the hold's drop, under the same
rule. A private page that the kernel wipes at a fork would need no
`/proc`; it was not taken, since it brings a mapping and unsafe code to
each acquisition.

Limits, which LOCK-END states:

- Where the process cannot be read at the take or at the drop, as under
  a root with no `/proc`, and where an unlock fails, the drop unlocks
  nothing and the lock ends when the last descriptor of its open file
  closes, a copy's in a child among them.
- The image of a guard or share in a forked copy holds no lock: the
  asking process's last drop ends the lock under it. No method of the
  guard checks which process calls it, so a forked copy that is to read
  or write under the lock takes a guard of its own first. A check in the
  provision's one comparison would promise nothing for the guard's other
  users, and no program of the repository forks without an exec while a
  guard is open.
- A guard or share that is never dropped keeps the lock until its
  process ends, and a copy in a child then keeps it until that child's
  exec or exit. Among the places that keep one so are `settled` of the
  owner binary behind a held release and behind a device it left,
  `guarded` of the hosted client, which keeps a share, `polling` of the
  hosted start behind a release that did not run to its end or that
  ended with its network function in reach, and `yielded` of the
  measurement commands behind a driver's stop that is unproven. A
  process that a signal ends with a guard open unlocks nothing either.

The cases, of `crates/kestrike/src/bind/`: a duplicate of the lock
file's descriptor refuses no acquisition behind the owner lock's drop
(`lock_name_tests.rs`). In `lock_state_path_tests.rs`: a forked copy
keeps no lock behind the last drop of its parent's lock and shares, and
each share keeps the file's lock until then, whichever of them drops
first; a forked copy that drops its image of the guard leaves both
locks to its parent; a copy forked inside an acquisition leaves the lock
to its parent behind the drop of its own guard; and a forked copy that
reads its parent's process ID in a nested PID namespace leaves both
locks to its parent, which is not run on a host that refuses the
namespaces.
