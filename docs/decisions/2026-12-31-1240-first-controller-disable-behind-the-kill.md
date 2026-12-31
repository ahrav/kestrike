# 2026-12-31. A same-host restart takes the first disable for the end of a killed owner's writes

A killed owner leaves the volume's controller enabled, and writes that it
left open can still land. STOPPED-ENDS-LANDING of
`docs/storage-assumptions.md` is the external assumption on where that ends
on the same host: at the first controller disable behind the kill, by a
start's proof under a mark of the running boot or else by the first connect
behind the kill. A run can refute it and none establishes it.

Reason: a start has two roads. Under a mark of the running boot, the
owner's start clears the controller's enable bit where it reads set, and
proves that the controller reads disabled (`quiet_boot` in
`crates/kestrike/src/storage/device/spdk/marked_start.rs`). Once its proofs
have removed the mark, that start ends without connecting. With no such
mark, the first connect disables a controller that it finds enabled.

This narrows one clause in each of four entries of 2026-12-28 in
`docs/DECISIONS.md`. Every other clause of them stands.

- "The assumptions record (`docs/storage-assumptions.md`) takes the disable
  of the next start's connect": the record takes the first disable, which
  can be the proof's.
- "A takeover and a restart over a journal region that has turned": for a
  restart behind a kill, `DISABLE` stands for that first disable, and not
  only for one "in the connect".
- "Each road to a new tenure names the step": a restart behind a killed
  process takes the end of the open writes from that first disable. The
  reason "its connect disables the controller first" holds where no proof
  disabled it before.
- "A planned transfer withdraws only once": a restart behind a kill rests on
  that first disable, and not only on one "in the next start's connect".
