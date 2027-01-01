# 2027-01-01. State the bounds of the closed replay's traces

The Quint case `suffix-closed-replay` states `trace_bounds` in its result and
its receipt, as `suffix-replay` does: by each trace's name, the `BOUND` and the
`UNCERTIFIED` it ran under and, apart from them, the steps driven of it. Both
traces ran under 12 and 4, and all eight steps of each are driven.

Reason: every other trace in `trace_bounds` ran under its recipe's length. These
two did not: the module `suffixClosed` binds both constants in its own text, and
no case text hands it one. So each trace records the two in its own record
beside its eight steps, and the runner refuses a trace that records others.

Every case beside this one, `saturation-replay`, the three replays of the
joins and `suffix-replay` keeps `constants`; that takes the place of the last
sentence of
[the entry on `saturation-replay`](2026-12-31-2300-saturation-replay-trace-bounds.md).
