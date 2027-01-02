# 2026-12-31. A key's coverage page is a fixed hash of the whole key

An invalidated key takes room on the page `h mod B`, where `h` is
SipHash-1-3 of the key's 32 bytes under the fixed 16-byte key
`kestrikecoverage` and `B` is the shard's page count (`page_of` in
`crates/kestrike/src/storage/cache/coverage.rs`). The function draws no
seed, so every host, build and tenure names the same page. Page format 2
states it. Reason: format 1 took the page from the key's first eight bytes,
so keys that share a prefix, as a tenant's or a day's do, filled one page
together. A page that overflows is written saturated and refuses every
later put of its keys for the shard's life.

A build reads both formats and writes format 2 alone. It takes a page of
format 1 only where the page means the same under both functions: the shard
has one page, or the page is empty and not saturated. Any other page of
format 1 refuses the shard at open, `Withdraw::Placement`. Reason: such a
page can block a key that format 2 places on another page, and the owner
would then serve a version that an acknowledged invalidation covers. No
entry is moved to its new page, because a saturated page names no key that
it blocks.

What follows from it:

- The rollout gate refuses a wave between this build and a build that reads
  format 1 alone, in both directions.
- A refused shard stays refused. Its remedy is a new shard, and no build
  creates a production shard yet, so none stands that could be refused.
- The store client's creation of a shard goes on over pages that an earlier
  build left empty in format 1, and the shard opens. The reconciler's
  `create_first` does not reach that point behind a cut that left the
  volume's record and no shard's. It first asks whether the retried shape
  passes the checks of a creation. A shape that does, and then meets the
  volume's record, ends `VolumeRecorded`. One that an earlier build admitted
  and this build does not ends with that check's own error and no store
  request: two pages of 4,096 bytes end `SmallPages`, and one page of 18
  bytes ends `Field`. One page of 19 to 3,090 bytes ends `PageFloor` behind
  one read, of the shard's record, by the
  entry
  [A shard of one coverage page is created with room for 64 entries or more](2027-01-02-0355-a-shard-of-one-page-is-created-with-64-entries.md).

Serving a standing shard by the function that its own pages state was
considered. It would refuse no shard, at the price of two functions in the
owner for as long as such a shard lives.
