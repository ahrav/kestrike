# 2027-01-01. A view may name the checkpoint of a Publish only where that Publish may have committed

Paths are under `crates/kestrike/src/host/`.

A Publish of the serving duties that ends in a store error holds the next view
of the shard record to the checkpoint that the Publish's base named. The view
may name the checkpoint that the Publish submitted as well only where the store
error leaves a commit possible (`StoreError::may_commit`). Behind a store error
that rules a commit out, such as the refusal of a request of which the store
sent no byte, a record that names the submitted checkpoint stops the open, as a
record that names any other checkpoint does. `published` in
`duties_capture.rs` keeps the name, and `reconciles` in `duties.rs` reads it.

Reason: the duties kept the submitted name behind every store error. A tenure
that loaded warm then reconciled a view of the name of a Publish that was never
sent, its settling Confirm wrote that record back, and the tenure counted a
publication. A Confirm ran over a pointer that the tenure did not write, which
the module's text rules out. The names the duties keep for LOAD-BEFORE-CHAIN
(`wrote`) already followed `may_commit`, so a tenure that attached cold stopped
on the same view.

What this does not give: the record that the case writes has no writer in the
tree. No known history of a deployment shows a view the name of a Publish that
cannot have committed, and this decision claims no loss repaired. It adds no
check of the cut, of the chain against the load, or of write admission behind a
stopped open.
