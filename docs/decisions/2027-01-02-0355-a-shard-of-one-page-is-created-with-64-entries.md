# 2027-01-02. A shard of one coverage page is created with room for 64 entries or more

The act that creates a shard refuses a call that asks one coverage page of
19 to 3,090 bytes. The least is 3,091 bytes: the 19 bytes of an empty page
and 48 bytes for each of 64 entries (`page_len(FLOOR_ENTRIES)` in
`crates/kestrike/src/storage/cache/coverage.rs`). The act is
`Reconciler::create_shard` and `Reconciler::create_first` of
`crates/kestrike/src/failover/reconcile.rs`. The refusal comes ahead of
every store request of its call and behind the checks that stand ahead of
it in each of the two: a caller of `create_shard` that ran
`provision_first` first has written the volume's record already. A page
under 19 bytes goes on ending `CodecError::Field`.

Three things are said of the refusal, each apart:

- The typed error is `CodecError::PageFloor { cap, least }`. It holds two
  numbers, the page size that was asked and the least, both in bytes.
- Its debug form holds both numbers:
  `Store(Codec(PageFloor { cap: 211, least: 3091 }))` for a page of 211
  bytes. The exercise rig's own error drops them: it names
  `StoreError::Codec` and no number.
- The report's conversion of a codec error (`ReportError::from` in
  `crates/kestrike/src/failover/report.rs`) maps it to `Field`, the label
  of the other size refusals.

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

What a repeat of the act answers. The checks of a creation judge the
record that the call is given and stand ahead of the act's read of the
shard record. A repeat that asks one page of 19 to 3,090 bytes therefore
ends `PageFloor` with no store request, where it returned the stored shard
record over a finished creation and `VolumeRecorded` over a cut one. Both
cannot be kept: the act cannot tell a repeat from a first call without a
request to the store, and the refusal stands ahead of every request of its
call. The
standing records keep their bytes. A call that asks one page of 3,091
bytes over a standing record of 211 passes the check, reads the record
and ends `Conflict`. The older promise stands, with its notice NOT KEPT,
in the entry of 2026-12-26 on the act in [DECISIONS.md](../DECISIONS.md),
in the record `one-act-creates-a-shards-first-records-shard-record-last`
of `verification/obligations.json` and in step 8 of RB-activation. The
entry
[A key's coverage page is a fixed hash of the whole key](2026-12-31-1201-coverage-page-of-a-key.md)
already ends a repeat that this build does not admit with the check's own
error and no store request.

What does not change:

- No open asks the least: no open that was admitted is refused now, and no
  standing record is enlarged, erased or made anew.
- The store client's own creation, `Client::create_shard`, asks no least.
  The soak of one owner, the failover simulation and the duties rig of the
  `io2` lane create smaller pages through it. The soak of one owner, in a
  default build, makes one page of 1 byte through it for its own session
  (`crates/kestrike/src/soak/store.rs`).
- The ceiling on a shard's entries and the store's limit on a page.

Three seed sites reach the act outside the single cases, and each asks the
least in the same change: the soak of several owners, which the lab
owner's run on one volume shares (`first_records` in
`crates/kestrike/src/soak/store.rs`), the measuring cell's seed
(`crates/kestrike/src/storage/device/spdk/hardware_tests/cell/shipped.rs`)
and the exercise rig's seed (`records` in
`crates/kestrike/src/storage/device/spdk/hardware_tests/gated/owner.rs`).
The first two asked a page of four entries and now ask 3,091 bytes. The
rig's seed takes the page that its workload needs or 3,091 bytes, whichever
is more, and the rig's start goes on holding a standing record to the
workload's need alone. One road goes around the act, as before: a cut that
`first_records` resumes over a matching volume's record with no shard
record creates the shard through the store client's own creation, with the
same 3,091 bytes. No open of a store of theirs that was admitted is refused
now.

Not taken:

- A least of 211 bytes, the page of one key's four intervals. It holds
  the first key and is spent by the fifth.
- A least asked at an open. It would refuse shards that stand.

Limits: the 64 is chosen and not measured. No service's count of
invalidated keys is measured. No case creates a shard of one page through
the act on a production store, and no build creates a production shard. A
build older than this one that runs beside it still creates a shard of one
page of 211 bytes through the act, and this build opens that shard as it
stands.
