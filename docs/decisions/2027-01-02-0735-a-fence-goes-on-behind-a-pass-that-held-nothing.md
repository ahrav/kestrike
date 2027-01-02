# 2027-01-02. A coverage fence goes on behind a pass that held nothing, and a damaged page answers for its form in either page format

Two things change in the coverage fence, `Fencing::fenced` and
`Fencing::checked` of `crates/kestrike/src/storage/cache/coverage.rs`.

**The clock.** A pass that held no page is followed by the next whatever
the clock reads, inside the fence's count of store calls, over every
shard. The fence had tested `FENCE_LIMIT_US` behind such a pass where the
pass read every unfenced page of a shard that holds a page stored in page
format 1, and ended refused where the limit had passed. That test is gone.
Reason: the record
`a-page-job-and-a-fence-reach-the-store-sixteen-requests-a-call` of
`verification/obligations.json` says that such a pass "is followed by the
next within the budget whatever the clock reads", and it said so while
every stored page stood in the form that is now page format 1. The test
made that sentence smaller for the shards it was written for. A start
still ends: a pass that held no page fenced a page or was charged to the
fence's store calls, so the shard's pages and that count bound the passes
that follow one another with no wait, and a pass that held a page is
followed only inside `FENCE_SPAN_US` and `FENCE_LIMIT_US`.

**The damaged page.** A page that reads saturated and holds entries
answers `Withdraw::Malformed` whatever page format it is stored in. The
check of a read page asks in this order: a fence above the tenure's
session, the damaged page, the table of the page formats
(`keeps_meaning`), and the rest of the page's form. Reason: no coverage
write produces such a page, so it is damaged in either format, and its
remedy is the rewrite of the page. `Withdraw::Placement` names a page
whose remedy is a new shard and rewrites no page.

What this replaces in
[A key's coverage page is a fixed hash of the whole key](2026-12-31-1201-coverage-page-of-a-key.md).
That entry says of a page of format 1 that is neither the page of a shard
of one page nor empty and unsaturated: "Any other page of format 1 refuses
the shard at open, `Withdraw::Placement`." One such page now refuses the
shard as `Withdraw::Malformed`: the page that reads saturated beside
entries, in a shard of more than one page. Everything else of that entry
stands: the page function, the two formats a build reads and the one it
writes, the table, `Withdraw::Placement` for every other such page, the
rollout gate's refusal in both directions, and the remedy of a refused
shard.
