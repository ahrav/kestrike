# 2027-01-01. An owner's file with a `report_deadline_us` or a `preempt_deadline_us` below 100,000 is refused

The loader in `crates/kestrike/src/host/config.rs` refuses either key from 1
to 99,999 microseconds by its key, its value and the floor, as it refuses a
`report_period_us` below its own floor, where no earlier rule refuses the
file. Before this, zero was the one value that it refused as too small, and
the same rule still refuses it, with words that name neither the value nor
the floor.

Reason: a standby sends its first device command in its takeover, behind the
store write that gives it the shard. Where a Report, a Register or a
Preempt-and-Abort is still open at the first look behind the time of its key,
the takeover refuses, and each rerun gives its commands the same time. A mistyped
value, such as milliseconds in the place of microseconds, could so leave the
shard with no serving owner, and where the standby's plan passed nothing
showed the value ahead of the failover.

The floor is the one that the entry of 2026-12-12 sets for both timeouts of
the gated owner. It is a choice and no measured time of a volume: a command
that takes longer than a value above the floor can still fail the step.

A file that loaded before with a lower value of either key is refused at the
owner's next start. Both keys stay required and have no default. This adds no
ceiling: the rule that holds `window_us` above the other times still bounds
`report_deadline_us` from above, and nothing bounds `preempt_deadline_us`. The
zone's file repeats the Report deadline under `owner`, and this change gives
that copy no floor.
