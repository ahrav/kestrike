# 2026-12-31. The owner program sends an accepted open's registrant line behind the open's line, by a channel of its own

Where the tenure's sequence ran over a fencer, an accepted open carries
the registrant's three digests in its opening (the third field of
`Opening::Warm`, `Cold` and `Fresh` in
`crates/kestrike/src/host/incarnation.rs`). The writer of the opens is
offered the open's line and nothing else. For such an open the owner
program prints one more line, under a tag of its own (`REGISTRANT` and
`RegistrantLine` in `crates/kestrike/src/failover/evidence.rs`):

```text
registrant volume=<id> incarnation=<n> local=<d> own=<d> holder=<d>
```

Each `<d>` is the SHA-256 digest of a registrant pair, or `none`: the
local record's pair, the host's own pair as the last Report of the open's
sequence listed it, and the pair that Report named as the holder. The
owner's supervisor reads the child's standard output by tag and keeps
the newest such line in `<state directory>/registrant`.

The program sends the line from its report of the open, which the driver
calls behind its offer of the open's line (`offer_registrant` in
`crates/kestrike/src/host/range_serves.rs`; one owner and several owners
call it). The line goes to a third handoff of the run, with its own
queue, its own thread and its own duplicate of standard output
(REGISTRANT-BEHIND in
`crates/kestrike-aws/src/bin/kestrike-owner/run/lines.rs`). That thread
writes a line only once the opens' handoff holds nothing unwritten,
within two seconds, and only to a pipe, which takes a line of 4,096
bytes or fewer whole or not at all; the longest registrant line is 285
bytes with its line feed. Where standard output is a file, a terminal
or closed, and behind the two seconds, the line is turned down with
nothing written. The line is sent by best effort: one that was not
written whole is named on standard error at the run's end and changes
no status, and the run's end waits no longer for it, since the third
handoff ends within what the opens' handoff left of its bound.

Reason: a record of two owner hosts needs each owner's registrant beside
the store both read, without a host identifier or a key in a record. The
line's own tag keeps every count of opens by the open line's tag. Its
own channel keeps the stream of opens as it is without the line: an open
that its writer takes is taken whole, and a reader by tag finds it. A
registrant line on the writer of the opens, ahead of the open's line,
can leave a part that the open's text joins, and can take the one free
place of a queue that then turns the open down.

Limits.

- The line can be lost: at a full queue, behind the bound, where
  standard output is no pipe, and at a write that the pipe refuses. The
  registrant file then holds the line of an earlier open. An open's
  line can be lost as well, as it always could, beside a registrant
  line that was written. So a reader holds the open file and the
  registrant file to one `incarnation=`, and a pair whose numbers
  differ is no statement on that open.
- Both lines go through one pipe to one supervisor. A supervisor that
  has read nothing until 64 KiB stand unread finds about 300 bytes of
  them taken by a registrant line, and while the third thread's write
  waits in a full pipe, an open's line waits for that many bytes more
  than it would without it. Each write is whole or nothing, so the
  open's line comes whole behind the reader's next read, and the opens
  wait in their own queue.
- The report that offers the line runs inside an unwind boundary
  (`best_effort`), so a panic in it ends there and the accepted tenure
  goes on. The process's panic hook runs ahead of that boundary, as
  for every panic: it counts the panic and keeps its text, so the
  run's end names it and reads its cycle as unproven.
- Memory for the line's text is asked of the allocator, whose failure
  aborts the process, as it does at the open line's own text.

The change that carries this decision brings two files under the frozen
paths of the ledger `verification/invariants`: `scripts/rust-lane.sh`,
which gains the name of a lab case, and
`crates/kestrike/src/host/serve_record_tests.rs`. So the ledger's 42
rows read `open` again with this change, as [the decision that opens
them](2027-01-02-1009-invariants-open-again.md) states for the first of
the two files.

This replaces no decision.
