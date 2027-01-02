# 2026-12-29. A payload unit is used again inside a tenure with no barrier and no quarantine

Slot service releases a retired slot's own extents under the product's
rule, and after the device posts success for the owner's earlier payload
write the second use rests on the premise COMPLETED-LANDS-NO-LATER of
`docs/storage-assumptions.md`, which nothing in the repository establishes.

Decided in the owner's place by a decision panel of three judges.

While admission is open, a retired slot with no right on it that waits on a
record comes back once the last block of the newest removal recorded at its
retirement lies below both the durable prefix and the certified end that the
store acknowledged; one that waits on no record needs neither end (`reusable`
of `crates/kestrike/src/storage/recovery/durable.rs`). Service may then free
the slot's units, and a later fill of the tenure can write them.

The code returns the slot earlier in one case: where the record that the store
acknowledged names a cut past that block, the cut can meet the test of the
certified end in that end's place, also where the certified end of the tenure's
own first suffix in that record does not pass the block or the record names no
such suffix (`certain_end` of `crates/kestrike/src/storage/checkpoint.rs`). The
other two tests stand: no right is left on the slot, and the block lies below
the durable prefix. What makes the earlier return safe for a reader of the
cache: the checkpoint that the record names leaves the removed entry out, and a
load replays no block below the cut, so neither brings that entry back. Where no
later entry of the key survives, the key misses; a later entry, of the key or on
the place, has its own identity. That is what the code does, and this file makes
no rule of it.

Of a shared tail page, returning the slot releases its hold alone. The
page unit is not reusable until its writer and all member holds have gone;
a warm-load omission mark waits for acknowledgment of the replacement
Publish or a Confirm that proves it committed. A page write ending in
`Failure::Device` or `Failure::Short` leaves its unit taken. No owner
writes a shared tail page.

The suffix model of `quint/suffix.qnt` agrees for the hold until the
entry's own REMOVE is durable and has no quarantine either.

Under the kind `ebs` a payload write ending as `Failure::Device`
or `Failure::Short` needs no late-landing premise: its place is
kept for the rest of the attach (FAILED-PLACE-KEPT, `try_hold` of
`crates/kestrike/src/storage/reserve.rs`), and a deposing status
withdraws the owner from new payload submissions. That is said of
`ebs` alone: on `nvme` a failed rewrite in place can be recorded as
a read fault if the volume is live, open and still admits the read;
the hold set can refuse the marked extent (`rewrite_unwritten`
of `crates/kestrike/src/storage/volume/rewrite.rs`), and on `hdd`
a long write of which the device took a part alone marks no place
(`crates/kestrike/src/storage/device/parts.rs`).

This stands beside the entry of 2026-12-28 in [Decisions](../DECISIONS.md)
that opens "What one bad end of a write leaves a tenure.", which rests
the second use of the journal's units and of the checkpoint slots on the
same premise: there the first bad metadata end bars new journal reuse
grants and reuse of written checkpoint slots, but earlier journal grants
remain usable, and here a failed fill command can keep several extents,
and a refused write hold stops fills.

For the entry of 2026-12-15 in [Decisions](../DECISIONS.md) that opens "A
correctness gap found in checkpoint or recovery is closed by a merged fix",
the open item is the device premise: the premise speaks of what a device
does behind its completion, which no check of the repository reaches,
and a run on a device can refute it and cannot prove it.

Consequences: where the premise fails, a late landing can overwrite the
refill's bytes and cost it its hit. The hit then ends in an identity
refusal and serves no byte, in the two simulated cases of the record
`stale-attempt-on-a-reused-extent-serves-no-byte`, and no claim goes past
those cases.

In both of those cases an old header lands, and they are not the whole loss. A
late landing can leave the later entry's header and turn payload bytes alone:

- Unless the read asks again, as it does for a last chunk checked with a copy
  kept in memory, a chunk whose checksum differs from the one that the header
  holds for it ends the read behind the part that was verified, and that part is
  served.
- Bytes that differ and have the same checksum as the header expects would be
  served: the read compares checksums and not bytes.
- A second read of the same damage can lead maintenance to take the entry out.

These are limits of the implementation and of its evidence where an external
premise fails, and no permission: an acknowledged write and the right bytes
stay promised.

What stays open: the premise, for each kind of device; and, on `nvme` and on
`hdd`, the second use of a place that returns although its write, or a part
of it, ended with a posted error: no premise of `docs/storage-assumptions.md`
covers a late landing there, which can cost the refill its hit in the
same way.
