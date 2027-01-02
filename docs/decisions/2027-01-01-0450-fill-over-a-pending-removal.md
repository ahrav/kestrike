# 2027-01-01. A fill of a key is admitted while its former entry's removal record is not yet durable, and `quint/suffix.qnt` is the model of it

A fill of a key whose former entry's removal record is not yet durable is
admitted, and the code is right to admit it: where both changes append a record,
the refill's follows the removal's in the one journal. `quint/suffix.qnt` is the
model of this schedule at its searched bounds, every schedule of 9 steps and of
12 in its two halves.

Two committed traces of that model take the schedule through the suffix replay
and the chain replay to the warm load:

- `refillTombLanded`: the host is lost with the removal's block landed alone, and
  the key misses.
- `refillNeitherLanded`: the host is lost with neither block landed, and the first
  entry is installed again.

In that second end a client that read the newer version before the crash can read
the older one behind it, with its own exact bytes. That is the stated loss of the
unflushed tail; it brings back no version that an acknowledged INVALIDATE names.

Two ends have no trace. The refill's block can land without the removal's, which
loads as the second end does, and both can land.

**What the traces do not show.** They are cited for the log and the load alone,
and for no payload byte. No replay drives the order of the two records above the
log. That order rests on a reading of `capture_record` in
`crates/kestrike/src/storage/capture.rs` and of its three callers:

- `crates/kestrike/src/storage/publication.rs`, at a fill's publication.
- `clear_member` of `crates/kestrike/src/storage/remove.rs`, at a removal.
- `record_pending` of `capture.rs`, for a fill into a shared tail page.
  `record_landed` of `crates/kestrike/src/storage/volume/tail.rs` calls it once
  the page's write has landed, so this append comes later than the publication:
  `landed && (pool.record_pending(walk.0, &mut access, (entry.id, now))).is_ok()`.

All three append under the capture mutex, and a removal appends its record ahead
of the store that ends the key's mapping, if it appends one; any refill record
follows the clear, at publication or later. An entry whose own record is still
pending is not yet a member and has no record in the journal, and its removal
appends none:
`(step.cause()).filter(|_| capture.suffix.required() && !pending)` in
`clear_member`.

**What the preservation model does not cover.** `quint/preserve.qnt` as a whole
covers no schedule with such a fill, since its `fill` refuses there. The last
clause of its `NoResurrection`, that recovery loads no entry a later fill of its
key superseded, is no property of the code, and no claim carries it to the code.
The mutant `preserve-mutant-replace-before-tombstone` takes the refusal out of
that model and fails `NoResurrection`.
