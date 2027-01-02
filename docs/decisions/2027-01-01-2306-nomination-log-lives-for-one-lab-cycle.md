# 2027-01-01. A lab nomination's watermark log lives for one lab cycle, and a reset removes it

The watermark log of a lab nomination, the file `nominate-watermark` of the
standby's state directory, lives for one lab cycle. A cycle's first nomination
lays the log empty, and each later nomination of that cycle opens the log that
stands (`session` in `crates/kestrike/src/host/nominate.rs`, through
`FileLog::seed`). The cycle's `reset` removes the log's entries with the
volume's local records (`local_record` in `crates/kestrike/src/soak/store.rs`):
the log, its staging entry and the entry a converting record displaces it to,
in any ASCII case.

Reason: a nomination that recorded its log empty at each start took a store
that read older than an earlier nomination of the same cycle had read it, with
no word, where the store client's rule is that a log is laid ahead of the
first open alone. A log that is kept needs an end, and the cycle's boundary is
the reset: a cycle begins with every process stopped, the volume wiped and a
`reset`, so the reset is the one act that takes the log away. A kept log that
no reset removed would turn down every nomination behind a first cycle, whose
table starts again at its first versions.

What a lab build does otherwise than before. A `reset` removes a nomination's
watermark log with the volume's local records, where it left that log as it
stood. A second `nominate` of one cycle opens the log that the first left and
reads against it, so its client refuses a record that reads older than the
first read it, where each `nominate` started from an empty log of its own.

Two limits stand. A log that another hand removed inside a cycle is not told
from a cycle's first nomination. And a reset that was cut behind the log's
removal is not told from one that ran to its end; a reset that was cut ahead
of that removal leaves the log, so a nomination over a store that starts again
is turned down as older until a reset has run to its end. One nomination runs
at a time over a state directory, as its caller owes.

This changes one sentence of the record of 2026-12-30,
[a lab command nominates the standby of a lab pair and writes the takeover fence](2026-12-30-0146-lab-command-nominates-a-standby.md),
and replaces nothing else of it. That record says that the command "ends by
name, with its own watermark log recorded". The sentence holds for a cycle's
first nomination, which lays the log; a later nomination of the cycle ends by
name over the log that stands. The texts that said that a nomination records
its log empty at each start, or that a `reset` leaves the log, say what the
code does: the doc of the admission's `entry`
(`crates/kestrike/src/host/provision.rs`), the lab door's text
(`crates/kestrike/src/host/lab.rs`), the usage of the word `nominate`
(`crates/kestrike-aws/src/bin/kestrike-owner/nominate.rs`) and
`docs/runbooks/failover/RB-activation.md`.
