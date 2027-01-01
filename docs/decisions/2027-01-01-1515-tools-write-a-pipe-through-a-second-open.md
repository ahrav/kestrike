# 2027-01-01. The suite command and four tools beside it write their caller's pipe through a second open of it

The tool `suite-with-selection` writes a pipe that its caller gave it through a
second open of that pipe, which holds `O_NONBLOCK`. So do the lines of
`pre-push-checks`, the progress lines of `plant-runner`, and the lines of
`model-links` and of `probe-fence`. The caller's descriptor keeps its mode.

This adds to the entry of 2026-12-17 in [Decisions](../DECISIONS.md) that opens
"The tool `suite-with-selection` runs the workspace suite as streams side by
side", and replaces two sentences of its item on what standard output holds:
the one that opens "The write that follows can wait all the same" and the one
on what the tool does while that write waits.

Reason: each of the tools looked for room with `poll` and then wrote the
caller's descriptor, which blocks. Where another process filled the pipe
between the two, the tool slept inside the write until the pipe's reader took
data, and a stop signal that arrived then was read when the write returned. A
second open has flags of its own, so a full pipe answers the write at once and
the tool waits in `poll`, between whose turns it reads its stop record.

- One function makes the second open, `open_pipe` of
  `crates/kestrike-tools/src/tla_check/command.rs`, which the TLC runner used
  already. The suite command opens each of its two streams once and keeps the
  file; the four others open the pipe for each line they write.
- A write is no longer than `PIPE_BUF`, so a pipe takes it whole or none of it,
  and the tool writes the same bytes again behind the next `poll`.
- Where no second open is made, each tool writes the caller's descriptor as
  before, behind the look for room: a stream that is no pipe, a pipe with no
  reader, and a host that refuses the open or has no `/proc`. This second way
  stays because those streams have no second open to write. There another writer
  can still hold a write.

Two places keep the write behind the look for room and stand under
`frozen_paths` of `chaos/project.yaml`: the way that
`crates/kestrike-tools/src/tools/chaos_receipt_replay.rs` takes where it makes
no second open, and the text of `stream::writable` in
`crates/kestrike-tools/src/stream.rs`, which names the limit for the pre-push
tool and the plant runner. Their route is the one that the entry of 2026-12-10
under "Guidance" states for a frozen path. The pre-push tool also forwards a
check's output to its standard output with such a write; it does so on a thread
of its own, which the tool waits for one second at most, so a stop is not held
back there.

The cases hold the wait to a poll of the second open, by the kernel's record of
the tool's system call. The suite command's case puts a second writer on the
tool's output pipe, finds the tool asleep there and sends it SIGTERM.
