# 2027-01-01. Each library case that holds a crate's whole source tree takes `ONE_TREE`, and so does each of its callers of `reached`; the decision of 2026-12-31 on the two locks means one holder of each lock at a time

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
for that call alone.

**The search.** That file's limits named five cases that read a tree
of sources with no lock and said that no search stood behind the list.
The search was made two ways: over the sources under
`crates/kestrike/src`, for each use of the manifest's directory, each
caller of a shared reader (`sources`, `workspace_within`, both
`workspace`, `walk_files`, `reached`, `tree`, `crate_sources`,
`attempt_sources`, `files_holding`) and each static a process keeps;
and over the library's test program, each of its cases run alone with
its own peak read. In the library's test target it found:

- Five cases that hold a crate's whole `src` tree at once by a reader
  of their own, the five that file names:
  `the_crate_sources_outside_test_modules_name_the_syscall_wrapper_in_raw_and_the_installer_alone`
  of `bind/tool_tests.rs`, `the_catalog_and_the_call_sites_agree` and
  `each_fixture_fails_its_own_rule` of `sim/chaos_guard_tests.rs`,
  `the_unregister_word_stands_in_one_driver_method_whose_token_the_soak_s_release_alone_makes`
  of `soak/release_tests.rs`, and
  `one_place_registers_memory_with_the_native_libraries_and_none_sends_a_raw_command`
  of `native/dma.rs`. Read alone, each of the five holds about one
  tree more than a case that reads nothing, the last two as the first
  three. Each now takes `ONE_TREE` as its first statement.
- Three reads that the process keeps. The first call of
  `clients_closed_tests::reached` holds the adapter rule's whole map of
  the workspace until it returns and keeps the few files a binary
  reaches outside the `src` trees. Two cases of the target call it,
  the first of the five above and
  `device_kind_is_named_only_under_bind_storage_device_and_the_bind_binary`
  of `bind/kind_guard_tests.rs`; either can be the first, and each now
  holds `ONE_TREE`. The first call of `oracle::guard_tests::workspace`
  and of `gates_closed_tests::tree` holds what the process keeps from
  then on and no second copy, so their callers take no lock.
- Three cases that read a part of the crate's sources and two that
  walk its `src` and hold one file at a time:
  `the_binder_sources_outside_tests_name_the_syscall_wrapper_in_raw_alone`
  of `bind/tool_tests.rs` (`src/bind`),
  `oracle_sources_import_only_std_and_oracle_submodules` of
  `oracle/guard_tests.rs` (`src/oracle`),
  `cut_core_sources_import_only_std_sha2_and_the_core` of
  `sim/cut_guard_tests.rs` (`src/sim/cut`),
  `an_attach_authority_is_built_by_the_preparation_and_the_restart_alone`
  of `bind/authority_tests.rs` and `the_test_executable_links_the_mark`
  of `sim/chaos_tests.rs`. They take no lock: read alone, each holds a
  small part of one tree.
- No case that copies a map of the workspace without the lock: the 28
  cases that do, 14 of `clients_closed_tests.rs`, 12 of
  `gates_closed_tests.rs`, one of `sequences_closed_tests.rs` and one
  of `sim/chaos_guard_tests.rs`, held it already.

The rule the lock's doc now states: a case of the library's test
target holds `ONE_TREE` from its first statement to its end where it
holds a copy of the workspace's sources of its own, a crate's whole
`src` tree among them, or calls `reached`. No helper takes the lock.

**The other unit targets.** `net_unit`, `failover_unit`, `storage_unit`
and `cell_unit` run none of the lock's holders: every file whose cases
take `ONE_TREE` gives its cases to the library's target. They
hold readers of the same kinds, which the search listed by the sources
alone and this decision leaves as they are: the callers of `reached`
and of `oracle::guard_tests::workspace` under `failover/` and `host/`,
and the two whole reads of the crate in `failover/report/tests.rs`;
the kept `SOURCES` of `net/world_tests/narrate/rules/tests.rs`; the
whole reads of the crate in `storage/volume/warm_sim_tests.rs` and
`storage/volume/open_tests.rs` and the callers of
`oracle::guard_tests::workspace` in `storage/device/`; and the reads
of the measurement cell's subtree by the cases under
`storage/device/spdk/hardware_tests/cell/`. A lock or a shared read for
one of those targets is a decision of its own. Three of those files,
`host/serve_label_tests.rs`, `storage/volume/warm_sim_tests.rs` and
`storage/device/acceptance_tests.rs`, stand under `frozen_paths` of
`verification/invariants/project.yaml`.

Reason: a reader with no lock stands beside a holder with its own copy
of a tree, and the earlier file records one such reader at the peak of
its runs on eight and on sixteen test threads. The lock is one
statement a case and changes no reader's type and no assertion, and a
case that reads a crate's `src` whole is a holder of the kind the lock
was made for. The first call of `reached` is the one kept read that
holds far more while it runs than it keeps.

Weighed and not taken now: the earlier file's third rejected road, one
shared read of the workspace whose texts a plant does not copy. It
would make `oracle::guard_tests::workspace` the one read and have the
maps of the closed-clients guard, of the closed-gates rule, of the
owner sequences' rule and of the attempt guard borrow its texts. That
changes the type `Files` under each reader of five files and under the
63 cases of the four case modules, and the closed-gates rule's cache
tells an unchanged text by the address of its text, a rule a borrowed
map would have to state anew. It would take away each holder's copies,
one of the two kept copies of the `src` texts and the need for
`ONE_TREE`. It is not taken
now because the bound is met with the lock, and a change of the type
under two guards is reviewed for what each case still rejects, as a
change of its own. Its trigger: a run of the library's target that
comes within the widest holder's own size of four fifths of
`LIBRARY_PEAK_MIB`. The widest holder keeps several copies of the
sources, so its size grows several times as fast as they do.

Limits. No case holds the locks' use, as before: the lane's bound is
the check that a holder without a lock meets. The search read for
trees of sources: a case that holds much for another reason, a buffer
at a bound's edge or a panic's backtrace among them, is outside it.
The first row of the earlier file, the whole library target on four,
eight and sixteen test threads through the lane's `peak-rss run` on a
host that cannot run a part of the binder's and the soak store's
cases, was made again at this change's head; the pull request that
brings this file states each count as met or not met, and the readings
are kept outside the tree. Its second row, on a host of the landing
checks' kind, was not made for this file.
