The end that binds its instance (END-BINDS) is enrolled as a Quint model of
its own, `quint/endbind.qnt`, beside `quint/standbys.qnt`, with committed
traces that replay against `Reconciler::end_attach_bound`, `end_attach`,
`detachable` and `release_attach` and against the volume record's successor
rule. The model takes the instance the caller's directory lists for a host
as a free argument of the end, the absent row included, and holds one
volume record under a fixed shard record. Its rerun at a later change
stands on the Quint runner's family, the case list of
`verification/quint/expected.json`, the model digest each committed trace
records, and the replay of the committed traces under plain `cargo test`;
`verification/models/links.json` takes no row for it. Reason: the standbys
model takes the end mark, the pair drop, the detach and the gone mark as
one step, so it holds no entry that is ended and not yet gone, the state
END-BINDS speaks of, and its state has no instance; splitting that step and
adding an instance to each entry would move its 216 cases, the pinned
distinct-state counts of its searches and its 97 committed traces for a
property that reads no census, no shard population and no loss evidence. A
free lookup makes the model's invariants hold for every directory a caller
could read, and leaves the zone loop's own read of the directory row, its
second read and the two rules that read rests on (ONE-IDENTITY and
TICK-ORDER) to the tests of `failover/zone_loop`. The links registry stays
as it is because `scripts/model-links.py` enrolls TLA+ models alone: it
refuses a model outside `tla/` and reads action sets from `tla/check.py`,
and widening that tool is a change of its own.
