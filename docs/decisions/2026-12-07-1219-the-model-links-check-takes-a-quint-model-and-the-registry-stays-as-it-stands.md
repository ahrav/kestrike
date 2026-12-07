`scripts/model-links.py check` takes an enrolled model as `tla/<file>` or as
`quint/<file>.qnt` and holds a Quint model's rows as it holds a TLA+
model's: the action set is the names its `step` chooses among, read by the
check's own reader, and it must equal the actions that the committed traces
take which a replay case of `quint/check.py` declares for the model, once
that runner's `verify_fixtures` held those traces to the model's current
digest. The Quint runner is loaded only where the registry enrolls a Quint
model, and the registry of the tree is left as it stands, with its three
TLA+ models: the entry of 2026-12-06 16:37
(`docs/decisions/2026-12-06-1637-the-binding-end-is-enrolled-as-a-quint-model-of-its-own-beside-the-standbys-model.md`)
gave the check's refusal of a model outside `tla/` as the reason
`quint/endbind.qnt` has no row, a reason that no longer holds, and the rows
themselves are an enrollment of their own. Reason: a row is worth
its digest only where the check can tell that the row's action is one the
model takes and its replay reaches, and for a Quint model the committed
traces are what the replay test runs against the code, so they are the
counterpart of the coverage the TLC runner declares. The runner's
`model_actions` is not the reader: run over the Quint models it reads one
form of `step` and takes the words of a comment inside `step` as actions,
where the check's reader removes comments and refuses a choice that is no
one named action. An enrolled row makes each change of its cited item a
contract change with a digest to record, a cost that falls on every open
change of that item, so this change widens the tool and enrolls nothing.
