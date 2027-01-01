# 2027-01-01. Under `--uncompared` a repair may give a row typed over its own number back, and a repair with fewer rows than the failing file says so

Where the failing directory file holds differing rows of the one host or
shard that its error names, a candidate may list each such row beyond the
first under a further number, if every other value of the row stands as it
was (`renumber` and `retype` in `crates/kestrike-reconciler/src/change.rs`).
Each row stands for one number. The further host keeps the keys that the
file gives its number. A candidate that lists fewer rows than the failing
file passes as before, and its line ends with both counts and each row
that it leaves out (`short` in the same file).

Reason: the entry of 2026-12-29 in `docs/DECISIONS.md` on `--uncompared`
counts numbers and not rows. Where the row of shard 2 was typed as a
second row of shard 1, it refused the file that gives shard 2 its number
back, with `it adds shard 2`, and passed the file that leaves shard 2 out
with no word on it. The loop gives a shard that no directory lists no row,
no takeover and no alarm.

This narrows that entry in one clause: a further shard, and a further
host, passes where it is such a row.

Equal rows keep the earlier rule, since nothing tells a row typed over
from a copied one. So where the two shards have one layout, the right
repair is still refused, and the line of the candidate that leaves the
shard out names both counts.

Not taken: a refusal of the candidate with fewer rows. A doubled row can
be a copy, and the right repair of a copy has one row less.
