# 2027-01-01. The hold runbook sends a hold on `geometry-mismatch` beside a shard record of shared reach to its evidence and to no release

Steps D1 and D2 of `docs/runbooks/failover/RB-hold-device.md`, from
revision 138 on, send a hold on the label `geometry-mismatch` beside a
shard record of shared reach to the collection of its evidence. They
make no release and send the label to none. They name four things to
collect for each host whose attach refuses: the report's entry; the
owner's open line of the held incarnation; the `nvme.sector_size` and
`nvme.capacity` lines of the binding's record, read whole; and whether
an attach on that host printed the line that the item on
`SpdkAttachError::Geometry` in the Deviation of step 3 of
`docs/runbooks/failover/RB-bind-volume.md` starts from. That item is
the one place that admits a release, from its own output and under its
own conditions, and the hold runbook states none of them. Without that
line and those two lines an operator makes no release, retains the
volume and escalates. No command of the runbooks prints the two lines:
the hold runbook marks the read of a host's mappings file
`TBD - BLOCKS EXECUTION`.

This replaces one sentence of the entry of 2026-12-29 in
`docs/DECISIONS.md` that opens "The host report stands at schema 14
and the link at version 15", and leaves the entry in place. The
sentence reads: "`docs/runbooks/failover/RB-hold-device.md` routes a
hold on the label by the shard's reach: beside a record of shared
reach to the bind runbook's item on the refused attach, ahead of any
provider case, and beside a record of single reach, which that item
does not serve, to an escalation with the volume retained." Its half
on single reach stands. Beside a record of shared reach the route is
the one above, still ahead of any provider case. The same entry says
that "a changed size is put right by a release and a new bind on each
host whose attach refuses, and never by a resize". That stands for a
size that is shown to have changed, and the label alone does not show
it.

Reason: the label can come with no read of the volume. An attach
refuses a recorded geometry that no attach accepts ahead of its
connect (`connect_entry` in
`crates/kestrike/src/storage/device/spdk/disk.rs`), a recorded sector
size of zero among them, and the report gives that refusal the label
it gives a volume whose size changed. A release from the label alone
can therefore release a volume whose record no attach accepts. The
bind runbook's item makes no release for such a record, since a new
bind puts it right only if the namespace then shows a geometry that an
attach accepts. The item starts from an attach's own output and asks
for the record's two size lines, and the label gives neither.

Two more sentences of the runbook change with the route. A second
refusal is a fresh attach behind the new bind, with an output of its
own. A label in a later report is none, since the host agent seals one
held entry from its latch across the reruns inside the restart grace.
And a takeover that refuses at the driver check for the recorded size
hands its host no final status: its cause stands in the owner's open
line of that incarnation, and the entry that a report carries behind
it is the restart's own (`stand_by` and `held_status` in
`crates/kestrike/src/host/recover.rs`, `begin` in
`crates/kestrike/src/host/incarnation.rs`). The document of the case
`a_takeover_whose_attach_refuses_a_changed_size_reruns_and_its_sealed_entry_names_the_mismatch`
of `crates/kestrike/src/host/standby_tests.rs` says what the case
shows: the label can be encoded and read back.

No product line, alarm row, label or condition of the bind runbook
changes.

Not shown: no attach was run on a device for this decision, and no
operator ran the two steps.
