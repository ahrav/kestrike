# 2026-12-30. `init` signs the incarnation that its owner lines give the host

`kestrike-owner init` signs, as the assignment's incarnation, one above the
count of `host.<n>` lines of its configuration whose number is below the host's
own (`Config::hosts_below` in `crates/kestrike/src/host/config.rs`,
`crates/kestrike/src/host/provision.rs`), and `reset --config FILE fresh` is
refused at status 2 on a host with a lower-numbered owner host.

Reason: it stands in for a control plane's numbering on a lab of fixed hosts
and keeps the library's rule on a standby's attachment key: the seed records
the owner's attach as entry 0, so the standby's attach is entry 1 and its key
asks for incarnation 2. A cycle's seeded owner is the lowest-numbered owner
host.

An `init` that finds a kept assignment under another incarnation is refused
(`KeptAssignment(Key)`) until that file is removed. On the lowest-numbered
owner host the seed ends at status 1, with nothing removed by the reset and no
record written, over an assignment that stands and signs another incarnation
than 1 or does not verify, which a start behind the seed would refuse. A third
owner host would sign 3, and no case runs one.

This narrows one decision and replaces none.
[The decision of 2026-12-31 on the seed](2026-12-31-0613-reset-fresh-seeds-the-table.md)
says that `reset --config FILE fresh` creates "the record of shard 1 at
generation 1 with the configuration's own host as the owner". The word does so
on the configuration's lowest-numbered owner host alone, and there only over
no assignment or one that verifies and signs incarnation 1. That decision's
other refusals stand.
