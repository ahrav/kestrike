# 2026-12-31. State the bounds of the saturation replay's traces

The Quint case `saturation-replay` states `trace_bounds` in its result and
its receipt, as the replays of the joins do: by each trace's name, the
`BOUND` it ran under.

Reason: its four traces ran under 52, 30, 5 and 17, and the saturation
family's default of 8 describes none of them.

Every case beside this one, the three replays of the joins and
`suffix-replay` keeps `constants`; that takes the place of the last
sentence of
[the entry on `join-replay-pass-publication`](2026-12-31-1027-pass-replay-trace-bounds.md).
