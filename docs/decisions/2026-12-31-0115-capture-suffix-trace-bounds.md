# 2026-12-31. State each joint trace's bound in the replay's result and receipt

The Quint case `join-replay-capture-suffix` states `trace_bounds` in its
result and its receipt, as `suffix-replay` does since the entry of
2026-12-27: by each trace's name, the `BOUND` it ran under.

Reason: the writer sets each trace's `BOUND` to its recipe's length, so
the join family's default describes one of the five traces alone,
`witnessRefusedInPass`, and `constants` would state a bound that the
other four did not run under.

Every case beside these two keeps `constants`; that part of the last
sentence of the entry of 2026-12-27 is replaced by this one.
