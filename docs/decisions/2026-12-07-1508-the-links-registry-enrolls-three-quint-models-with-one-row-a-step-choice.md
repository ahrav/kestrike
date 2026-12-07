`verification/models/links.json` enrolls `quint/endbind.qnt`,
`quint/creation.qnt` and `quint/detect.qnt` for action rows, one row for
each choice of the model's `step`: the enrollment that the entry of
2026-12-07 12:19
(`docs/decisions/2026-12-07-1219-the-model-links-check-takes-a-quint-model-and-the-registry-stays-as-it-stands.md`)
left as a change of its own. A row anchors a choice at the Rust items whose
bodies hold a clause of the action, and its note names an entry point that
only hands on to such an item. An item that a cited item calls is cited too
where its own body holds such a clause: it names the entry the action reads,
as `VolumeRecord::latest` and `VolumeRecord::live` do, or the kinds that a
condition of the model tests, as `EventKind::listed` does, or it builds what
a write of the action commits, as `VolumeRecord::push` does, or it sets the
condition that write carries, as `exact_one` and `Client::create` of the
store client do. A called item whose clauses the model does not hold stands
in the note as outside the model, and so does a value the model takes as
evidence, as the floors of `ArbiterBounds::validate` are. The rows of
`quint/detect.qnt` cite the cores that the model's replay runs, `Peer` and
the arbiter's `nominate`; the watch that calls them holds the reading and
the votes, which the model keeps as evidence, and its items stand in the
notes. A choice that the store, the network or a caller takes is an
abstraction, save where the code has an item that records its outcome, as
`Client::submit` does for a write with no reply. The row of `request` in
`quint/endbind.qnt` cites `end_binds` beside `end_unbound`, `bound` and
`binding_refusal`: `end_binds` states the condition of the binding write and
is no longer on the end step's path, where the other three hold its clauses.
`quint/route.qnt`, `quint/keyops.qnt`, `quint/tenure.qnt`,
`quint/binder.qnt`, `quint/standbys.qnt` and `quint/loss.qnt` stay outside
the registry, since the check refuses each for the form of its `step` or for
a set of choices that differs from the actions its committed traces take.
The made registries of `scripts/test-model-links.py` take the names of their
rows from the rows the tree's registry holds for `quint/endbind.qnt`.
Reason: each of the three models passes the check with rows alone, its
`step` read whole and equal to the actions its committed traces take, and a
row makes a change of a cited item a reported change with a digest to
record, so a reader re-reads the action when the code it stands for moves.
An entry point that only delegates holds no clause to re-read, and its
anchor would add a digest to record for no reading. The digest of an item
ends at its own closing brace, so a clause that a called item holds is
reported changed only under an anchor of its own. The replay of
`quint/detect.qnt` runs no item of the watch, so a row of that model has no
checked pairing with the watch to record, and a digest of `Watch::sync`
would report each change of its roster, placement and targets as a change of
`retrack`. The made registry named the five choices of `quint/endbind.qnt`
by hand, so a sixth choice that came with its row passed the check and
failed the self-test at a later, unrelated change; the check holds the
tree's rows to the model's `step`, which makes them the one source of the
names.
