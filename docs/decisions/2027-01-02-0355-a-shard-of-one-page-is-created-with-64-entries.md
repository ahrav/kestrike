# 2027-01-02. A shard of one coverage page is created with room for 64 entries or more

The act that creates a shard refuses a shard of one coverage page whose
page size `C_page` is under 3,091 bytes: the 19 bytes of an empty page and
48 bytes for each of 64 entries (`page_len(FLOOR_ENTRIES)` in
`crates/kestrike/src/storage/cache/coverage.rs`). The act is
`Reconciler::create_shard` and `Reconciler::create_first` of
`crates/kestrike/src/failover/reconcile.rs`. The refusal is
`CodecError::PageFloor { cap, least }`, which names the page size that was
asked and the least, both in bytes. It comes ahead of every store request.
A page under 19 bytes goes on ending `CodecError::Field`. The report counts
the new refusal under the label that it gives the other size refusals of a
creation.

Reason: a shard of one page holds every key on that page. A merge that
would take the page past `C_page` is written saturated, and a saturated
page refuses every later put of its keys for the shard's life, since
nothing reclaims it. So one saturated page ends every put of a shard of
one page for its life. A page of four entries, 211 bytes, is spent by the
fifth key that is invalidated.

What the number is not:

- It is no sizing.
  [Step 8 of RB-activation](../runbooks/failover/RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards)
  sizes a shard by the count of distinct keys that the service invalidates
  over the shard's life, and that count sizes the page beyond the least.
- It does not say how many keys a service may invalidate.
- It is not the count that an owner holds at once, which is up to 4,096
  pairs of an entry and a session (`INVALIDATIONS` in
  `crates/kestrike/src/net/owner.rs`).

What it narrows. The entry
[A shard's coverage pages have bounds and no adopted size](2026-12-31-1200-coverage-page-sizes.md)
says that a shard of one page needs no least number of entries, because
it holds every key and no page can overflow ahead of another. That is why
one page does not starve another. It says nothing of a single page that
fills at once. This entry narrows that sentence: a shard of one page is
created with room for 64 entries or more. What that entry says of a shard
of two pages or more stands: 426 entries a page, `CodecError::SmallPages`.

What a repeat of the act answers. The checks of a creation stand ahead of
the act's read of the shard record. A repeat of the act over a standing
shard of one page under 3,091 bytes therefore ends `PageFloor` with no
store request, where it returned the stored record before. The standing
records keep their bytes.

What does not change:

- No open asks the least. A standing shard of one smaller page opens,
  serves and is taken over as before, and no standing record is enlarged,
  erased or made anew.
- The store client's own creation, `Client::create_shard`, asks no least.
  The soak of one owner, the failover simulation and the duties rig of the
  `io2` lane create smaller pages through it.
- The ceiling on a shard's entries and the store's limit on a page.

Three creators reach the act outside the cases, and each asks the least in
the same change: the soak of several owners, which the lab owner's run on
one volume shares (`first_records` in `crates/kestrike/src/soak/store.rs`),
the measuring cell's seed
(`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/shipped.rs`)
and the exercise rig's seed (`records` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/owner.rs`).
The first two asked a page of four entries and now ask 3,091 bytes. The
rig's seed takes the page that its workload needs or 3,091 bytes, whichever
is more, and the rig's start goes on holding a standing record to the
workload's need alone. A store of theirs that stands with a smaller page
goes on opening.

Not taken:

- A least of 211 bytes, the page of one key's four intervals. It holds
  the first key and is spent by the fifth.
- A least asked at an open. It would refuse shards that stand.

Limits: the 64 is chosen and not measured. No service's count of
invalidated keys is measured. No case creates a shard of one page through
the act on a production store, and no build creates a production shard.
