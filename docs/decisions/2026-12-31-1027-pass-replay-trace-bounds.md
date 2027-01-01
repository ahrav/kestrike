# 2026-12-31. State the bounds of the pass replay's traces

The Quint case `join-replay-pass-publication` states `trace_bounds` in its
result and its receipt, as the two other replays of the joins do: by each
trace's name, the `BOUND` it ran under.

Reason: its five traces ran under 19, 22, 25, 22 and 19, and the join
family's default of 12 describes none of them.

Every case beside these three and `suffix-replay` keeps `constants`; that
takes the place of the last sentence of
[the entry on `join-replay-coverage-preserve`](2026-12-31-0130-join-replay-trace-bounds.md).
