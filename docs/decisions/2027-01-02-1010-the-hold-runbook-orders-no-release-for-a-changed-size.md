# 2027-01-02. The hold runbook orders no release for a hold on `geometry-mismatch` and sends it to the bind runbook's one item

`docs/runbooks/failover/RB-hold-device.md` orders no release for a hold on
`geometry-mismatch`. Beside a shard record of shared reach, the hold of the
record's owner takes one of two roads. Where an attach on the owner's host
printed the line that the item on `SpdkAttachError::Geometry` in the
Deviation of step 3 of `docs/runbooks/failover/RB-bind-volume.md` opens
with, the operator goes through that item from its beginning, and that item
alone says whether a release is made. Where no attach on that host printed
that line, the operator makes no release, retains the volume and escalates
with the entry. Step D1 states the two roads, and step D2 sends its reader
to them. Beside a shard record of single reach nothing changes: no release,
the volume retained, the escalation. The runbook's revision goes from 139 to
140.

This replaces two sentences of revision 139. Step D1's Action read:

```text
Beside a shard record of shared reach, a hold on `geometry-mismatch` goes to a release and a new bind on each host whose attach refuses, by the item on that refusal in the Deviation of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind), ahead of any provider case and never to a resize: the product repairs no changed size and refreshes no recorded capacity.
```

Step D2's Deviation read:

```text
Beside a shard record of shared reach, take it to a release and a new bind on each host whose attach refuses, by the item on that refusal in the Deviation of [RB-bind-volume step 3](RB-bind-volume.md#step-3-bind); a `geometry-mismatch` that reads again on a host behind its new bind is that item's second refusal, so run no second release and escalate to `{escalation_owner}`.
```

The rule they broke is the entry of 2026-12-27 under "Device identity and
attach" in [Decisions](../DECISIONS.md), the one that opens "Step 4 of
`docs/runbooks/failover/RB-bind-volume.md` routes every refusal of an
owner's attach behind a bind and holds its one release to seven conditions".
By that entry one item of step 3's Deviation sends a refused attach to step
4, "the item on `SpdkAttachError::Geometry` for an attach that printed its
line", and step 4 makes at most one release, for a refusal "whose item of
step 3's Deviation sends its release to step 4, as the item on
`SpdkAttachError::Geometry` does in the cases it names, and for no other".
The two sentences sent a report's label to a release on each host. A label
is no printed line, and the item also sends a refused attach to step 4's
reads of custody and its escalation where it makes no release.

Reason: two runbooks answered one refusal, and the hold runbook's answer was
the wider one. The item now holds the decision on a release alone. The hold
runbook repeats none of its conditions, so a change of the item needs no
second edit and cannot leave the two apart.

The ground of step D2's last clause goes as well, and its act stays. A
`geometry-mismatch` that reads again in a report behind a new bind can be
the entry from ahead of that bind, since the host agent keeps one entry
through the next incarnation's `Starting` status. The item's second refusal
is its line printed again behind the new bind. Behind either, the operator
runs no second release and escalates.

Step D1 keeps its two sentences on a takeover byte for byte and sets one
notice behind them. A takeover whose attach refuses for the size behind its
acknowledged compare-and-swap ends its incarnation as a rerun and hands its
host no final status, so no report carries an entry of that refusal. The
notice says what the code does and not where. Where: the wait ends such a
takeover with a rerun (`stand_by` in `crates/kestrike/src/host/recover.rs`),
`unbegun` in `crates/kestrike/src/host/incarnation.rs` builds the end of a
standby's incarnation with no status to hand over, and `held_status` in
`crates/kestrike/src/host/recover.rs` builds a final status for a held end
alone. The case of `crates/kestrike/src/host/standby_tests.rs` that runs
this input runs it to its rerun and builds the entry that it decodes, and
its document now says so. No case runs the input to the incarnation's end.

Limits: this changes words of the hold runbook, the rows that pin them and
one comment. No code and no assertion changes. The entry of 2026-12-29 under
"Failover rollout" that opens "The host report stands at schema 14 and the
link at version 15" stands as written: its reason says what cures a changed
size and orders no act.
