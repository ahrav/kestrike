# 2026-12-31. The library's test process holds its widest cases one at a time, and the guide states its peak bound at the landing checks' eight test threads beside the lane's four

Two test-only locks keep the library's test process of `kestrike`,
`kestrike-<hash>`, under `LIBRARY_PEAK_MIB` of `scripts/rust-lane.sh` at
each count of test threads on which a check runs it. `ONE_TREE`
(`crates/kestrike/src/clients_closed_tests.rs`) is held by each case of
the closed-clients guard, of the closed-gates rule, of the owner
sequences' rule and of the attempt guard that holds a copy of the
workspace's sources of its own. `ONE_VOLUME`
(`crates/kestrike/src/storage/device/spdk/hardware_tests/warm_cycle/bootstrap_deadline_tests.rs`)
is held by the fixture `simulated` for its body. The paragraph of
[the CI guide](../agents/ci.md#a-landing-gate-outside-the-workflow) on
the peak bound names both counts: four, the workflow's
`RUST_TEST_THREADS`, and eight, on which the landing checks outside the
workflow run the library's cases.

What stays as it is: `LIBRARY_PEAK_MIB` at its value; the lane's
`RUST_TEST_THREADS` at 4 and the row judge that requires it; and the
places that state the bound for four test threads, which is the lane's
count: the lane's entry in the CI guide, the comment at the variable in
`scripts/rust-lane.sh`, `THREADS` of
`crates/kestrike-tools/src/verify_receipts/row_workspace.rs` and the
entry of 2026-12-29 in [Decisions](../DECISIONS.md) that opens "The
`workspace` lane starts the tools crate's `tools` test program on eight
test threads". No script, workflow or setting of the tree gives the
landing checks outside the workflow their count of test threads: the
eight of the guide's paragraph is taken from those checks' own list,
which stands outside the tree. This decision changes one sentence of
the guide: a suite run on more threads was no input for the bound, and
now a run on more test threads than a check uses is none.

Reason: libtest runs the cases on the threads of one process. The cases
that hold the most each hold one to several copies of the workspace's
sources, or a simulated volume, while they run, and they stand next to
each other in the listing, so the process's peak was the sum of the ones
in flight. It moved with the count of test threads and with timing, and
one landing check fell at the bound with no case failed. With the locks
at most one holder of `ONE_TREE` and one of `ONE_VOLUME` run at a time,
so those cases no longer add up: the peak is what the process keeps, one
holder of each lock, and the cases with no lock that are in flight.

Rejected:

- Four test threads for the landing checks. At the base the peak on four
  and on eight test threads alike was two of the widest cases side by
  side on the measuring host, so a lower count leaves a sum of cases in
  flight, and a host with other timing puts more of them side by side.
- A higher `LIBRARY_PEAK_MIB`. The peak was a sum that moved with
  timing, so a higher value holds on one host and falls on another.
- A fixture that holds less: one shared read whose texts a plant does
  not copy. It changes the type under every reader of the two guards'
  files. It stays open as the next step, since it would take the need
  for `ONE_TREE` away.
- A test target of their own for these cases. It moves the same cases,
  with their side-by-side peak, into a further process that the lane
  bounds, and changes `scripts/rust-lane.sh`.

Limits. No case holds the locks' use: the lane's own bound is the check
that a holder without a lock meets. The locks take the cases named
above and no other. Other cases of the process read a tree of sources
by a reader of their own and take no lock. Five are known:
`the_catalog_and_the_call_sites_agree` and
`each_fixture_fails_its_own_rule` of
`crates/kestrike/src/sim/chaos_guard_tests.rs`, the case of
`crates/kestrike/src/bind/tool_tests.rs` on the syscall wrapper, the
scan of `crates/kestrike/src/native/dma.rs`, and the case of
`crates/kestrike/src/soak/release_tests.rs` on the unregister word,
which reads the sources of two crates. Such a case can hold more than
one copy of what it read, as `each_fixture_fails_its_own_rule` does
where it plants in a part of it. No search of the tree for every such
case stands behind this decision. The reading of each case alone named
the first three of the five and not the last two.

With all of them as they are, the bound was met in each run behind this
decision. Met means that the peak of the process did not pass four
fifths of `LIBRARY_PEAK_MIB`, 3,276.8 of its 4,096 MiB; the readings
themselves are kept outside the tree. The runs, in two rows: the whole
library target through the lane's `peak-rss run` on four, eight and
sixteen test threads on one host that cannot run a part of the binder's
and the soak store's cases; and ten runs on eight test threads on a host
of the landing checks' kind, where every case ran its body. In the first
row's runs on eight and on sixteen test threads
`the_catalog_and_the_call_sites_agree` stood beside a holder of
`ONE_TREE` at the peak. The other unit targets keep guards of the same
kind and were not read.
