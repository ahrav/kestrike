# 2027-01-02. A same-host restart behind a marked proof takes the killed owner's writes to be over by its connect

A killed owner leaves the volume's controller enabled, and writes that it
left open can still land. STOPPED-ENDS-LANDING of
`docs/storage-assumptions.md` is the external assumption on where that
ends on the same host: at the first disable of the controller behind the
kill, by a start's proof under a mark of the running boot or else by the
first connect behind the kill. A run can refute it and none establishes
it.

Reason: a start has two roads. Under a mark of the running boot, the
owner's start clears the controller's enable bit where it reads set, and
proves that the controller reads disabled (`quiet_boot` of
`crates/kestrike/src/storage/device/spdk/marked_start.rs`). Once its
proofs have removed the mark, that start ends without connecting or
serving, and the connect of the next start finds the controller disabled.
With no such mark, the first connect disables a controller that it finds
enabled. An entry that names the connect's disable alone names a step
that does not happen on the first road.

This adds a second road to one clause in each of four entries of
2026-12-28 in `docs/DECISIONS.md`. Each clause stands as it is where the
connect makes the first disable behind the kill. Where a start's proof
made it, the connect makes none, and the entry takes the writes to be
over by that connect from the proof's disable. So a write that lands
between the proof's disable and that connect stays covered, as before.
Every other clause of the four stands.

- "The assumptions record (`docs/storage-assumptions.md`) takes the
  disable of the next start's connect".
- "A takeover and a restart over a journal region that has turned", at
  "the controller's disable in the connect (`DISABLE`)".
- "Each road to a new tenure names the step", at "the disable of the
  controller in its connect" and at its reason, "its connect disables the
  controller first".
- "A planned transfer withdraws only once", at "the disable of the
  controller in the next start's connect".

The guides of the models, the comments of `quint/displaced.qnt` and
`quint/siblings.qnt`, and the `reference` of three obligation records say
the same. Each keeps its sentence on the connect and names the second
road behind it. No `invariant`, no transition of a model, no case and no
product code changes.

Limits:

- A proof or a connect that finds the controller disabled already
  supplies no cutoff of its own, and a reset that the kernel makes is
  none.
- The proof's certificate shows neither that a fetched write can no
  longer land nor where the landing ends. No run reads a landing behind
  the proof's disable.
- Another kind of volume, another kind of host or kernel, and a next
  start that comes late or never are not covered.

The row itself takes the writes to end at the first disable, which is the
earlier moment. Its sentence that a landing behind the proof's disable
and ahead of a connect's disable would break its premise, and not that of
the entries on this window, withdrawal and the roads to a new tenure,
stays true of them.
