# 2027-01-01. The clock of the owners' test stage is the loop's time and stands from an owner's leave to the loop's join

`Stage` of `crates/kestrike/src/host/owners_tests.rs` makes the clock that `host::owners::run` reads in
its cases and in those of `net/owners_ports_tests.rs` and `net/owners_loop_tests.rs`. `Stage::park`
steps it once every owner that runs has read it, and holds it from an owner's `leave_to_join` to the
loop's join of that owner's thread. Reason: to the loop a thread that has yet to return is an owner
that runs, and a clock that stepped beside such a thread let the host's scheduler decide a case's verdict.

The witness of the join is the lifetime of the sender of `Start::proof`. The loop drops that sender
where it joins the thread, and the stage reads a disconnected channel behind every proof that stands
queued, so the loop gets no seam for its cases.

Two bounds by the wall clock make a stage that stands still fail. `park` fails 60 s behind an owner's
leave with no join, which a loop that never joins a thread reaches. It fails where an owner that runs
has not read the clock for 120 s, which an owner that was lent and got no body reaches.

One body leaves with no hold, `refused`: it publishes no served status, and the loop's rule on silence
reads served owners alone. The body that unwinds past its frame has published one and leaves with the hold.
