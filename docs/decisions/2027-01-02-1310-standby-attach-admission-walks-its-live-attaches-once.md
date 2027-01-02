# The standby attach admission walks its live attaches once

On 2027-01-02 we recorded the form of `Closed::of` of
`crates/kestrike/src/failover/standbys.rs` for a host with no live
attach. It asks the host's own entry first and then walks
`live_attaches` once: the walk counts the attaches awaiting enrollment
and returns the live cap's refusal at the attach that reaches
`MAX_ATTACHED`. For a host with a live attach it reads the enrollment by
`pinned` with the number of that attach.

Reason: the admission walked the live attaches twice for a host with no
live attach, once to count those awaiting enrollment, with a lookup of
each live host's latest attach, and once more for the live cap.

- One walk in the place of two. `live_hosts` is the walk of
  `live_attaches` less its numbers, so the walk reaches its
  `MAX_ATTACHED`-th attach exactly where the count of live hosts reaches
  `MAX_ATTACHED`. Where the walk ends with no refusal it has passed
  every live attach, and its count is the count the first walk gave.
- The own entry is asked ahead of the count. The own-entry refusal was
  the first of the refusals before as well; the admission only counted
  ahead of it. The count and the test read the record and write nothing,
  so their order shows in no result, and a host that its own entry
  refuses costs no walk.
- `pinned` with the walked number is `enrolled`. `enrolled(host)` is
  `pinned(host, live(host)?)`, and `live_attaches` yields each live host
  with the number `live` gives for it: the number of the host's last
  retained event, where that event is an attach.
- The row of the host that attached again stands in
  `the_closed_cause_follows_the_attach_rule` of
  `crates/kestrike/src/failover/reconcile_tests.rs` because no case held
  the admission's own pairing: an admission that matches an enrollment
  by the host alone passed every case of the `failover_unit` target. The
  row's record holds, for one host, an attach, a detach and a second
  attach, with that host's one recorded pair on the first. Two rows read
  it. Another host's attach at a pair cap of three reads `PairCap`,
  which rejects a walk that takes the attached-again host as enrolled.
  That host's own attach at a pair cap of two reads `PairCap`, which
  rejects a live branch that takes any recorded pair of the candidate's
  host. The record is a value that decodes; the table does not show that
  a store's writes could lead to it.
- A further row, on the record of two enrolled attaches at a pair cap of
  three, reads no cause. It rejects a count of the enrolled attaches in
  the place of those awaiting enrollment.
- A row on a record of four live attaches, a value that decodes and that
  no attach of the tree writes, reads `LiveCap`. It rejects a live cap
  asked by equality of the whole count behind the walk.
- Measured, records held by the campaign: `8471-measured.md`, SHA-256
  `e9edfaa5b48671c9587aa40de4ea8783f833951b1239bcea947c86f60e7c1ce0`,
  on the start commit of 1 January, and `lookups-measured.md`, SHA-256
  `d3cabbd129e5af164d426aeeabb16dd015ca068244ed1ade53f2fdf81107993e`,
  by the same harness on the start commit of the change that lands it.
  The words below hold in both.
  Met: a mixed set of attach cases over short and retained histories
  improves beyond the build's spread. Met: no guard workload (candidates
  that are already live, and a new candidate on a record of one event)
  is slower beyond its spread.
- No index, no cached count, no setting and no benchmark enters the tree
  for it.

Limits: the measure is of the decision's call in memory over warm
records on one worker's build, by a reader that takes closed or open; it
claims nothing of a reconciler's tick, a store call, a real attachment
or a failover's time.
