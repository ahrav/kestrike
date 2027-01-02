# The detector's record sync looks for a record's earlier target behind its last match, by index

On 2027-01-01 we chose the form of the lookup in `Watch::sync_rekeyed`
of `crates/kestrike/src/failover/detect/host.rs`. The sync keeps the
index behind the last target it matched and compares that target's shard
first. On a miss it searches the targets from the start by the same
shard, with `position`, and goes on behind the match it finds.

Reason: the sync searched the targets from the start for every record
that names the observer as standby, so a sync in the order of the sync
before compared ever longer prefixes, and its work grew with the square
of the list.

- The nominations stay what the search from the start gives. `check`
  refuses a sync that repeats a shard, so no two targets hold one shard.
  The place behind the last match is taken only where its shard is the
  record's, and on a miss there the search from the start stops at the
  first target of that shard. The two probes need not stop at the same
  place: on targets A, B, C and a sync that lists B, C, A, the tried
  place misses B, the search stops at B, and the next tried place hits
  C. It is the whole lookup that gives the target the search from the
  start gave, or none. The checks of the target and of the owner, the
  order of the stored targets and the allocations stay as they were.
- The form replaces one that was tried first: an iterator over the
  targets, advanced by one for the place it tries, with `find` on a
  miss. The build of that form was slower than the search from the start
  on a sync in reverse order and on a sync under one fixed permutation.
  The build of the index form is not.
- Measured, records held by the campaign: `8471-measured.md`, SHA-256
  `e9edfaa5b48671c9587aa40de4ea8783f833951b1239bcea947c86f60e7c1ce0`,
  on the start commit of 1 January, and `lookups-measured.md`, SHA-256
  `d3cabbd129e5af164d426aeeabb16dd015ca068244ed1ade53f2fdf81107993e`,
  by the same harness on the start commit of the change that lands it.
  The words below hold in both.
  Met: a sync in repeated order and a sync whose front changes improve
  beyond the build's spread. Met: no guard workload (a reverse order, a
  fixed permutation, a small, a sparse and a one-target list) is slower
  beyond its spread.
- No setting, no second implementation of the lookup and no benchmark
  enters the tree for it. A miss at the tried place does a second
  lookup, the search from the start, in the same function.

Limits: a sync in an arbitrary other order can still compare every
earlier target for every record. The measure is of the sync's call in
memory on one worker's build; it claims nothing of a whole agent, a
fleet or the time of a failover.
