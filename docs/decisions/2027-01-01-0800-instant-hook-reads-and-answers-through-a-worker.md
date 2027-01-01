# The hook of the instant reads the state directory and publishes its answers through a worker of the tenure

2027-01-01 08:00 UTC. Test code alone.

**The fault.** The gated owner serves on one thread, and its serving turn
calls the hook of the instant (`turned` of `gated/instants.rs`). With a watch
installed the hook read the state directory for an ask at most every 10 ms,
and for an ask it wrote and synced the owner's record, on that thread and
inside the turn. While such a read or sync lasts the owner picks no
completion and submits no Report: the period bounds how often a look starts
and not how long it holds the thread. A stall of the state directory could so
end a tenure or cost it a serving window, with no fault of the device.

**The worker.** A tenure whose thread has a watch starts one thread,
`instant-record-worker`, in the scope of `gated/owner.rs` that joins the
thread of the status record, and the worker writes through the tenure's
publisher as that thread does. The watch and the worker exchange pieces
through `Exchange` of `gated/takeover/worker.rs`, which takes two type
parameters for that and stays in its file: one piece is out at a time, and
the owner's side never waits. The owner's thread hands over a look, and on
the turn that takes what the look found it makes the record of that turn and
hands over its line; the worker publishes the line unchanged. An ask is
answered once: the count of answered asks rises as the piece goes out. An
order of the pass has its effect on the first turn that takes the receipt,
the worker's word on the published answer: the next turn at the earliest,
and no count of turns bounds it. A turn that saw the tenure ending or stopped
gives an order no effect. With no watch installed no worker starts, and the
hook stays one read of a thread-local.

**The hold of a write stays on the owner's thread.** The owner parks behind
its attempt to publish the record of its turn, and no serving turn follows a
record of a hold that a reader can see. A worker's publication would let the
owner serve on beside a record that says it holds. So this one publication
stays inside the turn of the hold, and it is the only file work of the watch
on the owner's thread; no turn follows it.

**One writer of the name at a time.** `cell-instant.<ordinal>` carries an
answer and the record of a hold through one staging name. A write's hold
takes no turn on which the worker owes the word on a record, an answer or the
record of the pass's hold: it waits for the next turn that qualifies, as it
does where the capture mutex is held. A look that is out holds no hold back,
since it writes nothing. So nothing waits on the owner's thread, and a
publication of the worker that failed is known ahead of the hold's own.

**The hold at an instant of the pass goes to the worker.** It parks nobody,
so the reason above does not hold for it. Its read of the standing ask and
its record go out in one piece, the ask first, and the pass takes the word on
it on the turn that takes the worker's answer. While the piece is out it goes
out no second time.

**A failure ends publications for the tenure,** whichever side meets it
first: the worker writes nothing behind a publication that failed, and the
watch hands over no further piece once it has the word, or once its own
hold's publication failed. A worker that ended ahead of an answer it owed
counts as a publication that failed.

**The end of a tenure waits for one piece at the most, and for no clock.** A
thread that stands in a stalled write cannot be ended, and one that was left
behind could write into the directory after the owner's lock is given up. The
tenure's scope closes the watch's exchange where it drops the status
thread's sender, on return and on unwind, and joins the worker; the watch
itself outlives the scope, so an exchange left open would hold every end. The
volume is released inside the scope ahead of that, by the incarnation's
release. An ask that the end overtook has no answer, or the answer that the
worker held, which states a turn ahead of the end.

**Limits.** An answer states the turn that sampled it, not the turn of its
write: the worker may write it while that turn still runs, or any number of
turns behind it, and the turn that takes the worker's word on it can come
later still. A record of an ask states the owner at the turn that sampled it.
A fill that the owner acknowledges behind that turn and ahead of the signal is
no owed fill of the record: on `main` from the record on, and here from the
sample on. A look that a
stalled directory holds delays every later ask of the tenure, and a stalled
write of an answer delays a write's hold until the write returns: the hold
then comes at a later write, or not at all where none follows. The worker
reads the asks in the directory that the tenure holds, which is the one that
the publisher writes in.
