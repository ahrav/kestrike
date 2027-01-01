# 2026-12-31. State the bounds of the coverage and preservation replay's traces

The Quint case `join-replay-coverage-preserve` states `trace_bounds` in
its result and its receipt, as `join-replay-capture-suffix` does: by each
trace's name, the `BOUND` it ran under.

Reason: its four traces ran under 18, 19, 17 and 18, and the join
family's default of 12 describes none of them.

Every case beside these two and `suffix-replay` keeps `constants`; that
takes the place of the last sentence of
[the entry on `join-replay-capture-suffix`](2026-12-31-0115-capture-suffix-trace-bounds.md).
