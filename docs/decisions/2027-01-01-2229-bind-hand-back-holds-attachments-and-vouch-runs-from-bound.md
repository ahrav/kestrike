# 2027-01-01. The bind runbook's hand-back holds each attachment through a verified open

Step 1's "Rollback or roll-forward" of
`docs/runbooks/failover/RB-bind-volume.md` hands a stopped service back
under a bar on attachments, and the hand-back ends at a verified open. The
runbook's revision is 192.

This adds to the entry of 2026-12-27 in [Decisions](../DECISIONS.md) that
opens "Step 4 of `docs/runbooks/failover/RB-bind-volume.md` routes every
refusal", and it replaces one sentence of that entry: "The order is one: the
agreements in force and the handoffs vouched, then every block, then the
start, then the report that discharges the agreements." Every other
statement of that entry on the hand-back stands.

**Who holds an attachment.** The operator who hands the service back. From
the start of the first block of a hand-back until the open of the started
service is verified, or the hand-back is given up, nothing is attached to
`{bind_host}` and nothing is detached from it. It is the bar that step 3's
Precondition states for a bind and a release, kept for another span. Where
it cannot be kept for that span, the service stays stopped and the operator
escalates, as for an agreement that cannot be kept.

**The order.** Every agreement is in force and each handoff is vouched; the
bar begins; every block is run; the service is started; its open is
verified; and only then does the operator report the hand-back made to each
operator that agreed, which discharges the agreements.

**The start.** The start is the act of the service's own procedure, under
that procedure's effect. Step 1 stays READ-ONLY: its blocks and its reads
change nothing. The service is started once. Behind a start that fails, or
that has not returned within `{bind_wait}`: no second start, a report to
each operator that agreed that the hand-back is given up, and an escalation.

**How the open is verified.** Inside `{bind_wait}` of the start, for each
volume the service opens, by two prints. The volume's block, run again,
prints the controller, the names and the device numbers that it printed
ahead of the start. Step 2's read, made as that step's Action makes it,
prints two headings that hold the block's device lines and, behind them, a
line that starts `device confirmed: ` and names a process of the started
service on one of those device numbers. Three ends follow:

- Both prints show it: the hand-back is made, and its report discharges the
  agreements.
- A block prints otherwise, or such a line names a process of the service on
  a device number that no block printed ahead of the start: the service is
  stopped again by its own procedure at once, nothing is started, and the
  operator escalates with both prints. Behind that stop's return the
  hand-back is given up and reported so.
- No read inside the wait names a process of the service: the service stays
  as it is, the bar and the agreements stay in force, and the operator
  escalates.

**Why no open changes in code.** Two roads were open: an open that takes
each volume by an identity that an attachment cannot reuse and refuses a
mismatch, or a runbook that says who holds each attachment and how the open
is verified. The second is taken. A service that this rule hands back is
whatever held the namespace open at step 2, of any maker, and the runbook
has no word on how such a service names its device. An open by an identity
in this product's code would cure this product's services alone, and those
open no node of the namespace: the owner of a state directory and a
`kestrike-soak` run attach through a controller on `vfio-pci` by a bind's
record and refuse a controller on `nvme`. So for such a service no read
names a holder, and its hand-back by this rule ends in the third end above.

Reason: the rule kept one order, the agreements, the blocks, the start. A
block shows a volume's controller and its devices for the moment of its
run. The agreements keep the other owners' binds out, and nothing held the
attachment: between a block's return and the service's open a volume could
be detached and its kernel name go to the next attachment, and a service
whose configuration names the first kernel device would open another
volume. The rule's list of failures also named no start that fails or does
not return, so the agreements stayed open behind one.

Limits:

- The hold ends at the verified open. An open that the service makes later
  by a kernel name is under the service's own procedure.
- No program holds the bar. The operator keeps attachment changes off the
  host, as for a bind and a release.
- Step 2's read names a holder by its process and its device number for the
  moment of the read. `scripts/bind-holders.sh` and step 2's fields stand
  as they were. Whose process a line names rests on the two reads that step
  2's Deviation gives for such a line.
- The word row of
  `crates/kestrike-tools/tests/readiness_words/tables/volume-requirement.json`
  holds step 1's "Rollback or roll-forward" whole. It holds the runbook's
  words and nothing of what an operator does with them.
- No run stands behind the rule: the runbook's section "What has been run"
  records 0 hand-backs by step 1's Rollback, and no rehearsal has walked
  the bar or the verified open.
