# 2027-01-01. Under `--uncompared` a repair may give a row typed over its own number back, and a repair with fewer rows than the failing file says so

Where the failing directory file holds differing rows of the one host or
shard that its error names, a candidate may list each such row beyond the
first under a further number, if every other value of the row stands as it
was (`renumber` and `retype` in `crates/kestrike-reconciler/src/change.rs`).
Each row stands for one number, and one differing row stays for the number
that the error names, also where the candidate writes other values there.
The further host keeps a report key and a request key that the file gives
its number, where it gives any. The listing names each row that a further
number takes. A candidate that lists fewer rows than the failing file
passes as before, and its line ends with both counts and each row that it
leaves out, with every value of the row (`short` in the same file).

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

Limits:

- The file does not tell which of two differing rows was typed over. A
  candidate that gives the further number to the other one passes too, so
  the keys of two hosts can change places. The listing's line names the
  row that was taken, and the person who installs the candidate holds it
  to the instance itself.
- The error names one number. Where the file lists a second number twice,
  as another host, or a shard beside a host, the candidate that gives both
  a row back is refused with `it adds` for the one that the error does not
  name. So is a row that comes back with a corrected value.
- Where the file gives the further host two different keys of one kind,
  either passes. The phrase does not tell which; the listing's own line of
  that host prints the digest of the one that the candidate holds.
- Under `--prior` a candidate's rows are compared with the kept copy and
  not with the failing file, and no line counts the failing file's rows.
  Its version still lies above the failing file's, where that one reads.

Not taken: a refusal of the candidate with fewer rows. A doubled row can
be a copy, and the right repair of a copy has one row less.
