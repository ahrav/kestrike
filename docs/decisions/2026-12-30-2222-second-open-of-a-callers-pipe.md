# 2026-12-30. Write a caller's pipe through a second open

The suite command, the pre-push tool, the plant runner and `model-links`
write a caller's pipe through a second open of it that does not block,
so no such write waits for room behind the `poll` that reported it
(`second_open` of `crates/kestrike-tools/src/tla_check/second_open.rs`,
over the crate's `open_pipe` of `tla_check/command.rs`). This replaces
one sentence of the entry of 2026-12-17 on the suite command in
[Decisions](../DECISIONS.md), the one that opens "The write that follows
can wait all the same". Decided in the owner's place.

Reason: each of the four waited in `poll` with a look at its stop record
and then wrote on the caller's descriptor, which blocks. Where another
writer of the pipe took the room between the two, the tool slept in
`write` until the pipe's reader took data, and a stop signal that
arrived then was read behind that write. Beside such a writer the suite
command had not ended 120 seconds behind a SIGTERM. The second open has
a file description of its own, so its `O_NONBLOCK` is its own; the flag
set on the caller's descriptor would reach every process that holds it.

A full pipe answers the write with `EAGAIN`. A tool whose text has to go
out then pauses, looks at its stop record and polls again. The one line
by which the suite command ends, or by which it names a signal that the
kernel refused, is worth no wait: what is left of it is dropped. The
suite command opens each of its two streams once, at the stream's first
write, and keeps the open for its life.

One other form stays beside it. Where no second open is made, each tool
writes on the caller's descriptor behind the `poll`, as before: for a
stream that is no pipe, for a descriptor with no entry under `/proc`,
and on a refused open, as of a pipe that another user made. Reason: a
tool that refused such a stream would end where it runs today. The limit
to a pipe is the choice of `open_pipe`, which opens a FIFO alone: a
terminal could be opened a second time as well, and no case of the tools
asks for it. A terminal or a pipe of another user can therefore still
hold a write, and with it a stop.

Left as they are:

- The TLC runner and `chaos-receipt-replay`, which held a second open
  before. Each keeps its own rule for a refused one.
- The replay's file and the doc comment of `writable` in
  `crates/kestrike-tools/src/stream.rs`, which does not say that a write
  behind it can wait. Both are frozen paths of the chaos contract, and a
  change of either takes the road that the entry of 2026-12-10 under
  [Guidance](../DECISIONS.md#guidance) states.
- The pre-push tool's copy of a row's output (`written` of
  `pre_push_checks/piped.rs`). It writes on the descriptor it was given,
  in a thread for which the tool waits one second behind a stop signal,
  so it holds no stop.
- The one closing line of `probe-fence`, which can hold a stop while
  another writer keeps its pipe full.
