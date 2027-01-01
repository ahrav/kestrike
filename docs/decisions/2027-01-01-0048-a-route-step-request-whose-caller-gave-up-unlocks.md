# 2027-01-01. A request for the route-step lock whose caller gave up unlocks the lock it later takes

A request that waits for the route-step lock runs on a thread of its own
(`waited` of `crates/kestrike/src/bind/lock.rs`). Where the caller's
bound runs out, the caller answers `TimedOut` and leaves the thread in
its request. When the lock comes to that thread later, the lock is now
given back by an unlock, ahead of the close of the file. The thread's
answer is a grant (`Granted`) that unlocks as it drops. A grant that
nobody takes drops at the thread's failed send, or with the channel in
which the answer stood unread, which can be behind the thread's end. A
caller that receives the grant inside its bound takes the locked file
out of it. An unlock that fails leaves the release to the last close of
the open file.

The invariant: the route-step lock is held by a request whose caller
still waits for it, and a request whose caller gave up holds it no
longer than its own drop.

Reason: the lock belongs to the open file and not to one descriptor. A
close of the thread's descriptor ends the lock only where no other
descriptor of that open file stands. A child forked from the process
while the request waited holds one until its exec or its exit. The lock
then stood with that child and under no guard, and a later request for
it, of this process or of another, waited for that child's close of the
file and could time out while the child kept it. A bind's hold already
unlocks for the same cause (`RouteStepHold`).

What a caller sees: a bind or a release whose wait ran out answers as
before, `TimedOut` under its `network` step. A request that takes its
answer inside the bound gets the lock as before. What changes stands
behind a wait that ran out: a later request for the lock no longer waits
for a process that inherited the open file of the earlier one.

What stays as it is: a guard that a replay took ends by its close and
never unlocks, since the `ip` that writes its routes holds the lock
through a descriptor of the same open file until its exit
(`RouteStepLock`). A free lock is taken on the calling thread, with no
grant. The bound of 180 seconds, the `TimedOut` answer and the thread
parked in its request stand as they were.

Where the fault could arise: no place of `kestrike-bind`, and none of
what embeds the binder in this tree, forks inside that wait with no exec
behind it. The binder starts its programs through
`std::process::Command`, whose child closes the file at its exec, and no
thread of the binder starts a program while a request waits. `Binder`
is a public type, so a program outside this tree that embeds it can fork
there.

The case
`a_request_that_outlasted_its_wait_leaves_the_route_step_lock_to_no_copy_of_its_open_file`
of `crates/kestrike/src/bind/route_step_lock_tests.rs` holds the rule
with a forked copy of its own process: on a request thread that only
closes its file, the second request of the case answers `TimedOut`.
