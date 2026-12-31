# 2026-12-31. Judge a cycle that was killed at a held capture pass

Behind a kill at one of the five instants of a capture pass, `check` of
`gated::crash` applies three rules to the interrupted start that the
judged start stands behind (`gated/pass_rules.rs`):

- Where the owner's record does not show the pass at the armed instant,
  the cycle is no result: no `RESULT` line and exit 1.
- Where the judged start did not open warm, or `cell-loaded.<ordinal>`
  names another checkpoint than the record names for the instant, the
  cycle fails with `check:checkpoint`. That checkpoint is the new one at
  `publish-committed` and the one ahead of the pass at the other four.
- Where the record states an invalidation as taken with its removal
  persisted, no ledger row acknowledges it, and its key answers a hit,
  the cycle fails with `check:persisted-removal-served`. No other hit is
  forbidden: with the removal not stated as persisted, a miss and the
  exact bytes both pass, and the report states which.

The key of such an invalidation is read from the record and left out of
the rule on a filled key that misses. `check:1` and `check:2` stand
ahead of the three rules. The record's member `removal` names the key
and not the wire's flight, which ends while a held lane still owes the
acknowledgment.

Three commands make such a cycle (`gated/pass_commands.rs`). `capture`
orders the pass and relays its hold, `mutate` lands a fill, an
invalidation and a refill at the hold, and `settle` leaves the hold or
releases it. An order names the launch of the start that it is for, by
the identifier in that start's open record, and an owner of another
launch answers the ask and orders nothing. A wipe that was cut can leave
an ask at the name of a start whose ordinal a later launch takes, and
the run, the cycle and the ordinal tell the two apart in no record.

Reason: a pass must leave one membership at each of its steps, and a
kill at a step shows that only where the record proves the step, the
recovery proves its checkpoint and the removal's place in the journal
decides what a recovery owes. This replaces the reading by which `check`
gave no result behind an interruption at any of the five instants. A
cycle that a second interruption follows is still no result.

Limits: a cycle is a sample of the test build's composition over a store
that is a directory of files, of the class simulation result, under the
assumption that a deployed composition equals the one its evidence ran.
One mutation of each kind lands in a cycle, and none produces a timeout
of a production store. A cycle of the form `published` ends its first
tenure by a clean stop: a kill behind the release is at no instant, and
`check` gives no result for it.
