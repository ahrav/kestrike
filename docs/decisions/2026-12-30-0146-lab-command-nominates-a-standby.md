# 2026-12-30. A lab command nominates the standby of a lab pair and writes the takeover fence

A lab build of the owner program nominates a standby by a command,
`kestrike-owner nominate --config FILE`, run on the second owner host of a lab
pair beside that host's waiting owner; it makes the reconciler's standby writes
and the takeover fence through the reconciler's own functions under a standby
gate built from the host's lab qualification, and hands the waiting owner a
witness as the file `witness` of its state directory (`nominate` and
`lab_nominate` in `crates/kestrike/src/host/nominate.rs`,
`crates/kestrike/src/bind/supervise/witness.rs`,
`crates/kestrike-aws/src/bin/kestrike-owner/nominate.rs`).

Reason: a detector's nomination needs votes from two partitions beside the
suspect's, which two owner hosts cannot give.

The order: the read of the shard's record for the pair's other host; the
standby's attach record; the wait for the pair that the standby's wait enrolls;
the census slot; the designation; the witness; and, once the witness expired,
whether or not the standby's owner took it, the end of the owner's attach entry
over a listing that names both instances of the pair and, behind two listings
stated from the configuration with the settle time of 300 s
(`DETACH_SETTLE_US`) waited whole ahead of each, the fence's mark. A nomination
that writes the mark takes 600 s at the least, and no option, configuration
member or environment value shortens it; one that finds the former owner's mark
standing follows a nomination that stopped, waits no settle time and writes no
mark, and its cycle does not count.

The command asks the running host for its instance ahead of its gate and every
write, as `run` does, and ends at status 1 with nothing written on a host that
did not build the binary. It ends by name, with its own watermark log recorded
and with no record of the table and no witness written, where the shard's
record holds another active volume than its host's, where that record's owner
is not the other owner host the configuration lists, where the volume's record
holds an entry of a third host that no fence closed, or where its host's attach
entry enrolls under another incarnation than its assignment signs, and it reads
nothing of the former owner.

A lab build so does not hold the sentence of TAKEOVER-FENCE "so no CAS or
preempt of this takeover precedes the control-plane detach of the predecessor".
The limit, which every record of a lab takeover states: the fence's mark is a
lab command's; no detach was asked of a control plane; the former owner's
instance kept its attachment; the listings behind the mark were stated and not
read; what stood between the former owner and the volume was its end and the
device's reservation, which was the former owner's own until the next start's
preempt; no run under it is evidence for the fence, for a control plane's
detach, or for FENCE-EXCLUSION or FENCE-RETENTION of
docs/storage-assumptions.md.

In the standby's wait the mark that the lab command writes starts the takeover,
or a mark that it finds standing behind a nomination that stopped; a witness
with no mark starts a takeover that is refused with no write and no device
command, so a run cannot tell from its records which of the two that wait took
first; what the nomination does is the designation, the witness and the fence.
The premise of every such takeover: both owner hosts held the volume's
attachment from the start; the loss was a loss of the owner's processes, not of
an instance; the listing was configured; a lab command nominated; each owner's
clock was the one its configuration named, the fixture where it names none; it
is evidence for none of a loss the control plane reports, a detector's
nomination, a trusted clock, expiry across a takeover. The standby's attach
record is written with no listing, for an attach that follows its record, while
a lab standby's instance holds the attachment from the start.

A cycle counts only where the former owner's processes are ended and its unit
is held stopped ahead of `nominate` and through the cycle's release; a
`nominate` that stops behind the end of the owner's attach entry, or whose
write ends unknown, ends the cycle, and the store is reset ahead of the next
start of either owner. No default build compiles the command or the nomination.

This narrows one entry of [Decisions](../DECISIONS.md) and replaces none. The
entry of 2026-12-24 in "Recovery" that opens "A takeover on the retained volume
makes no write and sends no device command until the zone loop has fenced the
shard's owner" says that the loop "sends one graceful `DetachVolume` for its
instance, reads two complete listings of the volume that omit the instance, and
writes the fence's mark". Behind a lab nomination the mark is the command's: no
detach is sent, and the two listings are stated from the configuration. The
entry stands for a zone loop, and a takeover's first step refuses in a lab
build as well until the mark stands.
