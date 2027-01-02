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

A pass that the hold of a page of format 1 kept from writing, though each
of its own reads returned, is a pass with no throttled write as well. The
fence had waited behind it as behind a throttled pass and tested the span
and the limit. It still waits its 1 ms, and then begins the next pass
whatever the clock reads; a store that refuses the wait still ends the
start. A start has one such pass at the most: it is the narrow pass that
read the start's first page of format 1, and every pass behind it reads
every unfenced page while such a page stands unfenced.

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

**What is not kept.** Three older sentences stand whole and read NOT KEPT
over a shard that holds a page stored in page format 1. In
[the reconciler guide](../agents/reconciler.md) they are the page limit
of the next pass, the charge of two store calls for each sixteen pages a
pass carries, and the sentence that a table short of read capacity alone
slows a start to the reads it admits. Each notice names the case that
shows it. The record makes an exception of the first two behind the word
"but", as it did before this change. Reason: the
hold stands word for word, a pass that read a page of format 1 writes no
page until every page of the shard is fenced or was read in that pass.
Under the hold and the older page limit a pass that may write offers
every unfenced page, so a store that throttles a wide write call and
commits a call of one page is never sent that call while two pages are
unfenced, and the start ends with no page fenced. So over such a shard
the fence reads every unfenced page in each pass and lets the limit bound
its writes alone, and a table that never answers every unfenced page in
one pass ends each start.

The first two sentences, as the record held them with no exception ahead
of the change that brought page format 2 in, stand word for word in two
open escape rows of `verification/intake/`,
`escape-a-fence-over-a-page-of-format-1-carries-more-pages-than-its-page-limit`
and
`escape-a-fence-over-a-page-of-format-1-is-charged-its-read-calls-and-the-write-calls-it-sent`,
which `verify-receipts admit` lists as open and the record's `reference`
names. They do not stand in the record's `invariant`, since a green lane
credits a record by its named tests and says nothing of a sentence inside
the `invariant` that no build keeps: an `invariant` holds only what the
build keeps, and an older promise that nobody keeps stays word for word
where it is read as open. On the page limit and the charge the record's
words are those it held before this change, byte for byte, so the record
allows no state there that it forbade before.

Two other forms were played and turned away. A start that remembers the
pages it read in earlier passes keeps the older page limit and charge. It
can store one page in format 2 beside a page that refuses the shard where
a write of format 1 commits late, and the case
`a_late_format_1_write_behind_a_pass_that_fenced_no_page_refuses_the_shard_ahead_of_any_write`
of `storage::cache::coverage::format_tests` is red for it. A pass that
carries and writes by the older limit and reads every other unfenced page
beside them keeps the letter of both sentences. It pays a read of every
unfenced page for each page it fences, and ends refused at its limit over
a large shard where this build ends fenced.

The state ends for a shard with its first whole fence, which stores every
page in format 2.
