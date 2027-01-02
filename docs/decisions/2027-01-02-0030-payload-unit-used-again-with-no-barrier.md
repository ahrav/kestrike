# 2026-12-29. A payload unit is used again inside a tenure with no barrier and no quarantine

Slot service releases a retired slot's own extents under the product's
rule, and after the device posts success for the owner's earlier payload
write the second use rests on the premise COMPLETED-LANDS-NO-LATER of
`docs/storage-assumptions.md`, which nothing in the repository establishes.

Decided in the owner's place by a decision panel of three judges.

While admission is open, service may free the units of a retired slot once
no right is left on it and, where it waits on a removal record, once the
last block of the newest removal recorded when it retired lies below both
the durable prefix and the certain end, the larger of the adopted record's
cut and the certified end of the tenure's own first suffix in that record;
a slot that waits on no record returns by its last right alone (`reusable`
of `crates/kestrike/src/storage/recovery/durable.rs`), and a later fill
of the tenure can then write them.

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

What stays open: the premise, for each kind of device; and, on `nvme` and on
`hdd`, the second use of a place that returns although its write, or a part
of it, ended with a posted error: no premise of `docs/storage-assumptions.md`
covers a late landing there, which can cost the refill its hit in the
same way.
