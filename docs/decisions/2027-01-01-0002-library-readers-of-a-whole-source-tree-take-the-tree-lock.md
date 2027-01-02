# 2027-01-01. Three library cases that hold a crate's whole source tree take `ONE_TREE`, and so do the library's two callers of `reached`; two further such cases stand under a frozen path and take no lock here; the decision of 2026-12-31 on the two locks means one holder of each lock at a time

This amends the decision of 2026-12-31 in
[the file on the library test process's locks](2026-12-31-2121-library-test-process-one-holder-at-a-time.md)
and leaves that file as it is. It widens who takes `ONE_TREE`
(`crates/kestrike/src/clients_closed_tests.rs`), puts a search behind
that file's list of readers, and says what its title means.

**The title.** That file's title says the library's test process holds
its widest cases one at a time. What the locks hold is one holder of
each lock at a time: a holder of `ONE_TREE` and a holder of `ONE_VOLUME`
can run side by side, and a case that takes neither runs beside both.
`simulated` holds `ONE_VOLUME` from its first statement through its
callback to its return, so a case that goes through it holds the lock
for that call alone, and its statements behind the call run with no
lock.

**The search.** That file's limits named five cases that read a tree
of sources with no lock and said that no search stood behind the list.
The search was made two ways: over the sources under
`crates/kestrike/src`, for each use of the manifest's directory, each
caller of a shared reader (`sources`, `workspace_within`, both
`workspace`, `walk_files`, `reached`, `tree`, `crate_sources`,
`attempt_sources`, `files_holding`) and each static a process keeps;
and over the library's test program, each of its cases run alone with
its own peak read. In the library's test target it found no case that
copies a map of the workspace without the lock: the 28 cases that copy
such a map, 14 of `clients_closed_tests.rs`, 12 of
`gates_closed_tests.rs`, one of `sequences_closed_tests.rs` and one of
`sim/chaos_guard_tests.rs`, held it already. It found two kinds of
holder that took none:

- Five cases hold a crate's whole `src` tree at once by a reader of
  their own, the five that file names:
  `the_crate_sources_outside_test_modules_name_the_syscall_wrapper_in_raw_and_the_installer_alone`
  of `bind/tool_tests.rs`, `the_catalog_and_the_call_sites_agree` and
  `each_fixture_fails_its_own_rule` of `sim/chaos_guard_tests.rs`,
  `the_unregister_word_stands_in_one_driver_method_whose_token_the_soak_s_release_alone_makes`
  of `soak/release_tests.rs`, and
  `one_place_registers_memory_with_the_native_libraries_and_none_sends_a_raw_command`
  of `native/dma.rs`. Read alone, each of the five holds about one
  tree more than a case that reads nothing, the last two as the first
  three. Three of the five now take `ONE_TREE` as their first
  statement: the case of `bind/tool_tests.rs`, the case of
  `soak/release_tests.rs` and the case of `native/dma.rs`.
  The two of `sim/chaos_guard_tests.rs` take no lock in
  the change that lands. Their file stands under a path that the ledger
  of recovery and handoff froze behind this decision (`frozen_paths` of
  `verification/recovery-and-handoff/project.yaml`), so their lock is a
  change of that file's own. Until it lands each of the two can hold its
  copy of this crate's `src` tree beside one holder of the lock and
  beside the other of the two, as on
  the main branch ahead of this decision.
- The first call of `clients_closed_tests::reached` in a process holds
  the adapter rule's whole map of the workspace while `reached_outside`
  computes its result, and keeps that result alone: the few files a
  binary reaches outside the `src` trees. Two
  cases of the target call it, the first of the five above and
  `device_kind_is_named_only_under_bind_storage_device_and_the_bind_binary`
  of `bind/kind_guard_tests.rs`; either can be the first, and each now
  holds `ONE_TREE`.

The cases it found that stay without the lock stand under the limits
below.

The rule the lock's doc now states: a case of the library's test
target holds `ONE_TREE` from its first statement to its end where it
holds a copy of the workspace's sources of its own, a crate's whole
`src` tree among them, or calls `reached`, but for the two cases of
`sim/chaos_guard_tests.rs` above, which that doc names. No helper takes
the lock.

Reason: a reader with no lock stands beside a holder with its own copy
of a tree, and the earlier file records one such reader at the peak of
its runs on eight and on sixteen test threads. The lock is one
statement a case and changes no reader's type and no assertion, and a
case that reads a crate's `src` whole is a holder of the kind the lock
was made for. The first call of `reached` is the one kept read that
holds far more while it runs than it keeps.

Weighed and not built: the earlier file's third rejected road, one
shared read of the workspace whose texts a plant does not copy.

- What it is: one read of the workspace that the process keeps, as
  `oracle::guard_tests::workspace` is one today; maps whose values
  borrow from it, in place of the maps of the closed-clients guard, of
  the closed-gates rule, of the owner sequences' rule and of the
  attempt guard, which own their texts; and a plant that owns its one
  text.
- What it would end: the lock's holders, whose copies go; the second
  kept read, since the closed-gates rule's tree would borrow the `src`
  texts; and the need for the four holders that this change adds and
  for the two that the change of the frozen file adds.
- What it costs: the type of the map under each reader of the
  dependency rule, of the adapter rule and of the closed gates, and
  under the readers of the owner sequences' rule and of the attempt
  guard that take such a map, in five files and under the 63 cases of
  the four case modules; and one of the two rules of the closed-gates
  rule's cache. The cache tells an unchanged text by comparing its
  contents with the kept tree's, also where the text stands at another
  address, and a borrowed map leaves that rule as it is: an entry that
  owns its text, as one that a case restores by a clone of the kept
  text, is still told unchanged by its contents, at an allocation of
  its own. It takes a slice for the present map's own entry by the
  slice's address, and under a borrowed map the entries that borrow
  the same kept text share one slice across maps, so the slice's
  pointer names no one map, and what the address shows would be stated
  anew.
- It is not taken in this change: the lock is one statement a case,
  and a change of the type under those guards is reviewed for what each
  case still rejects, as a change of its own.
- It is taken up where the lane's reading of the library's test
  process stands above two thirds of `LIBRARY_PEAK_MIB`, or at the
  lane's first refusal at that bound. The lane's own row shows both,
  so nothing is added to watch for them.

Limits.

- No case holds the locks' use, as before: the lane's bound is the
  check that a holder without a lock meets.
- A call of `oracle::guard_tests::workspace` or of
  `gates_closed_tests::tree` does not by itself ask for the lock: the
  first call of each of those two kept reads holds what the process
  keeps from then on and no second copy. Holders of the lock do call
  them under it, for what else they hold: the case of
  `bind/kind_guard_tests.rs` that calls `reached` calls `workspace`,
  and the cases of `gates_closed_tests.rs` that plant in a copy call
  `tree`.
- A case that reads a part of a crate's sources, or walks a tree and
  holds one file at a time, takes no lock: read alone, each holds a
  small part of one tree. Six are known:
  `the_binder_sources_outside_tests_name_the_syscall_wrapper_in_raw_alone`
  of `bind/tool_tests.rs` (`src/bind`),
  `oracle_sources_import_only_std_and_oracle_submodules` of
  `oracle/guard_tests.rs` (`src/oracle`),
  `cut_core_sources_import_only_std_sha2_and_the_core` of
  `sim/cut_guard_tests.rs` (`src/sim/cut`),
  `an_attach_authority_is_built_by_the_preparation_and_the_restart_alone`
  of `bind/authority_tests.rs`, `the_test_executable_links_the_mark`
  of `sim/chaos_tests.rs`, and `the_register_matches_the_source` of
  `oracle/reach_guard_tests.rs`, which reads a part of this crate
  through `crate_file`, from `mod.rs` along the module declarations,
  once for each register. The six are those the search met: the run of
  each case alone shows no further case of the target that holds a
  whole tree, and it does not bound the readers of a part.
- The lane holds each of the five unit test processes to
  `LIBRARY_PEAK_MIB`, not the library's alone: `peak_bound` of
  `scripts/rust-lane.sh` reads `net_unit`, `failover_unit`,
  `storage_unit` and `cell_unit` as it reads `kestrike`. Those four
  run none of the lock's holders: every file whose cases take
  `ONE_TREE` gives its cases to the library's target. They hold readers
  of the same kinds, which the search read by the sources alone, with
  no target built and no peak read, and which this decision leaves as
  they are: the callers of `reached` and of
  `oracle::guard_tests::workspace` under `failover/` and `host/`, and
  the two whole reads of the crate in `failover/report/tests.rs`; the
  kept `SOURCES` of `net/world_tests/narrate/rules/tests.rs`; the whole
  reads of the crate in `storage/volume/warm_sim_tests.rs` and
  `storage/volume/open_tests.rs` and the callers of
  `oracle::guard_tests::workspace` in
  `storage/device/acceptance_tests.rs` and
  `storage/device/loss_pairing.rs`; and, under
  `storage/device/spdk/hardware_tests/cell/`, the reads of the
  measurement cell's subtree by cases of `binding_tests.rs`,
  `state_tests.rs`, `tools_tests.rs` and `measure_tests.rs`, and the
  read of the whole `hardware_tests/` tree above it by a case of
  `owner_tests.rs`. The two callers of `oracle::guard_tests::workspace`
  in `bootstrap_deadline_tests.rs` of that tree run in the library's
  target. Nothing is built for the four: no fault is observed in them,
  none of the four processes holds a map of the whole workspace that a
  case copies (a case of `failover/report/tests.rs` does copy the
  entries outside tests of the kept `reached` and builds an edited copy
  of its own list of this crate's sources outside tests), and the
  workspace lane, where it reaches its peak pass, judges the five
  processes in the order of its list and stops at the first it turns
  away. So a growth in one of the four shows by the lane's own row in
  a run whose pass visits that process. A process the pass does not
  visit gets no judged row in that run: each one behind the process
  turned away, and all five where a step ahead of the pass fails. The
  suite's raw records, the rows of `peak-rss.txt` in the lane's
  evidence, stand apart from those verdicts: a run can hold a process's
  raw record and no verdict on it. Where one of them comes near its
  bound, the cure is the one this decision builds for the library, the
  lock for the readers of a whole tree, or the shared read weighed
  above. Three of those files, `host/serve_label_tests.rs`,
  `storage/volume/warm_sim_tests.rs` and
  `storage/device/acceptance_tests.rs`, stand under `frozen_paths` of
  `verification/invariants/project.yaml`.
- The search read for trees of sources. Cases that hold much and read
  none can stand beside a lock's holder, and the run of each case alone
  showed two kinds. Four raise a panic during an unwind:
  `an_incumbent_save_panic_poisons_every_lock_of_a_fill_publication_even_during_unwinding`
  and
  `an_unwind_cut_poisons_the_shard_gate_of_a_fill_publication_even_during_unwinding`
  of `storage/publication_tests.rs`,
  `a_revalidation_panic_poisons_the_shard_gate_even_during_unwinding`
  of `storage/writable_tests.rs` and
  `a_panic_handled_during_the_unwind_keeps_the_escaping_identity` of
  `sim/unwind.rs`. The panic hook prints a stack backtrace for such a
  panic, and the probable cause of what they hold is the read of the
  test program's line tables for it; that cause was not confirmed. Two
  read a table of its bound's size and one a byte longer, and hold a
  buffer of that size: `a_route_table_outside_its_form_or_past_its_bound_is_no_listing_to_judge`
  of `bind/eni_tests.rs` and
  `the_mount_table_read_refuses_a_file_one_byte_past_its_bound` of
  `bind/identity_tests.rs`. Nothing is built for either kind.
- The first row of the earlier file, the whole library target on four,
  eight and sixteen test threads through the lane's `peak-rss run` on a
  host that cannot run a part of the binder's and the soak store's
  cases, was made again once, ahead of the commit `c32e37b953` of this
  change's branch, which first states it. The tree it was made on held
  all five cases above and both callers of `reached` under the lock.
  No count was read at a later revision, and none for the set of
  holders that lands, in which the two cases of
  `sim/chaos_guard_tests.rs` hold no lock: what the lane reads for that
  set is the lane's own row on the landing checks. The readings are kept
  outside the tree. The earlier file's second row, on a host of the
  landing checks' kind, was not made for this file.
