# 2026-12-31. The aggregate names a refused barrier artifact under the barrier lane alone

Where an event leaves the barrier lane out, `verify-receipts aggregate`
gives a refused artifact to that lane where its read marked it, where it
answered a scan or where its name opens with `evidence-barriers-`. Such an
artifact is now no other lane's, whatever its name: a selected lane with no
receipt no longer takes it by the prefix of its name (`aggregate` of
`crates/kestrike-tools/src/verify_receipts/aggregate.rs`). Under an event
that selects the barrier lane nothing changes: an artifact is the lane's
whose prefix its name opens with.

This changes what the tool reports, under the entry of 2026-11-27 in
[Decisions](../DECISIONS.md) on a change to what a tool checks. It turns one
sentence of the entry of 2026-12-24 that opens "`verify-receipts aggregate`
takes an empty refusals list as a lane's finished judgment": "under an
unselected lane it reads as the barrier lane's whatever its name". That
held for the barrier lane's own entry, and a selected lane whose prefix the
name opened with read the same artifact as its own.

Reason: one refusal stood under two lanes, and where the selected lane had
a refused artifact of its own behind it in the order of the names, that
lane's reason named the scan and left its own refusal out.

No verdict, no credit and no pending entry changes: a lane with no receipt
is incomplete under either reason. One reading follows, for a selected lane
of which the aggregate retained no receipt. Where each refused artifact by
its name is given to the barrier lane, and no artifact by its name is one
that holds no receipt, the lane reads "no receipt attributable to this
lane": the mark says whose the refusal is and not whether the selected lane
ran, since a job can upload under its own name a receipt that names
`barriers` and is refused. An artifact by its name that holds no receipt
comes first, and the lane reads "the lane ran, and its artifact <name>
holds no receipt". A lane with no artifact by its name reads "no receipt:
the lane did not run", as before. A retained receipt is the lane's that it
names, whatever the name of its artifact is, and decides that lane's entry
ahead of these.

The barrier lane's entry names the first refused artifact given to it, in
the order of the names, and names none where the aggregate retained a
receipt of the barrier lane, which decides that entry first.

The case `a_scan_under_an_unselected_barrier_lane_is_no_selected_lane_s_artifact_whatever_its_name`
of `aggregate_tests.rs` in that directory holds the rule, and
`a_lane_whose_one_artifact_is_the_barrier_lane_s_does_not_read_as_one_that_did_not_run`
holds the reading. They run in the
process of the test over planted files and start no built tool.
