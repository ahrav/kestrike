# 2027-01-02. A new shard of one coverage page has room for 64 entries, asked at its entry and not in the act

The creation of a new shard refuses one coverage page of 19 to 3,090
bytes, ahead of any store request. The least is 3,091 bytes: the 19 bytes
of an empty page and 48 bytes for each of 64 entries
(`page_len(FLOOR_ENTRIES)` in
`crates/kestrike/src/storage/cache/coverage.rs`). The refusal is
`CodecError::PageFloor { cap, least }`, which holds the page size that was
asked and the least, both in bytes. The report's conversion of a codec
error maps it to `Field`, the label of the other size refusals.

Two rules hold, and neither narrows the other:

- SHARD-RECORD-LAST, with the whole sentence of the catalog's record
  `one-act-creates-a-shards-first-records-shard-record-last`: the rerun of
  the act runs whole over an empty store, returns the stored shard record
  over a finished creation and otherwise returns `VolumeRecorded`. It holds
  for every page size that the act takes.
- A-NEW-SHARD-HAS-ROOM: the creation of a new shard refuses, ahead of any
  store request, one coverage page under 3,091 bytes.

Where the least is asked: `Reconciler::create_new` of
`crates/kestrike/src/failover/reconcile.rs`, the entry of a shard that no
creation has asked for before. Over the record alone it runs the act's
check of page sizes and then the one comparison, and then it calls the act,
`Reconciler::create_first`, with its arguments. So one page under 19 bytes
ends `CodecError::Field`, one page of 19 to 3,090 bytes ends `PageFloor`,
and two pages or more of fewer than 426 entries end `SmallPages`. Each
comes before any request and before any check of the store client, so the
client stays admitted and the store is not asked. In the entry these three
also come ahead of the act's refusal of an unclean record.

Why not in the act: the act serves the entry and every rerun. A rerun
repeats a creation that an earlier call was admitted with, an older build's
call among them, and the first rule promises it the act's own three
endings at that size. A comparison inside the act, wherever it stands,
ends some of those reruns `PageFloor`. So `create_first`, `create_shard`,
`provision_first` and the checks they share stand as they stood, and the
act goes on creating a shard of one page of 19 bytes or more for a caller
that asks the act.

Who calls the entry: the three seeds of this tree that begin a first
creation. They are `RangesStore::first_records` of
`crates/kestrike/src/soak/store.rs` where it reaches the act, the cell's
seed and the exercise rig's seed. The lab owner's run calls `first_records`
for several ranges of one drive and for one volume, and that run compiles
under the lab cfg alone. Each seed asks the larger of 3,091 bytes and its
workload's bytes. Behind a cut that
left the volume's record of its own first start, `first_records` finishes
through the store client's own create, which asks no least; it asks the
same 3,091 bytes there. No shipped binary calls the entry or the act.

Reason for the least: a shard of one page holds every key on that page. A
merge that would take the page past `C_page` is written saturated, and a
saturated page refuses every later put of its keys for the shard's life,
since nothing reclaims it. A page of four entries, 211 bytes, is spent by
its fifth entry.

What the number is not:

- It is no sizing.
  [Step 8 of RB-activation](../runbooks/failover/RB-activation.md#step-8-a-retirement-proves-that-its-volume-is-its-shards)
  sizes a shard by the count of entries that the service invalidates over
  the shard's life, where one key can take four.
- It is no count of what an owner holds at once.
- No open asks it, so it refuses no open that was admitted before.
- The act does not ask it, and neither does the store client's create. A
  caller that asks the act for a new shard gets a shard of one small page.
  No type forbids that call: the comments of the entry and of the act say
  whom each serves, step 8 names the entry, and rows of the runbook's word
  table hold the three seeds to their call of the entry.

This entry stands beside two entries of 31 December 2026 and changes no
word of either:

- [A shard's coverage pages have bounds and no adopted size](2026-12-31-1200-coverage-page-sizes.md)
  says that a shard of one page needs no least number of entries, and that
  the act's refusals come ahead of every request of the call that makes
  the shard's record. Both stay true of the act. The least of this entry
  is asked one call earlier, and for another reason than the spread of
  keys over pages: the page's own life.
- [A key's coverage page is a fixed hash of the whole key](2026-12-31-1201-coverage-page-of-a-key.md)
  says that a retried shape which an earlier build admitted and this
  build's act does not ends with that check's own error and no store
  request. The act's set of admitted shapes does not change here, so no
  shape joins that sentence.

## Not taken

The comparison inside the act: `create_first` and `create_shard` asking
the least where their read of the shard's record finds none, behind that
one read and ahead of every write.

The counterexample is a rerun. Take a clean record of shared reach and one
page of 211 bytes. A first call of the act reads no shard record and sends
the create of the volume's record; the reply is lost and the write is
dropped, so the store is empty. The provisioner repeats the act with the
same arguments. The act creates the volume's record, the page and the
shard's record. With the comparison inside, each repeat ends `PageFloor`
and the store stays empty. Where that create committed, the act's repeat
ends `VolumeRecorded` with the volume's name, and the comparison's ends
`PageFloor` with no name. A second shard that asks one page of 211 bytes
over a volume whose first shard serves ends `VolumeRecorded` by the act
and `PageFloor` by the comparison. Each of the three is an ending that the
first rule names. A refusal behind a read is also no refusal ahead of any
request: where that read fails, the call ends with the read's error.

`failover::create_first_tests::a_rerun_of_a_creation_of_one_page_of_211_bytes_ends_as_the_act_ends_a_rerun_of_any_page`
holds the four histories, and fails with the comparison inside the act.

A comparison at each of the three seeds was not taken either: it gives one
rule three owners, and a fourth caller that begins a creation would have
to bring its own.
