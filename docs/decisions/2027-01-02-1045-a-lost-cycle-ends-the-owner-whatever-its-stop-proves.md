# 2027-01-02. A lost store cycle ends the owner for its supervisor, whatever the stop of its devices proves

A `run` of `kestrike-owner` whose store cycle ended, or holds no proof that it
did not, ends with status 9 also where the stop of a device is not proven. It
ended with status 13 there, or kept its process with no status. Behind either
the supervisor started the next child, whose proofs of a quiet device lift the
mark of the boot and say nothing of the store.

- **The process reads its cycle at the end itself.** `cycle_lost` of
  `crates/kestrike-aws/src/bin/kestrike-owner/run/hold.rs` reads the store
  client's whole tally and the panics that the process kept. The client and
  each reader share one tally (`SharedTally` of
  `crates/kestrike/src/storage/store/client.rs`), so the watchdog's thread reads
  it too, and a request that no serving turn read counts.
- **A process that keeps its custody states the status.** Its custody line
  opens with `custody status=9` and goes to standard output ahead of the line
  on standard error. The supervisor takes that status as the child's own,
  whatever then ends the process.
- **The supervisor's record carries it on.** A supervisor that starts over a
  record whose last child stated such a status starts no child and ends with
  that status. A `reset` empties the record, and the start behind it goes on.

Reason: nobody knows which change the store took behind a lost answer. A next
owner could serve an object that an acknowledged invalidation had excluded.

The mark of the boot stays where a stop is not proven. A run that lost no cycle
ends with status 13 or keeps its process, and the next child follows, as before.

The word `status=` stands behind the tag `custody ` that a reader of the record
knows. A build that does not know the word reads the line as every custody line
and starts the next child.

Not covered:

- A process that a signal ends between the loss and its own end states nothing.
- The record is written with no sync, so a crash of the host can take the line.
- A supervisor that is started again behind a child that ended by itself with
  status 9 starts a child. That start is the operator's, behind the `reset`.
- A process of several owners keeps its own rule (`run/ranges.rs`).

Rejected: the end that a serving turn read, as the one source at the stop. A
request of the role read, of the bring-up or of its fallback is read by no
serving turn, and the stop runs ahead of the run's last reading of the tally.
